//! Signing in through the system browser (ADR-0024), the client's half.
//!
//! The browser cannot hand this app its cookie, so it hands over a code, at an
//! address any app on the device could have registered. The verifier made here
//! is what the server wants with the code, and it never leaves this device
//! until then.
//!
//! The verifier is stored rather than held: the browser is in front while the
//! user signs in, and the platform may end this process meanwhile.

use super::BeamClient;
use crate::error::BeamError;
use crate::session::{BrowserSignIn, UserSummary};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use sha2::{Digest, Sha256};

/// The address the server returns every sign-in to, in parts: the platform's
/// link filter names the same two.
const RETURN_SCHEME: &str = "net.justinchung.beam";
const RETURN_HOST: &str = "sign-in";

/// The secret-storage key of the one sign-in the browser is out on. One for the
/// device, not one per server: beginning another replaces it.
const PENDING_KEY: &str = "browser_login";

/// A sign-in the browser has yet to return from, as it is stored.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PendingBrowserLogin {
    /// The server being signed in to.
    pub(super) server_id: String,
    /// What that server wants with the code.
    pub(super) verifier: String,
}

/// 256 bits from the CSPRNG the TLS stack uses, in unpadded base64url.
fn new_verifier() -> Result<String, BeamError> {
    let mut bytes = [0_u8; 32];
    rustls::crypto::aws_lc_rs::default_provider()
        .secure_random
        .fill(&mut bytes)
        // A device this happens to cannot complete a TLS handshake either.
        .map_err(|_| BeamError::Network {
            detail: "the system's random number generator failed".to_owned(),
            retryable: false,
        })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// RFC 7636's `S256` challenge for `verifier`.
fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The code `link` carries, if `link` is where a sign-in returns to.
fn code_in(link: &str) -> Option<String> {
    let link = Url::parse(link).ok()?;
    if link.scheme() != RETURN_SCHEME || link.host_str() != Some(RETURN_HOST) {
        return None;
    }
    link.query_pairs()
        .find_map(|(name, value)| (name == "code").then(|| value.into_owned()))
}

#[uniffi::export(async_runtime = "tokio")]
impl BeamClient {
    /// Begin signing in through the system browser: the URL to open in it.
    ///
    /// `None` when the server predates this way of signing in; use
    /// [`Self::login_url`] and [`Self::complete_login`] instead. The browser
    /// comes back by opening the app with a link, for
    /// [`Self::complete_browser_login`]. The URL may be opened again while it
    /// is out; beginning again abandons it.
    ///
    /// Not for a server with a certificate trusted by fingerprint: the system
    /// browser knows nothing of that trust and would refuse the server.
    ///
    /// # Errors
    ///
    /// [`BeamError::UnknownServer`] if the server is not registered,
    /// [`BeamError::Storage`] when the attempt cannot be stored, and the
    /// [request failures](BeamClient#request-failures).
    pub async fn start_browser_login(
        &self,
        server_id: String,
    ) -> Result<Option<String>, BeamError> {
        let client = self.client_for(&server_id)?;
        let verifier = new_verifier()?;
        let body = crate::api::types::AppLoginRequest {
            app_challenge: challenge_of(&verifier),
        };
        let login_path = match self.send(&server_id, client.start_app_login(body)).await {
            Ok(started) => started.into_inner().login_path,
            Err(BeamError::NotFound { .. }) => return Ok(None),
            Err(failure) => return Err(failure),
        };
        let url = self.url_on(&server_id, &login_path)?;
        self.store_pending(&PendingBrowserLogin {
            server_id,
            verifier,
        })
        .await?;
        Ok(Some(url))
    }

    /// Finish signing in with the link the browser opened the app with.
    ///
    /// `None` when there is nothing to finish: no sign-in is out, or the link
    /// is not one. Any app can send this one such a link, so one that turns out
    /// to be worthless leaves the sign-in it interrupted open.
    ///
    /// # Errors
    ///
    /// [`BeamError::BadRequest`] when the server refuses the code: used,
    /// expired, or another sign-in's. [`BeamError::Forbidden`] when the account
    /// is disabled. Otherwise the [request failures](BeamClient#request-failures)
    /// and, once the code is accepted, those of [`Self::complete_login`].
    pub async fn complete_browser_login(
        &self,
        link: String,
    ) -> Result<Option<BrowserSignIn>, BeamError> {
        let Some(code) = code_in(&link) else {
            return Ok(None);
        };
        let Some(PendingBrowserLogin {
            server_id,
            verifier,
        }) = self.pending_browser_login().await?
        else {
            return Ok(None);
        };

        let client = self.client_for(&server_id)?;
        let body = crate::api::types::AppLoginExchange { code, verifier };
        let complete = self
            .send(&server_id, client.exchange_app_login(body))
            .await?
            .into_inner();
        // The verifier has done the one thing it can.
        self.storage.remove_secret(PENDING_KEY.to_owned()).await?;
        let user: UserSummary = self
            .adopt_session(&server_id, complete.session_token)
            .await?;
        Ok(Some(BrowserSignIn { server_id, user }))
    }
}

impl BeamClient {
    /// `path` on `server_id`'s own origin.
    fn url_on(&self, server_id: &str, path: &str) -> Result<String, BeamError> {
        self.servers
            .read()
            .expect("servers lock")
            .get(server_id)
            .ok_or_else(|| BeamError::UnknownServer {
                server_id: server_id.to_owned(),
            })?
            .record
            .absolute_url(path)
    }

    async fn store_pending(&self, pending: &PendingBrowserLogin) -> Result<(), BeamError> {
        let encoded = serde_json::to_string(pending).map_err(|error| BeamError::Storage {
            detail: error.to_string(),
        })?;
        self.storage
            .put_secret(PENDING_KEY.to_owned(), encoded)
            .await?;
        Ok(())
    }

    /// The sign-in the browser is out on. One another build stored and this one
    /// cannot read is none: the user begins again.
    async fn pending_browser_login(&self) -> Result<Option<PendingBrowserLogin>, BeamError> {
        let stored = self.storage.get_secret(PENDING_KEY.to_owned()).await?;
        Ok(stored.and_then(|raw| serde_json::from_str(&raw).ok()))
    }

    /// Abandon the sign-in the browser is out on, if it is for `server_id`.
    pub(super) async fn forget_browser_login(&self, server_id: &str) -> Result<(), BeamError> {
        if self
            .pending_browser_login()
            .await?
            .is_some_and(|pending| pending.server_id == server_id)
        {
            self.storage.remove_secret(PENDING_KEY.to_owned()).await?;
        }
        Ok(())
    }
}
