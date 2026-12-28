//! Ending Beam's sessions when the identity provider ends its own (OpenID
//! Connect Back-Channel Logout 1.0).
//!
//! The provider posts a signed logout token. Its `sid` names one of the
//! provider's sessions, and ends the Beam sessions that came from it. A token
//! with only a `sub` ends every session that person has.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, Utc};
use thiserror::Error;

use crate::utils::oidc::{LogoutClaims, LogoutTokenError, OidcClient, provider_session};
use crate::utils::repository::UserRepository;
use crate::utils::session_store::SessionStore;

/// Why a logout token ended nothing.
#[derive(Debug, Error)]
pub enum BackchannelLogoutError {
    #[error(transparent)]
    Token(#[from] LogoutTokenError),
    /// Its `jti` was used already.
    #[error("the logout token was already used")]
    Replayed,
    #[error("{0}")]
    Internal(String),
}

/// The logout tokens used so far, each remembered until it would be refused as
/// expired.
///
/// In memory: a restart forgets them, which leaves a captured token usable once
/// more within the five minutes it is good for. All it could then do is end
/// sessions of the provider session it names, begun since.
#[derive(Debug, Default)]
pub struct UsedLogoutTokens(Mutex<HashMap<String, DateTime<Utc>>>);

impl UsedLogoutTokens {
    /// Marks `token_id` used. `false` when it already was.
    fn claim(&self, token_id: &str, expires_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        let mut used = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        used.retain(|_, expires_at| *expires_at > now);
        used.insert(token_id.to_owned(), expires_at).is_none()
    }

    /// Lets `token_id` be used after all: what it asked for was not done, and
    /// the provider may send it again.
    fn release(&self, token_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(token_id);
    }
}

/// Checks `logout_token` and ends the sessions it names. Returns how many there
/// were, which is for Beam's log and never for the caller: it would say whether
/// somebody has an account.
///
/// # Errors
///
/// See [`BackchannelLogoutError`]; every one of them ended no session.
pub async fn end_provider_session(
    logout_token: &str,
    oidc_client: &dyn OidcClient,
    used: &UsedLogoutTokens,
    user_repo: &dyn UserRepository,
    session_store: &dyn SessionStore,
) -> Result<u64, BackchannelLogoutError> {
    let claims = oidc_client.verify_logout_token(logout_token).await?;
    if !used.claim(&claims.token_id, claims.expires_at, session_store.now()) {
        return Err(BackchannelLogoutError::Replayed);
    }
    end_sessions(&claims, user_repo, session_store)
        .await
        .inspect_err(|_| used.release(&claims.token_id))
        .map_err(BackchannelLogoutError::Internal)
}

async fn end_sessions(
    claims: &LogoutClaims,
    user_repo: &dyn UserRepository,
    session_store: &dyn SessionStore,
) -> Result<u64, String> {
    let LogoutClaims {
        issuer,
        subject,
        session,
        token_id: _,
        expires_at: _,
    } = claims;
    let user_id = match subject {
        Some(subject) => {
            let user = user_repo
                .find_by_oidc_identity(issuer, subject)
                .await
                .map_err(|e| e.to_string())?;
            match user {
                Some(user) => Some(user.id),
                // Somebody who has never signed in to Beam.
                None => return Ok(0),
            }
        }
        None => None,
    };
    let ended = match (session, user_id) {
        (Some(session), user_id) => {
            session_store
                .delete_by_provider_session(&provider_session(issuer, session), user_id)
                .await
        }
        (None, Some(user_id)) => {
            session_store
                .delete_all_for_user(&user_id.to_string())
                .await
        }
        // Refused with the token: it names nobody.
        (None, None) => Ok(0),
    };
    ended.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use beam_domain::services::{Clock as _, TestClock};

    use super::*;

    use crate::utils::models::test_utils::create_user;
    use crate::utils::oidc::FakeOidcClient;
    use crate::utils::repository::in_memory::InMemoryUserRepository;
    use crate::utils::session_store::SessionData;
    use crate::utils::session_store::in_memory::{
        FailingSessionStore, InMemorySessionStore, SessionStoreOperation,
    };
    use crate::utils::session_store::test_utils::session_for;

    const ISSUER: &str = "https://idp.example.com";

    struct World {
        users: InMemoryUserRepository,
        sessions: InMemorySessionStore,
        used: UsedLogoutTokens,
        clock: Arc<TestClock>,
    }

    impl World {
        fn new() -> Self {
            let clock = Arc::new(TestClock::new());
            Self {
                users: InMemoryUserRepository::default(),
                sessions: InMemorySessionStore::new(clock.clone()),
                used: UsedLogoutTokens::default(),
                clock,
            }
        }

        /// A user known to the provider as `subject`, signed in once from each
        /// of the provider sessions `sids`. Returns the sessions' tokens.
        async fn signed_in(&self, subject: &str, sids: &[Option<&str>]) -> Vec<String> {
            let user = self
                .users
                .create(create_user(ISSUER, subject))
                .await
                .unwrap();
            let mut tokens = Vec::new();
            for sid in sids {
                let session = SessionData {
                    provider_session: sid.map(|sid| provider_session(ISSUER, sid)),
                    ..session_for(user.id)
                };
                tokens.push(self.sessions.create(&session, 60, 60).await.unwrap());
            }
            tokens
        }

        fn claims(&self, subject: Option<&str>, session: Option<&str>) -> LogoutClaims {
            LogoutClaims {
                issuer: ISSUER.to_owned(),
                subject: subject.map(str::to_owned),
                session: session.map(str::to_owned),
                token_id: "token-1".to_owned(),
                expires_at: self.clock.now() + chrono::TimeDelta::seconds(30),
            }
        }

        async fn end(&self, claims: LogoutClaims) -> Result<u64, BackchannelLogoutError> {
            let idp = FakeOidcClient::default().with_logout_token("good", claims);
            end_provider_session("good", &idp, &self.used, &self.users, &self.sessions).await
        }

        async fn live(&self, tokens: &[String]) -> Vec<bool> {
            let mut live = Vec::new();
            for token in tokens {
                live.push(self.sessions.get(token).await.unwrap().is_some());
            }
            live
        }
    }

    #[tokio::test]
    async fn a_token_ends_the_sessions_it_names_and_no_others() {
        for (subject, session, ended, left) in [
            // One provider session, with and without its user.
            (Some("ann"), Some("a1"), 2, [false, false, true, true]),
            (None, Some("a1"), 2, [false, false, true, true]),
            // Everything the user has, a session of no provider session too.
            (Some("ann"), None, 4, [false, false, false, false]),
            // A session that is not that user's.
            (Some("bob"), Some("a1"), 0, [true, true, true, true]),
            (Some("nobody"), None, 0, [true, true, true, true]),
            (None, Some("unknown"), 0, [true, true, true, true]),
        ] {
            let world = World::new();
            let sids = [Some("a1"), Some("a1"), Some("a2"), None];
            let ann = world.signed_in("ann", &sids).await;
            let bob = world.signed_in("bob", &[Some("b1")]).await;

            let count = world.end(world.claims(subject, session)).await.unwrap();

            assert_eq!(count, ended, "{subject:?} {session:?}");
            assert_eq!(world.live(&ann).await, left, "{subject:?} {session:?}");
            assert_eq!(world.live(&bob).await, [true], "{subject:?} {session:?}");
        }
    }

    #[tokio::test]
    async fn a_token_used_twice_ends_nothing_the_second_time() {
        let world = World::new();
        world.signed_in("ann", &[Some("a1")]).await;
        let claims = world.claims(Some("ann"), Some("a1"));
        world.end(claims.clone()).await.unwrap();

        // The same provider session signs in to Beam again.
        let user = world
            .users
            .find_by_oidc_identity(ISSUER, "ann")
            .await
            .unwrap()
            .unwrap();
        let session = SessionData {
            provider_session: Some(provider_session(ISSUER, "a1")),
            ..session_for(user.id)
        };
        let later = world.sessions.create(&session, 60, 60).await.unwrap();

        let replayed = world.end(claims).await;
        assert!(
            matches!(replayed, Err(BackchannelLogoutError::Replayed)),
            "{replayed:?}"
        );
        assert_eq!(world.live(&[later]).await, [true]);
    }

    #[tokio::test]
    async fn a_token_the_store_failed_on_may_be_sent_again() {
        let world = World::new();
        world.signed_in("ann", &[Some("a1")]).await;
        let claims = world.claims(Some("ann"), Some("a1"));
        let failing = FailingSessionStore::new(
            InMemorySessionStore::new(world.clock.clone()),
            SessionStoreOperation::DeleteByProviderSession,
        );
        let idp = FakeOidcClient::default().with_logout_token("good", claims.clone());

        let failed = end_provider_session("good", &idp, &world.used, &world.users, &failing).await;
        assert!(
            matches!(failed, Err(BackchannelLogoutError::Internal(_))),
            "{failed:?}"
        );
        assert_eq!(world.end(claims).await.unwrap(), 1);
    }
}
