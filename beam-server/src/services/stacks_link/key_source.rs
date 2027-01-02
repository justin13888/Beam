//! Asking the Stacks server for its public link key.

use std::error::Error;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use reqwest::header::DATE;
use stacks_link::client::{CONNECT_TIMEOUT, MAX_RESPONSE_LEN, REQUEST_TIMEOUT};
use stacks_link::wire::paths;
use stacks_link::{KeyError, PeerAddress, PublicKeyDocument};

/// Why a check of the Stacks server failed, in words for the administrator. It
/// quotes nothing the server sent.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    #[error("Stacks did not answer within {} seconds", REQUEST_TIMEOUT.as_secs())]
    Timeout,
    #[error("Stacks could not be reached: {0}")]
    Unreachable(String),
    #[error("The server answered with status {0} instead of its link key")]
    Status(StatusCode),
    #[error("The server's answer is not a link key. Is this the address of a Stacks server?")]
    NotAKey,
    #[error("The server's link key was not accepted: {0}")]
    WrongKey(KeyError),
}

impl From<reqwest::Error> for CheckError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            return Self::Timeout;
        }
        // The last cause is the one that says something ("connection
        // refused"); those above it only wrap it.
        let error = error.without_url();
        let mut cause: &dyn Error = &error;
        while let Some(deeper) = cause.source() {
            cause = deeper;
        }
        Self::Unreachable(cause.to_string())
    }
}

/// What the server at the configured address answered.
#[derive(Clone, Debug)]
pub struct Answer {
    /// What its clock said, when it did.
    pub date: Option<DateTime<Utc>>,
    /// The key it shows, which is not yet known to be the configured one.
    pub key: Result<PublicKeyDocument, CheckError>,
}

/// Where the Stacks server's public key is read.
#[async_trait]
pub trait StacksKeySource: Send + Sync + std::fmt::Debug {
    async fn fetch(&self, server: &PeerAddress) -> Answer;
}

/// Reads it from the server, over HTTP.
///
/// `stacks_link::Client::fetch_key` does not return the answer's `Date`, which
/// is what the difference between the clocks is measured with.
#[derive(Debug)]
pub struct HttpStacksKeySource(reqwest::Client);

impl HttpStacksKeySource {
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new() -> reqwest::Result<Self> {
        reqwest::Client::builder()
            // The key is read from the configured address and no other.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map(Self)
    }
}

#[async_trait]
impl StacksKeySource for HttpStacksKeySource {
    async fn fetch(&self, server: &PeerAddress) -> Answer {
        let mut url = server.as_url().clone();
        url.set_path(&format!("{}{}", paths::STACKS_PREFIX, paths::KEY));
        match self.0.get(url).send().await {
            Ok(response) => Answer {
                date: response
                    .headers()
                    .get(DATE)
                    .and_then(|date| date.to_str().ok())
                    .and_then(|date| DateTime::parse_from_rfc2822(date).ok())
                    .map(|date| date.to_utc()),
                key: read_key(response).await,
            },
            Err(error) => Answer {
                date: None,
                key: Err(error.into()),
            },
        }
    }
}

async fn read_key(mut response: reqwest::Response) -> Result<PublicKeyDocument, CheckError> {
    if response.status() != StatusCode::OK {
        return Err(CheckError::Status(response.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX_RESPONSE_LEN {
            return Err(CheckError::NotAKey);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| CheckError::NotAKey)
}

#[cfg(test)]
#[path = "key_source_tests.rs"]
mod tests;
