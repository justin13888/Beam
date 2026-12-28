//! Checking a logout token (OpenID Connect Back-Channel Logout 1.0): the JWT an
//! identity provider posts to Beam when one of its sessions ends.
//!
//! `openidconnect` verifies ID tokens only, and a logout token is not one: it
//! must carry no `nonce`, need not name a subject, and says what it is in an
//! `events` claim. So the claims are read here, and the signature is checked
//! with the crate's own keys.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, TimeDelta, Utc};
use openidconnect::core::{
    CoreJsonWebKey, CoreJsonWebKeySet, CoreJsonWebKeyUse, CoreJwsSigningAlgorithm,
};
use openidconnect::{JsonWebKey as _, JwsSigningAlgorithm as _};
use serde::Deserialize;

use super::{LogoutClaims, LogoutTokenError};

/// The member of `events` that makes a token a logout token.
const LOGOUT_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// How old a logout token may be, whatever expiry it gives itself. A provider
/// makes one to post it, so an old one was kept by somebody.
const MAX_AGE: TimeDelta = TimeDelta::minutes(5);

/// How far ahead of Beam's the provider's clock may run.
const CLOCK_SKEW: TimeDelta = TimeDelta::seconds(60);

/// The longest logout token read. Real ones are about a kilobyte.
const MAX_LENGTH: usize = 16 * 1024;

/// Why a logout token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// No key in hand signed it: a forgery, or a key rotated in since.
    UnknownKey,
    /// Anything else, which newer keys would not change.
    Invalid(&'static str),
}

impl From<Refusal> for LogoutTokenError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(match refusal {
            Refusal::UnknownKey => "no key of the identity provider's signed it",
            Refusal::Invalid(reason) => reason,
        })
    }
}

/// What a logout token is checked against.
#[derive(Debug, Clone)]
pub(super) struct LogoutVerifier {
    pub(super) issuer: String,
    pub(super) client_id: String,
    pub(super) keys: CoreJsonWebKeySet,
    /// What the provider says it signs ID tokens with; a logout token is held
    /// to the same list.
    pub(super) algorithms: Vec<CoreJwsSigningAlgorithm>,
}

#[derive(Deserialize)]
struct Header {
    alg: CoreJwsSigningAlgorithm,
    kid: Option<String>,
    typ: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: OneOrMany,
    iat: i64,
    exp: i64,
    jti: String,
    sub: Option<String>,
    sid: Option<String>,
    #[serde(default)]
    events: serde_json::Map<String, serde_json::Value>,
    nonce: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn contains(&self, wanted: &str) -> bool {
        match self {
            Self::One(one) => one == wanted,
            Self::Many(many) => many.iter().any(|one| one == wanted),
        }
    }
}

impl LogoutVerifier {
    /// Every check section 2.6 of the specification asks for except the replay
    /// of a `jti`, which needs a memory this has none of.
    pub(super) fn verify(&self, token: &str, now: DateTime<Utc>) -> Result<LogoutClaims, Refusal> {
        if token.len() > MAX_LENGTH {
            return Err(Refusal::Invalid("it is too long"));
        }
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Refusal::Invalid("it is not a signed JWT"));
        };
        let Header { alg, kid, typ } =
            decode(header).ok_or(Refusal::Invalid("unreadable header"))?;
        // A provider that types its tokens must not have an ID token, or any
        // other kind, taken for a logout token.
        let typ_allowed = typ.is_none_or(|typ| {
            ["jwt", "logout+jwt", "application/logout+jwt"]
                .contains(&typ.to_ascii_lowercase().as_str())
        });
        if !typ_allowed {
            return Err(Refusal::Invalid("it is another type of token"));
        }
        // A shared secret would let anybody who holds Beam's sign one, and an
        // unsigned token is signed by nobody.
        if alg == CoreJwsSigningAlgorithm::None
            || alg.uses_shared_secret()
            || !self.algorithms.contains(&alg)
        {
            return Err(Refusal::Invalid("its signature algorithm is not accepted"));
        }
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| Refusal::Invalid("unreadable signature"))?;
        // What is signed is the two encoded parts and the dot between them.
        let signed = &token.as_bytes()[..header.len() + 1 + payload.len()];
        let signs = |key: &CoreJsonWebKey| {
            key.key_use()
                .is_none_or(|key_use| *key_use == CoreJsonWebKeyUse::Signature)
                && kid
                    .as_ref()
                    .is_none_or(|kid| key.key_id().is_some_and(|id| id.as_str() == kid))
                && key.verify_signature(&alg, signed, &signature).is_ok()
        };
        if !self.keys.keys().iter().any(signs) {
            return Err(Refusal::UnknownKey);
        }
        self.check_claims(
            decode(payload).ok_or(Refusal::Invalid(
                "a required claim is missing or unreadable",
            ))?,
            now,
        )
    }

    fn check_claims(&self, claims: Claims, now: DateTime<Utc>) -> Result<LogoutClaims, Refusal> {
        let Claims {
            iss,
            aud,
            iat,
            exp,
            jti,
            sub,
            sid,
            events,
            nonce,
        } = claims;
        let instant = |secs| {
            DateTime::from_timestamp(secs, 0).ok_or(Refusal::Invalid("it names an impossible time"))
        };
        let issued_at = instant(iat)?;
        let expires_at = instant(exp)?.min(issued_at + MAX_AGE);
        if iss != self.issuer {
            Err(Refusal::Invalid("it is from another issuer"))
        } else if !aud.contains(&self.client_id) {
            Err(Refusal::Invalid("it is for another client"))
        } else if issued_at > now + CLOCK_SKEW {
            Err(Refusal::Invalid("it was issued in the future"))
        } else if expires_at <= now {
            Err(Refusal::Invalid("it has expired"))
        } else if !events
            .get(LOGOUT_EVENT)
            .is_some_and(|event| event.is_object())
        {
            Err(Refusal::Invalid("it is not a logout token"))
        } else if nonce.is_some() {
            Err(Refusal::Invalid("it carries a nonce, as an ID token does"))
        } else if jti.is_empty() {
            Err(Refusal::Invalid("it has no id"))
        } else if sub.is_none() && sid.is_none() {
            Err(Refusal::Invalid("it names neither a user nor a session"))
        } else {
            Ok(LogoutClaims {
                issuer: iss,
                subject: sub,
                session: sid,
                token_id: jti,
                expires_at,
            })
        }
    }
}

fn decode<T: serde::de::DeserializeOwned>(part: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

#[cfg(test)]
#[path = "logout_tests.rs"]
pub(super) mod tests;
