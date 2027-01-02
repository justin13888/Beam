//! What the administrator configures of the link with a Stacks server.

use std::fmt;
use std::sync::Arc;

use stacks_link::client::AddressError;
use stacks_link::{Fingerprint, PeerAddress, SecretKey};

use crate::config::ConfigError;

const LINK_KEY: &str = "BEAM_STACKS_LINK_KEY";
const URL: &str = "BEAM_STACKS_URL";
const SERVER_URL: &str = "BEAM_STACKS_SERVER_URL";
const FINGERPRINT: &str = "BEAM_STACKS_FINGERPRINT";
const ALLOW_HTTP: &str = "BEAM_STACKS_ALLOW_HTTP";

/// The Stacks server this one is linked with (ADR-0030), all of it or none.
///
/// Nested in [`crate::config::ServerConfig`] as `stacks`.
#[derive(Clone, Default, confique::Config)]
pub struct StacksConfig {
    /// This server's secret link key, as `beam-server generate-link-key`
    /// printed it.
    #[config(env = "BEAM_STACKS_LINK_KEY")]
    pub link_key: Option<String>,

    /// The address users open Stacks at.
    #[config(env = "BEAM_STACKS_URL")]
    pub url: Option<String>,

    /// The address Beam calls Stacks at, where it is another one, such as one
    /// on a private network.
    #[config(env = "BEAM_STACKS_SERVER_URL")]
    pub server_url: Option<String>,

    /// The fingerprint of the Stacks server's link key.
    #[config(env = "BEAM_STACKS_FINGERPRINT")]
    pub fingerprint: Option<String>,

    /// Whether the addresses may start with `http://`. Anybody on the way
    /// then reads what the servers say to each other.
    #[config(env = "BEAM_STACKS_ALLOW_HTTP", default = false)]
    pub allow_http: bool,
}

/// [`StacksConfig`], complete and read.
#[derive(Clone, Debug)]
pub struct StacksSettings {
    pub key: Arc<SecretKey>,
    /// Where users open Stacks.
    pub address: PeerAddress,
    /// Where Beam calls it.
    pub server_address: PeerAddress,
    /// The only key accepted as the Stacks server's.
    pub fingerprint: Fingerprint,
}

/// A variable that is set to nothing is not set, as Compose passes one that
/// has no value.
fn given(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn invalid(name: &str, reason: impl fmt::Display) -> ConfigError {
    ConfigError::InvalidValue(name.to_owned(), reason.to_string())
}

impl StacksConfig {
    /// The link as configured, or `None` when nothing of it is.
    ///
    /// # Errors
    ///
    /// The variables that are missing when only some are set, or the one that
    /// cannot be used. The secret is never quoted.
    pub fn settings(&self) -> Result<Option<StacksSettings>, ConfigError> {
        let Self {
            link_key,
            url,
            server_url,
            fingerprint,
            allow_http,
        } = self;
        let server_url = given(server_url);
        let (link_key, url, fingerprint) = match (given(link_key), given(url), given(fingerprint)) {
            (Some(link_key), Some(url), Some(fingerprint)) => (link_key, url, fingerprint),
            (None, None, None) if server_url.is_none() && !allow_http => return Ok(None),
            (link_key, url, fingerprint) => {
                let missing: Vec<&str> =
                    [(LINK_KEY, link_key), (URL, url), (FINGERPRINT, fingerprint)]
                        .into_iter()
                        .filter_map(|(name, value)| value.is_none().then_some(name))
                        .collect();
                return Err(invalid(
                    &missing.join(", "),
                    "missing. A Stacks server is connected with a link key, its address and its \
                     fingerprint, or not at all",
                ));
            }
        };

        let key = SecretKey::from_encoded(link_key).map_err(|e| invalid(LINK_KEY, e))?;
        let address = self.address(URL, url)?;
        let server_address = match server_url {
            Some(server_url) => self.address(SERVER_URL, server_url)?,
            None => address.clone(),
        };
        let fingerprint: Fingerprint = fingerprint.parse().map_err(|e| invalid(FINGERPRINT, e))?;
        if fingerprint == key.fingerprint() {
            return Err(invalid(
                FINGERPRINT,
                "this is the fingerprint of Beam's own link key, not of the Stacks server's",
            ));
        }
        Ok(Some(StacksSettings {
            key: Arc::new(key),
            address,
            server_address,
            fingerprint,
        }))
    }

    fn address(&self, name: &str, text: &str) -> Result<PeerAddress, ConfigError> {
        if self.allow_http {
            return PeerAddress::allowing_http(text).map_err(|e| invalid(name, e));
        }
        PeerAddress::new(text).map_err(|e| match e {
            AddressError::NotHttps => invalid(
                name,
                format!(
                    "{e}. Set {ALLOW_HTTP}=true only if the network between the servers encrypts \
                     by itself"
                ),
            ),
            e => invalid(name, e),
        })
    }
}

/// Without the secret.
impl fmt::Debug for StacksConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            link_key,
            url,
            server_url,
            fingerprint,
            allow_http,
        } = self;
        f.debug_struct("StacksConfig")
            .field("link_key", &link_key.as_ref().map(|_| "<redacted>"))
            .field("url", url)
            .field("server_url", server_url)
            .field("fingerprint", fingerprint)
            .field("allow_http", allow_http)
            .finish()
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
