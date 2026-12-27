//! The Ed25519 key Beam proves itself with to a FAPI 2.0 provider.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::pkcs8::DecodePrivateKey as _;
use ed25519_dalek::{Signer as _, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use thiserror::Error;

/// The one JWS algorithm Beam signs with. FAPI 2.0 allows it with Ed25519
/// only, which is the only kind of key [`ClientKey`] holds.
pub const SIGNING_ALGORITHM: &str = "EdDSA";

const PEM_BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
const PEM_END: &str = "-----END PRIVATE KEY-----";

/// An Ed25519 private key (`BEAM_OIDC_CLIENT_KEY`).
///
/// Read from PKCS#8 PEM, as `openssl genpkey -algorithm ed25519` prints it.
/// Line breaks may be missing or spelled `\n`, and so may the first and last
/// lines: an environment file does not always hold more than one line.
#[derive(Clone, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct ClientKey(SigningKey);

/// Why `BEAM_OIDC_CLIENT_KEY` is not a key. Never says what the value was.
#[derive(Debug, Error)]
#[error(
    "must be an Ed25519 private key in PKCS#8 PEM, as `openssl genpkey -algorithm ed25519` prints it"
)]
pub struct InvalidClientKey;

impl TryFrom<String> for ClientKey {
    type Error = InvalidClientKey;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        let text = raw.replace("\\n", "\n");
        let text = text.trim();
        let text = text.strip_prefix(PEM_BEGIN).unwrap_or(text);
        let text = text.strip_suffix(PEM_END).unwrap_or(text);
        let body: String = text.split_whitespace().collect();
        let der = STANDARD.decode(body).map_err(|_| InvalidClientKey)?;
        SigningKey::from_pkcs8_der(&der)
            .map(Self)
            .map_err(|_| InvalidClientKey)
    }
}

/// Hand-written so the private key never reaches a log line.
impl fmt::Debug for ClientKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<redacted {}>", self.thumbprint())
    }
}

impl ClientKey {
    /// The key DPoP proofs are signed with.
    ///
    /// Derived, so the two uses never share a key, and every server with this
    /// client key has the same one: a sign-in begun at one replica, or before
    /// a restart, can end at another. The input is 32 random bytes, so a
    /// plain hash under a fixed label is enough to derive from.
    pub(super) fn dpop_key(&self) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"beam/oidc/dpop-key/v1\0");
        hash.update(self.0.as_bytes());
        Self(SigningKey::from_bytes(&hash.finalize().into()))
    }

    /// The members of the public JWK that RFC 7638 hashes, which are all it
    /// needs.
    pub(super) fn bare_jwk(&self) -> Value {
        let x = URL_SAFE_NO_PAD.encode(self.0.verifying_key().as_bytes());
        json!({ "crv": "Ed25519", "kty": "OKP", "x": x })
    }

    /// The RFC 7638 thumbprint of the public key.
    pub fn thumbprint(&self) -> String {
        // `Value` prints an object's members in name order without
        // whitespace, which is the form the RFC hashes.
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.bare_jwk().to_string()))
    }

    /// The public key as the JSON Web Key an operator registers at the
    /// provider.
    pub fn public_jwk(&self) -> String {
        let mut jwk = self.bare_jwk();
        jwk["alg"] = SIGNING_ALGORITHM.into();
        jwk["kid"] = self.thumbprint().into();
        jwk["use"] = "sig".into();
        jwk.to_string()
    }

    /// A compact JWS over `claims`. `header` holds everything but `alg`.
    pub(super) fn sign(&self, mut header: Value, claims: &Value) -> String {
        header["alg"] = SIGNING_ALGORITHM.into();
        let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let signed = format!("{}.{}", encode(&header), encode(claims));
        let signature = self.0.sign(signed.as_bytes());
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8037 appendix A's key, in the PKCS#8 form of RFC 8410.
    const RFC_8037: &str = "MC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g";

    fn key() -> ClientKey {
        ClientKey::try_from(RFC_8037.to_owned()).unwrap()
    }

    #[test]
    fn a_key_is_read_from_pem_however_its_lines_were_kept() {
        for raw in [
            format!("{PEM_BEGIN}\n{RFC_8037}\n{PEM_END}\n"),
            format!("{PEM_BEGIN}\r\n{RFC_8037}\r\n{PEM_END}\r\n"),
            format!("{PEM_BEGIN}\\n{RFC_8037}\\n{PEM_END}\\n"),
            format!("{PEM_BEGIN} {RFC_8037} {PEM_END}"),
            format!(" {RFC_8037}\n"),
        ] {
            let read = ClientKey::try_from(raw.clone());
            assert_eq!(
                read.map(|key| key.thumbprint()).ok(),
                Some(key().thumbprint()),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn anything_but_an_ed25519_private_key_is_refused_without_repeating_it() {
        for raw in [
            "",
            "not a key",
            // The public half, which `openssl pkey -pubout` prints.
            "MCowBQYDK2VwAyEA11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=",
            // An X25519 key: the same shape, for another purpose.
            "MC4CAQAwBQYDK2VuBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g",
            include_str!("../../testdata/fake-idp-rs256.pem"),
        ] {
            let error = ClientKey::try_from(raw.to_owned())
                .map(|key| key.thumbprint())
                .unwrap_err()
                .to_string();
            assert!(raw.is_empty() || !error.contains(raw.trim()), "{error}");
        }
    }

    #[test]
    fn the_public_jwk_and_thumbprint_are_those_rfc_8037_publishes() {
        let jwk: Value = serde_json::from_str(&key().public_jwk()).unwrap();
        assert_eq!(
            jwk,
            json!({
                "kty": "OKP",
                "crv": "Ed25519",
                "x": "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo",
                "kid": "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k",
                "use": "sig",
                "alg": "EdDSA",
            })
        );
    }

    #[test]
    fn the_dpop_key_is_another_key_and_the_same_one_every_time() {
        assert_ne!(key().dpop_key().thumbprint(), key().thumbprint());
        assert_eq!(key().dpop_key().thumbprint(), key().dpop_key().thumbprint());
    }

    #[test]
    fn debug_output_names_the_key_without_revealing_it() {
        let shown = format!("{:?}", key());
        assert!(shown.contains(&key().thumbprint()), "{shown}");
        // The seed as an array, as a derived `Debug` would print it.
        assert!(!shown.contains("157, 97, 177"), "{shown}");
        assert!(!shown.contains(RFC_8037), "{shown}");
    }
}
