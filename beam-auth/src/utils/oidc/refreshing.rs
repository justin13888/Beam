//! The OIDC client a server process holds: [`DiscoveredOidcClient`], kept
//! current with the identity provider for as long as the process runs.
//!
//! One discovery at startup is not enough. An IdP that is down when Beam
//! boots would leave sign-in off until a restart, and one that rotates its
//! signing key would have every ID token refused from then on. So discovery
//! is retried in the background until it succeeds, repeated on a schedule
//! after that, and repeated at once -- though rarely -- when an ID token
//! names a key the last one did not find.

use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use beam_domain::services::{Clock, UuidGenerator};
use openidconnect::Nonce;
use openidconnect::core::CoreIdToken;
use tracing::{info, warn};

use super::discovered::{DeviceRedemption, DiscoveredOidcClient, VerifyError};
use super::logout::Refusal;
use super::{
    BeginAuth, ClientAuthMethod, ClientKey, DeviceAuthStart, DevicePoll, LogoutClaims,
    LogoutTokenError, OidcClient, OidcError, OidcIdentity,
};

/// How long a successful discovery is relied on before it is repeated.
///
/// IdPs publish a new signing key well before they sign with it, so a client
/// this current normally knows the key before it meets it.
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The wait after the first failed discovery. Doubled for each one after it,
/// up to [`MAX_RETRY_DELAY`].
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(5);

/// The longest wait between attempts while discovery fails: sign-in works
/// within about this long of the IdP coming back.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

/// The least time between two discoveries made because of an unknown signing
/// key, so an IdP handing out tokens nothing can verify is not asked for its
/// keys once per sign-in.
pub const UNKNOWN_KEY_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

/// How Beam proves itself to the identity provider.
#[derive(Clone)]
pub enum ClientCredential {
    /// A shared secret, sent with each request the way `method` says.
    Secret {
        secret: String,
        method: ClientAuthMethod,
    },
    /// A private key, which also turns on the rest of FAPI 2.0 (ADR-0026).
    Key(ClientKey),
}

/// Both a client secret and a client key are configured.
#[derive(Debug, thiserror::Error)]
#[error(
    "cannot be set beside BEAM_OIDC_CLIENT_SECRET: a secret next to the key would give up what the key protects"
)]
pub struct TwoCredentials;

impl ClientCredential {
    /// The credential configured, if any. A blank secret is none.
    pub fn choose(
        secret: Option<String>,
        method: ClientAuthMethod,
        key: Option<ClientKey>,
    ) -> Result<Option<Self>, TwoCredentials> {
        match (secret.filter(|secret| !secret.trim().is_empty()), key) {
            (Some(_), Some(_)) => Err(TwoCredentials),
            (None, Some(key)) => Ok(Some(Self::Key(key))),
            (Some(secret), None) => Ok(Some(Self::Secret { secret, method })),
            (None, None) => Ok(None),
        }
    }
}

/// Hand-written so the client secret never reaches a log line.
impl fmt::Debug for ClientCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Secret { secret: _, method } => f
                .debug_struct("Secret")
                .field("secret", &"<redacted>")
                .field("method", method)
                .finish(),
            Self::Key(key) => f.debug_tuple("Key").field(key).finish(),
        }
    }
}

/// How Beam is registered at the identity provider: everything a discovery
/// is made from.
#[derive(Clone, Debug)]
pub struct OidcSettings {
    pub issuer: String,
    pub client_id: String,
    pub credential: ClientCredential,
    pub redirect_url: String,
    pub scopes: Vec<String>,
}

impl OidcSettings {
    async fn discover(&self, clock: Arc<dyn Clock>) -> Result<DiscoveredOidcClient, OidcError> {
        DiscoveredOidcClient::discover(
            &self.issuer,
            &self.client_id,
            &self.credential,
            &self.redirect_url,
            self.scopes.clone(),
            clock,
            Arc::new(UuidGenerator),
        )
        .await
    }
}

/// An [`OidcClient`] that follows its identity provider: see the module
/// documentation. [`Self::run`] must be spawned for it to do so.
pub struct RefreshingOidcClient {
    settings: OidcSettings,
    clock: Arc<dyn Clock>,
    /// The last discovery that succeeded, or why none has yet. A later
    /// failure never replaces a success: keys an hour old still verify.
    current: RwLock<Result<Arc<DiscoveredOidcClient>, OidcError>>,
    /// When an unknown key last caused a discovery. Held across that
    /// discovery, so sign-ins that meet the same new key share one.
    unknown_key_refresh: tokio::sync::Mutex<Option<Instant>>,
}

impl fmt::Debug for RefreshingOidcClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshingOidcClient")
            .field("settings", &self.settings)
            .field("discovered", &self.current().is_ok())
            .finish_non_exhaustive()
    }
}

impl RefreshingOidcClient {
    /// A client of the IdP `settings` names, after one attempt at discovery.
    ///
    /// An IdP that cannot be reached is not an error: every sign-in is
    /// refused, saying so, until [`Self::run`] reaches it. One that answers
    /// and does not support Beam's client key is, as
    /// [`OidcError::Unsupported`]: no retry would help.
    ///
    /// Logs the public half of a client key, for the operator to register.
    pub async fn connect(settings: OidcSettings, clock: Arc<dyn Clock>) -> Result<Self, OidcError> {
        if let ClientCredential::Key(key) = &settings.credential {
            info!(
                client_id = %settings.client_id,
                public_key = %key.public_jwk(),
                "signing in to the identity provider with a client key; register this public key there"
            );
        }
        let current = match settings.discover(clock.clone()).await {
            Ok(client) => Ok(Arc::new(client)),
            Err(error @ OidcError::Unsupported(_)) => return Err(error),
            Err(error) => {
                warn!(%error, issuer = %settings.issuer, "OIDC discovery failed; sign-in is off until a retry succeeds");
                Err(error)
            }
        };
        Ok(Self {
            settings,
            clock,
            current: RwLock::new(current),
            unknown_key_refresh: tokio::sync::Mutex::new(None),
        })
    }

    /// Keep the client current, forever: retry a failed discovery with
    /// backoff, and repeat a successful one every [`REFRESH_INTERVAL`].
    pub async fn run(&self) {
        let mut failures = u32::from(self.current().is_err());
        loop {
            self.clock.sleep(next_attempt_in(failures)).await;
            match self.refresh().await {
                Ok(_) if failures > 0 => {
                    info!(issuer = %self.settings.issuer, "OIDC discovery succeeded");
                    failures = 0;
                }
                Ok(_) => {}
                Err(error) => {
                    warn!(%error, issuer = %self.settings.issuer, "OIDC discovery failed; retrying");
                    failures = failures.saturating_add(1);
                }
            }
        }
    }

    /// Discover again, and use the result from now on.
    async fn refresh(&self) -> Result<Arc<DiscoveredOidcClient>, OidcError> {
        let discovered = self
            .settings
            .discover(self.clock.clone())
            .await
            .map(Arc::new);
        let mut current = self.current.write().unwrap_or_else(PoisonError::into_inner);
        match &discovered {
            Ok(client) => *current = Ok(client.clone()),
            Err(error) if current.is_err() => *current = Err(error.clone()),
            Err(_) => {}
        }
        discovered
    }

    /// The client to use now, or why there is none.
    fn current(&self) -> Result<Arc<DiscoveredOidcClient>, OidcError> {
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .map_err(|error| match error {
                // It was reached, and says itself what is wrong.
                OidcError::Unsupported(_) => error,
                error => OidcError::Discovery(format!(
                    "no attempt has succeeded yet, and Beam keeps trying: {error}"
                )),
            })
    }

    /// A client whose keys are newer than `stale`'s, for a token `stale` knew
    /// no key for. `None` when the keys were fetched too recently for that
    /// again, or could not be.
    async fn newer_than(
        &self,
        stale: &Arc<DiscoveredOidcClient>,
    ) -> Option<Arc<DiscoveredOidcClient>> {
        let mut last = self.unknown_key_refresh.lock().await;
        // Another sign-in, or the schedule, may have got there first.
        let current = self.current().ok()?;
        if !Arc::ptr_eq(&current, stale) {
            return Some(current);
        }
        let now = self.clock.monotonic();
        if last.is_some_and(|at| now.saturating_duration_since(at) < UNKNOWN_KEY_REFRESH_INTERVAL) {
            return None;
        }
        *last = Some(now);
        info!(issuer = %self.settings.issuer, "a token is signed with an unknown key; fetching the IdP's keys again");
        self.refresh()
            .await
            .inspect_err(|error| warn!(%error, "could not fetch the IdP's keys again"))
            .ok()
    }

    /// Verify a token `client` redeemed, once more with newer keys if
    /// `client` has none for it. The token is in hand by now and its code is
    /// spent, so failing here instead would cost the user a second sign-in.
    async fn verify(
        &self,
        client: &Arc<DiscoveredOidcClient>,
        id_token: &CoreIdToken,
        nonce: Option<&Nonce>,
    ) -> Result<OidcIdentity, OidcError> {
        let error = match client.verify(id_token, nonce) {
            Ok(identity) => return Ok(identity),
            Err(VerifyError::Refused(error)) => return Err(error),
            Err(VerifyError::UnknownKey(error)) => error,
        };
        match self.newer_than(client).await {
            Some(newer) => Ok(newer.verify(id_token, nonce)?),
            None => Err(error),
        }
    }
}

/// How long [`RefreshingOidcClient::run`] waits after `failures` failed
/// discoveries in a row.
fn next_attempt_in(failures: u32) -> Duration {
    match failures.checked_sub(1) {
        None => REFRESH_INTERVAL,
        Some(doublings) => FIRST_RETRY_DELAY
            .saturating_mul(2_u32.saturating_pow(doublings))
            .min(MAX_RETRY_DELAY),
    }
}

#[async_trait]
impl OidcClient for RefreshingOidcClient {
    async fn begin_auth(&self) -> Result<BeginAuth, OidcError> {
        self.current()?.begin_auth().await
    }

    async fn exchange_code(
        &self,
        code: &str,
        pkce_verifier: &str,
        nonce: &str,
        callback_issuer: Option<&str>,
    ) -> Result<OidcIdentity, OidcError> {
        let client = self.current()?;
        let id_token = client
            .redeem_code(code, pkce_verifier, callback_issuer)
            .await?;
        let nonce = Nonce::new(nonce.to_owned());
        self.verify(&client, &id_token, Some(&nonce)).await
    }

    async fn begin_device_auth(&self) -> Result<DeviceAuthStart, OidcError> {
        self.current()?.begin_device_auth().await
    }

    async fn poll_device_token(&self, device_code: &str) -> Result<DevicePoll, OidcError> {
        let client = self.current()?;
        match client.redeem_device_code(device_code).await? {
            DeviceRedemption::NotIssued(outcome) => Ok(outcome),
            DeviceRedemption::Issued(id_token) => Ok(DevicePoll::Complete(
                self.verify(&client, &id_token, None).await?,
            )),
        }
    }

    async fn verify_logout_token(&self, token: &str) -> Result<LogoutClaims, LogoutTokenError> {
        let client = self.current()?;
        let checked = match client.check_logout_token(token) {
            // Anybody can post a token naming a key that does not exist, so
            // this fetch is rationed with the sign-ins' (`newer_than`).
            Err(Refusal::UnknownKey) => match self.newer_than(&client).await {
                Some(newer) => newer.check_logout_token(token),
                None => Err(Refusal::UnknownKey),
            },
            checked => checked,
        };
        Ok(checked?)
    }
}

#[cfg(test)]
#[path = "refreshing_tests.rs"]
mod tests;
