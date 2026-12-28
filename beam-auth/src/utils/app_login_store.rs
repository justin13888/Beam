//! Single-use storage for an app's sign-in between the identity provider's
//! callback and the app collecting its session (ADR-0024).
//!
//! Two secrets follow one another. A **ticket** is held by the confirmation
//! page the browser shows; using it says the user confirmed. A **code** is what
//! the browser then hands the app, and is worth nothing without the verifier
//! only that app has. Both are kept by hash, used at most once, and never
//! accepted in each other's place.

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use beam_domain::services::{Clock, RealClock};
use beam_entity::app_login::{
    ActiveModel as AppLoginActiveModel, Column, Entity as AppLoginEntity,
};

use crate::utils::opaque_token::{hash, matches, seconds};

/// What an app commits to when it begins a sign-in: the SHA-256 of a verifier
/// it keeps, in unpadded base64url (RFC 7636's `S256`).
///
/// The app's return address is a custom URL scheme, which any other app on the
/// device can also register. The challenge is what makes a code such an app
/// catches worthless.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChallenge(String);

/// A SHA-256 digest in unpadded base64url.
const CHALLENGE_LEN: usize = 43;

impl AppChallenge {
    /// `raw`, if it has the form of an `S256` challenge.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let well_formed = raw.len() == CHALLENGE_LEN
            && raw
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        well_formed.then(|| Self(raw.to_owned()))
    }

    /// The challenge `verifier` answers.
    #[must_use]
    pub fn of(verifier: &str) -> Self {
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

        Self(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())))
    }

    /// A challenge read back from the store, which held it to [`Self::parse`]
    /// before writing it.
    pub(crate) fn from_stored(raw: String) -> Self {
        Self(raw)
    }

    /// Whether `verifier` is the one this challenge was made from.
    #[must_use]
    pub fn accepts(&self, verifier: &str) -> bool {
        matches(&Self::of(verifier).0, &self.0)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Which of a sign-in's two secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The confirmation page's: the user has yet to confirm.
    Ticket,
    /// The app's: the user confirmed.
    Code,
}

impl Stage {
    /// The stage as the `confirmed` column stores it.
    fn confirmed(self) -> bool {
        match self {
            Self::Ticket => false,
            Self::Code => true,
        }
    }
}

/// Whom a sign-in is for, and which app may collect it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppLogin {
    pub user_id: Uuid,
    pub challenge: AppChallenge,
    /// The identity provider's session it came from, for the session the app
    /// collects ([`crate::utils::oidc::provider_session`]).
    pub provider_session: Option<String>,
}

#[derive(Debug, Error)]
pub enum AppLoginStoreError {
    #[error("database error: {0}")]
    Db(#[from] sea_orm::DbErr),
}

type Result<T> = std::result::Result<T, AppLoginStoreError>;

#[async_trait]
pub trait AppLoginStore: Send + Sync + std::fmt::Debug {
    /// Keeps `login` under the hash of `secret`, usable once at `stage` within
    /// `ttl_secs`. Sweeps every expired sign-in as it goes.
    async fn create(
        &self,
        stage: Stage,
        secret: &str,
        login: &AppLogin,
        ttl_secs: u64,
    ) -> Result<()>;

    /// Atomically removes and returns the sign-in `secret` names at `stage`.
    /// `None` when there is none: never issued, already used, expired, or a
    /// secret of the other stage -- which is left where it is.
    async fn consume(&self, stage: Stage, secret: &str) -> Result<Option<AppLogin>>;
}

/// Postgres-backed store.
#[derive(Debug, Clone)]
pub struct SqlAppLoginStore {
    db: Arc<DatabaseConnection>,
    clock: Arc<dyn Clock>,
}

impl SqlAppLoginStore {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self::with_clock(db, Arc::new(RealClock))
    }

    pub fn with_clock(db: Arc<DatabaseConnection>, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }
}

#[async_trait]
impl AppLoginStore for SqlAppLoginStore {
    async fn create(
        &self,
        stage: Stage,
        secret: &str,
        login: &AppLogin,
        ttl_secs: u64,
    ) -> Result<()> {
        let now = self.clock.now();
        AppLoginEntity::delete_many()
            .filter(Column::ExpiresAt.lte(now))
            .exec(self.db.as_ref())
            .await?;

        let AppLogin {
            user_id,
            challenge,
            provider_session,
        } = login;
        AppLoginActiveModel {
            secret_hash: Set(hash(secret)),
            confirmed: Set(stage.confirmed()),
            user_id: Set(*user_id),
            app_challenge: Set(challenge.as_str().to_owned()),
            provider_session: Set(provider_session.clone()),
            created_at: Set(now.into()),
            expires_at: Set((now + seconds(ttl_secs)).into()),
        }
        .insert(self.db.as_ref())
        .await?;
        Ok(())
    }

    async fn consume(&self, stage: Stage, secret: &str) -> Result<Option<AppLogin>> {
        // One `DELETE ... RETURNING`, for the reason `SqlPendingAuthStore`
        // gives: a SELECT-then-DELETE lets two callers both use one code.
        let removed = AppLoginEntity::delete_many()
            .filter(Column::SecretHash.eq(hash(secret)))
            .filter(Column::Confirmed.eq(stage.confirmed()))
            .exec_with_returning(self.db.as_ref())
            .await?;
        let now = self.clock.now();
        // The hash is the primary key, so there is at most one row.
        Ok(removed
            .into_iter()
            .next()
            .filter(|model| model.expires_at > now)
            .map(|model| AppLogin {
                user_id: model.user_id,
                challenge: AppChallenge::from_stored(model.app_challenge),
                provider_session: model.provider_session,
            }))
    }
}

/// In-memory store for tests.
#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use super::*;
    use chrono::{DateTime, Utc};
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Debug)]
    struct Entry {
        stage: Stage,
        login: AppLogin,
        expires_at: DateTime<Utc>,
    }

    #[derive(Debug)]
    pub struct InMemoryAppLoginStore {
        entries: Mutex<HashMap<String, Entry>>,
        clock: Arc<dyn Clock>,
    }

    impl InMemoryAppLoginStore {
        pub fn new(clock: Arc<dyn Clock>) -> Self {
            Self {
                entries: Mutex::new(HashMap::new()),
                clock,
            }
        }

        /// What every stored sign-in is keyed by, and its stage, for asserting
        /// what was persisted.
        pub fn stored(&self) -> Vec<(String, Stage)> {
            self.entries
                .lock()
                .unwrap()
                .iter()
                .map(|(hash, entry)| (hash.clone(), entry.stage))
                .collect()
        }
    }

    impl Default for InMemoryAppLoginStore {
        fn default() -> Self {
            Self::new(Arc::new(RealClock))
        }
    }

    #[async_trait]
    impl AppLoginStore for InMemoryAppLoginStore {
        async fn create(
            &self,
            stage: Stage,
            secret: &str,
            login: &AppLogin,
            ttl_secs: u64,
        ) -> Result<()> {
            let now = self.clock.now();
            let mut entries = self.entries.lock().unwrap();
            entries.retain(|_, entry| entry.expires_at > now);
            entries.insert(
                hash(secret),
                Entry {
                    stage,
                    login: login.clone(),
                    expires_at: now + seconds(ttl_secs),
                },
            );
            Ok(())
        }

        async fn consume(&self, stage: Stage, secret: &str) -> Result<Option<AppLogin>> {
            let now = self.clock.now();
            let mut entries = self.entries.lock().unwrap();
            let key = hash(secret);
            if entries.get(&key).is_none_or(|entry| entry.stage != stage) {
                return Ok(None);
            }
            Ok(entries
                .remove(&key)
                .filter(|entry| entry.expires_at > now)
                .map(|entry| entry.login))
        }
    }
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory_fixture {
    use std::sync::Arc;

    use beam_domain::services::TestClock;

    use super::AppLoginStore;
    use super::in_memory::InMemoryAppLoginStore;
    use crate::utils::contract::fixture::AppLoginStoreFixture;

    /// The hermetic instantiation of the shared `AppLoginStore` contract.
    pub struct InMemoryFixture {
        store: InMemoryAppLoginStore,
        clock: Arc<TestClock>,
    }

    impl InMemoryFixture {
        pub fn new() -> Self {
            let clock = Arc::new(TestClock::new());
            Self {
                store: InMemoryAppLoginStore::new(clock.clone()),
                clock,
            }
        }
    }

    impl Default for InMemoryFixture {
        fn default() -> Self {
            Self::new()
        }
    }

    #[async_trait::async_trait]
    impl AppLoginStoreFixture for InMemoryFixture {
        fn store(&self) -> &dyn AppLoginStore {
            &self.store
        }

        fn clock(&self) -> &TestClock {
            &self.clock
        }

        async fn new_user(&self) -> uuid::Uuid {
            uuid::Uuid::new_v4()
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    async fn setup() -> super::in_memory_fixture::InMemoryFixture {
        super::in_memory_fixture::InMemoryFixture::new()
    }

    crate::app_login_store_contract!(setup);
}

#[cfg(test)]
mod challenge_tests {
    use super::AppChallenge;

    /// RFC 7636 appendix B's own pair: a client written from the RFC must
    /// agree with this server.
    #[test]
    fn a_challenge_accepts_the_verifier_the_rfc_pairs_it_with_and_no_other() {
        let challenge = AppChallenge::parse("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
            .expect("the RFC's challenge is well formed");

        assert!(challenge.accepts("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        for refused in [
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXK",
            // The challenge itself, which is what an onlooker saw.
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            "",
        ] {
            assert!(!challenge.accepts(refused), "{refused:?}");
        }
    }

    #[test]
    fn only_an_unpadded_base64url_sha256_is_a_challenge() {
        let well_formed = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(AppChallenge::parse(well_formed).is_some());
        for malformed in [
            "",
            &well_formed[1..],
            &format!("{well_formed}A"),
            &well_formed.replace('-', "+"),
            &well_formed.replace('-', "="),
        ] {
            assert_eq!(AppChallenge::parse(malformed), None, "{malformed:?}");
        }
    }
}
