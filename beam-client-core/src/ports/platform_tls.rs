//! The device's own certificate store, implemented by the foreign side.
//!
//! Two things live there that this crate cannot reach by itself: the
//! authorities the person installed on the device, which is how a server
//! behind a private CA is vouched for, and the client certificates a server
//! may demand (mTLS). A client certificate's private key never leaves the
//! platform's keystore, so this port signs with it rather than handing it
//! over.
//!
//! Every method is synchronous because rustls calls them in the middle of a
//! handshake. The core never makes a handshake on the thread a foreign caller
//! awaits on (see [`crate::client_auth::HandshakeBackend`]), so an
//! implementation may block -- on Android it has to, and `KeyChain` refuses
//! the main thread outright.

/// A signature a client certificate's key can make, by the TLS name of it.
///
/// Only the schemes both TLS 1.2 and 1.3 still allow: nothing over SHA-1.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    uniffi::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum ClientKeyScheme {
    /// ECDSA over P-256 with SHA-256.
    EcdsaP256Sha256,
    /// ECDSA over P-384 with SHA-384.
    EcdsaP384Sha384,
    /// RSASSA-PSS with SHA-256, a 32-byte salt and MGF1 over SHA-256.
    RsaPssSha256,
    /// RSASSA-PSS with SHA-384, a 48-byte salt and MGF1 over SHA-384.
    RsaPssSha384,
    /// RSASSA-PSS with SHA-512, a 64-byte salt and MGF1 over SHA-512.
    RsaPssSha512,
    /// RSASSA-PKCS1-v1_5 with SHA-256. TLS 1.2 only.
    RsaPkcs1Sha256,
    /// RSASSA-PKCS1-v1_5 with SHA-384. TLS 1.2 only.
    RsaPkcs1Sha384,
    /// RSASSA-PKCS1-v1_5 with SHA-512. TLS 1.2 only.
    RsaPkcs1Sha512,
}

/// A client certificate as the platform holds it, without its private key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClientIdentity {
    /// The certificate and its issuers, DER, leaf first.
    pub chain: Vec<Vec<u8>>,
    /// The signatures the key's type allows, preferred first. Whether the
    /// keystore really makes each is found by asking it to sign.
    pub schemes: Vec<ClientKeyScheme>,
}

/// Why the platform's certificate store did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum PlatformTlsError {
    /// The device does not trust the chain.
    #[error("the device does not trust the certificate: {detail}")]
    Untrusted {
        /// The platform's explanation.
        detail: String,
    },

    /// The client certificate is gone, or this app may no longer use it.
    #[error("the client certificate is not available: {detail}")]
    IdentityUnavailable {
        /// The platform's explanation.
        detail: String,
    },

    /// The keystore would not sign.
    #[error("the client certificate's key did not sign: {detail}")]
    SigningFailed {
        /// The platform's explanation.
        detail: String,
    },

    /// The implementation threw something this contract does not name.
    #[error("the platform's certificate store failed: {detail}")]
    Unexpected {
        /// What it threw.
        detail: String,
    },
}

/// Without this a foreign exception outside the contract is a panic in the
/// middle of a handshake.
impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformTlsError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unexpected {
            detail: error.reason,
        }
    }
}

/// The certificates installed on the device, and signing with them.
#[uniffi::export(with_foreign)]
pub trait PlatformTls: Send + Sync + std::fmt::Debug {
    /// Whether the device trusts `chain` (DER, leaf first), as presented by
    /// `host`: its authorities, the ones the person installed among them, and
    /// its validity. The core checks that the certificate covers `host`
    /// itself, so an implementation that ignores `host` widens nothing.
    fn verify_server(&self, chain: Vec<Vec<u8>>, host: String) -> Result<(), PlatformTlsError>;

    /// The client certificate the person chose under `alias`.
    fn identity(&self, alias: String) -> Result<ClientIdentity, PlatformTlsError>;

    /// Sign `message` -- the whole of it, not a digest -- with the key behind
    /// `alias`.
    fn sign(
        &self,
        alias: String,
        scheme: ClientKeyScheme,
        message: Vec<u8>,
    ) -> Result<Vec<u8>, PlatformTlsError>;
}
