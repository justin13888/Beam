//! Proving who this device is to a server that asks for a TLS client
//! certificate, and telling that refusal from an ordinary lost connection.
//!
//! The private key stays in the platform's keystore, so there is nothing here
//! to load: [`ClientAuth`] hands rustls a signing key whose every signature is
//! a call to [`PlatformTls::sign`].
//!
//! # Why the refusal has to be worked out
//!
//! No server says "a client certificate is required" in one way. In TLS 1.2
//! the handshake fails. In TLS 1.3 the client has finished its handshake
//! before the server has looked at the certificate, so the refusal arrives in
//! answer to the *request*: as an alert, or as a bare reset when the alert was
//! lost with it. And a proxy such as nginx finishes the handshake regardless
//! and answers `400` with a page of its own. What all three share is that the
//! server asked for a certificate during the handshake, so that is what
//! [`ClientAuth`] remembers, and the shape of the failure is only read
//! against it.

use crate::api::{ExecuteFuture, HttpBackend, HttpBody, TransportError};
use crate::error::BeamError;
use crate::ports::platform_tls::{ClientKeyScheme, PlatformTls, PlatformTlsError};
use crate::trust::ClientCertificateProblem;
use rustls::client::ResolvesClientCert;
use rustls::pki_types::CertificateDer;
use rustls::sign::{CertifiedKey, Signer, SigningKey};
use rustls::{AlertDescription, SignatureAlgorithm, SignatureScheme};
use std::error::Error as StdError;
use std::sync::{Arc, Mutex};

impl ClientKeyScheme {
    pub(crate) fn tls(self) -> SignatureScheme {
        match self {
            Self::EcdsaP256Sha256 => SignatureScheme::ECDSA_NISTP256_SHA256,
            Self::EcdsaP384Sha384 => SignatureScheme::ECDSA_NISTP384_SHA384,
            Self::RsaPssSha256 => SignatureScheme::RSA_PSS_SHA256,
            Self::RsaPssSha384 => SignatureScheme::RSA_PSS_SHA384,
            Self::RsaPssSha512 => SignatureScheme::RSA_PSS_SHA512,
            Self::RsaPkcs1Sha256 => SignatureScheme::RSA_PKCS1_SHA256,
            Self::RsaPkcs1Sha384 => SignatureScheme::RSA_PKCS1_SHA384,
            Self::RsaPkcs1Sha512 => SignatureScheme::RSA_PKCS1_SHA512,
        }
    }

    fn algorithm(self) -> SignatureAlgorithm {
        match self {
            Self::EcdsaP256Sha256 | Self::EcdsaP384Sha384 => SignatureAlgorithm::ECDSA,
            _ => SignatureAlgorithm::RSA,
        }
    }

    /// Whether TLS 1.3 allows a handshake signed this way.
    fn is_tls13(self) -> bool {
        !matches!(
            self,
            Self::RsaPkcs1Sha256 | Self::RsaPkcs1Sha384 | Self::RsaPkcs1Sha512
        )
    }
}

/// Whether a key that can make only `schemes` has to be offered over TLS 1.2.
///
/// An RSA key whose keystore refuses PSS: TLS 1.3 has no other RSA signature,
/// so a handshake there could only go out with no certificate at all.
#[must_use]
pub fn needs_tls12(schemes: &[ClientKeyScheme]) -> bool {
    !schemes.is_empty() && !schemes.iter().any(|scheme| scheme.is_tls13())
}

/// The signatures the key behind `alias` really makes, found by making each
/// one and checking it against the certificate.
///
/// A keystore can hold a key it will not use the way TLS needs -- RSA keys
/// that refuse PSS are the known case -- and that is only discoverable by
/// asking. Asked once, when the certificate is chosen, so that the answer is
/// "this one does not work" there and then rather than a failed handshake.
///
/// # Errors
///
/// Returns the platform's own error when the certificate cannot be read or
/// is no certificate or its key is gone, and
/// [`PlatformTlsError::SigningFailed`] when no signature checks out.
pub fn prove(
    platform: &dyn PlatformTls,
    alias: &str,
) -> Result<Vec<ClientKeyScheme>, PlatformTlsError> {
    /// Any bytes do; what matters is that the signature verifies.
    const MESSAGE: &[u8] = b"beam client certificate check";

    let identity = platform.identity(alias.to_owned())?;
    let unusable = || PlatformTlsError::IdentityUnavailable {
        detail: "the platform returned no readable certificate".to_owned(),
    };
    let leaf = identity.chain.first().ok_or_else(unusable)?;
    let (_, certificate) = x509_parser::parse_x509_certificate(leaf).map_err(|_| unusable())?;
    let public_key: &[u8] = &certificate.public_key().subject_public_key.data;
    let algorithms = rustls::crypto::ring::default_provider().signature_verification_algorithms;

    let failed = |detail: String| PlatformTlsError::SigningFailed { detail };
    let mut last = failed("the key's type is not one Beam signs with".to_owned());
    let mut proven = Vec::new();
    for scheme in identity.schemes {
        let signature = match platform.sign(alias.to_owned(), scheme, MESSAGE.to_vec()) {
            Ok(signature) => signature,
            Err(error) => {
                tracing::info!(?scheme, %error, "the client certificate's key does not sign this way");
                last = error;
                continue;
            }
        };
        let verified = algorithms
            .mapping
            .iter()
            .filter(|(tls, _)| *tls == scheme.tls())
            .flat_map(|(_, algorithms)| algorithms.iter())
            .any(|algorithm| {
                algorithm
                    .verify_signature(public_key, MESSAGE, &signature)
                    .is_ok()
            });
        if verified {
            proven.push(scheme);
        } else {
            last = failed(format!(
                "a {scheme:?} signature did not match the certificate"
            ));
        }
    }
    if proven.is_empty() {
        return Err(last);
    }
    Ok(proven)
}

impl From<&PlatformTlsError> for ClientCertificateProblem {
    /// A key that is there and does not sign is told apart from one that is
    /// gone: installing the certificate again helps only with the second.
    fn from(error: &PlatformTlsError) -> Self {
        match error {
            PlatformTlsError::SigningFailed { .. } => Self::Unusable,
            PlatformTlsError::Untrusted { .. }
            | PlatformTlsError::IdentityUnavailable { .. }
            | PlatformTlsError::Unexpected { .. } => Self::Unavailable,
        }
    }
}

/// What the last handshake that asked for a client certificate was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// No handshake has asked.
    NotAsked,
    /// It asked, and nobody has chosen a certificate for this server.
    NothingChosen,
    /// It asked, and this device could not present the chosen certificate.
    Withheld(ClientCertificateProblem),
    /// It was given the chosen certificate, which is valid until then.
    Presented { not_after_unix: Option<i64> },
}

#[derive(Debug)]
struct Seen {
    offer: Offer,
    /// Whether the server has since answered a request, which says it was
    /// content with that offer. From then on, and until the offer changes, a
    /// dropped connection is only a dropped connection; an alert still means
    /// what it says.
    answered: bool,
}

/// One server's client certificate, and how the server has taken it.
#[derive(Debug)]
pub struct ClientAuth {
    platform: Option<Arc<dyn PlatformTls>>,
    alias: Option<String>,
    /// What [`prove`] found when the certificate was chosen.
    proven: Vec<ClientKeyScheme>,
    seen: Mutex<Seen>,
}

impl ClientAuth {
    /// The certificate under `alias`, signing the ways it was `proven` to.
    /// With no platform or no alias a server that asks is offered nothing,
    /// and is remembered as having asked.
    #[must_use]
    pub fn new(
        platform: Option<Arc<dyn PlatformTls>>,
        alias: Option<String>,
        proven: Vec<ClientKeyScheme>,
    ) -> Arc<Self> {
        Arc::new(Self {
            platform,
            alias,
            proven,
            seen: Mutex::new(Seen {
                offer: Offer::NotAsked,
                answered: false,
            }),
        })
    }

    /// Whether this server's handshakes have to stay on TLS 1.2.
    #[must_use]
    pub fn needs_tls12(&self) -> bool {
        self.alias.is_some() && needs_tls12(&self.proven)
    }

    fn offered(&self, offer: Offer) {
        let mut seen = self.seen.lock().expect("client auth lock");
        if seen.offer != offer {
            *seen = Seen {
                offer,
                answered: false,
            };
        }
    }

    /// The server answered with `status`.
    pub(crate) fn answered(&self, status: u16) {
        if !CERTIFICATE_STATUSES.contains(&status) {
            self.seen.lock().expect("client auth lock").answered = true;
        }
    }

    /// The certificate and key to offer, or why there is none.
    fn certified_key(self: &Arc<Self>, offered: &[SignatureScheme]) -> Result<CertifiedKey, Offer> {
        let (Some(platform), Some(alias)) = (&self.platform, &self.alias) else {
            return Err(Offer::NothingChosen);
        };
        // Read every time rather than kept: the person can remove or replace
        // the certificate while the app runs, and handshakes are few.
        let identity = platform.identity(alias.clone()).map_err(|error| {
            tracing::warn!(%error, "the chosen client certificate could not be read");
            Offer::Withheld((&error).into())
        })?;
        let Some(leaf) = identity.chain.first() else {
            return Err(Offer::Withheld(ClientCertificateProblem::Unavailable));
        };
        // A certificate replaced under the same alias may have another type
        // of key, about which what was proven says nothing.
        let mut schemes: Vec<ClientKeyScheme> = self
            .proven
            .iter()
            .copied()
            .filter(|scheme| identity.schemes.contains(scheme))
            .collect();
        if schemes.is_empty() {
            schemes.clone_from(&identity.schemes);
        }
        let Some(first) = schemes
            .iter()
            .find(|scheme| offered.contains(&scheme.tls()))
        else {
            tracing::warn!(
                ?schemes,
                "the server accepts no signature this certificate makes"
            );
            return Err(Offer::Withheld(ClientCertificateProblem::Unusable));
        };
        let algorithm = first.algorithm();
        let not_after_unix = x509_parser::parse_x509_certificate(leaf)
            .ok()
            .map(|(_, certificate)| certificate.validity().not_after.timestamp());
        self.offered(Offer::Presented { not_after_unix });
        Ok(CertifiedKey::new(
            identity
                .chain
                .into_iter()
                .map(CertificateDer::from)
                .collect(),
            Arc::new(PlatformKey {
                auth: Arc::clone(self),
                platform: Arc::clone(platform),
                alias: alias.clone(),
                schemes,
                algorithm,
            }),
        ))
    }

    /// The error for a request that broke, when the client certificate is
    /// why: `None` where it is not, and the caller names it as it would have.
    pub(crate) fn refused_connection(
        &self,
        host: &str,
        broken: Option<&Broken>,
        now_unix: i64,
    ) -> Option<BeamError> {
        let seen = self.seen.lock().expect("client auth lock");
        let is_refusal = match broken? {
            Broken::Alert(alert) => CERTIFICATE_ALERTS.contains(alert),
            // This side gave up: with a certificate that would not sign, that
            // is why. Anything else is not about the client certificate.
            Broken::Handshake => matches!(seen.offer, Offer::Withheld(_)),
            Broken::Dropped => !seen.answered,
        };
        is_refusal
            .then(|| Self::refusal(seen.offer, host, now_unix))
            .flatten()
    }

    /// The error for an answered request, when the answer is a proxy refusing
    /// the client certificate rather than Beam refusing the request.
    ///
    /// `is_problem` says whether the answer carried a problem document, which
    /// every refusal of beam-server's own does and a proxy's never.
    pub(crate) fn refused_answer(
        &self,
        host: &str,
        status: u16,
        is_problem: bool,
        now_unix: i64,
    ) -> Option<BeamError> {
        if is_problem || !CERTIFICATE_STATUSES.contains(&status) {
            return None;
        }
        let offer = self.seen.lock().expect("client auth lock").offer;
        Self::refusal(offer, host, now_unix)
    }

    fn refusal(offer: Offer, host: &str, now_unix: i64) -> Option<BeamError> {
        let reason = match offer {
            Offer::NotAsked => return None,
            Offer::NothingChosen => {
                return Some(BeamError::ClientCertificateRequired {
                    host: host.to_owned(),
                });
            }
            Offer::Withheld(problem) => problem,
            Offer::Presented {
                not_after_unix: Some(not_after_unix),
            } if now_unix > not_after_unix => ClientCertificateProblem::Expired { not_after_unix },
            Offer::Presented { .. } => ClientCertificateProblem::Refused,
        };
        Some(BeamError::ClientCertificateRejected {
            host: host.to_owned(),
            reason,
        })
    }
}

/// How a proxy that finished the handshake refuses a client certificate:
/// nginx's `400`, or its `495` and `496` where they are let through, and the
/// `403` a rule over the handshake's result answers.
const CERTIFICATE_STATUSES: [u16; 4] = [400, 403, 495, 496];

/// The alerts a server ends a handshake with over the client's certificate.
///
/// `handshake_failure` among them, because that is what OpenSSL sends over
/// TLS 1.2 when none was presented. It has other meanings, but not once the
/// server has got as far as asking for a certificate.
const CERTIFICATE_ALERTS: [AlertDescription; 11] = [
    AlertDescription::CertificateRequired,
    AlertDescription::NoCertificate,
    AlertDescription::BadCertificate,
    AlertDescription::UnsupportedCertificate,
    AlertDescription::CertificateRevoked,
    AlertDescription::CertificateExpired,
    AlertDescription::CertificateUnknown,
    AlertDescription::UnknownCA,
    AlertDescription::AccessDenied,
    AlertDescription::DecryptError,
    AlertDescription::HandshakeFailure,
];

/// [`ClientAuth`] as rustls asks it, during a handshake.
#[derive(Debug)]
pub struct ClientCertResolver(pub Arc<ClientAuth>);

impl ResolvesClientCert for ClientCertResolver {
    /// Called only when the server asks. The authorities it names are not
    /// consulted: the person chose this certificate for this server, and a
    /// server whose list is incomplete would otherwise be sent nothing.
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        match self.0.certified_key(sigschemes) {
            Ok(key) => Some(Arc::new(key)),
            Err(offer) => {
                self.0.offered(offer);
                None
            }
        }
    }

    fn has_certs(&self) -> bool {
        self.0.alias.is_some()
    }
}

/// A private key in the platform's keystore, known here only by its alias.
#[derive(Debug, Clone)]
struct PlatformKey {
    auth: Arc<ClientAuth>,
    platform: Arc<dyn PlatformTls>,
    alias: String,
    schemes: Vec<ClientKeyScheme>,
    algorithm: SignatureAlgorithm,
}

impl SigningKey for PlatformKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        let scheme = *self
            .schemes
            .iter()
            .find(|scheme| offered.contains(&scheme.tls()))?;
        Some(Box::new(PlatformSigner {
            key: self.clone(),
            scheme,
        }))
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        self.algorithm
    }
}

#[derive(Debug)]
struct PlatformSigner {
    key: PlatformKey,
    scheme: ClientKeyScheme,
}

impl Signer for PlatformSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        let PlatformKey {
            auth,
            platform,
            alias,
            ..
        } = &self.key;
        platform
            .sign(alias.clone(), self.scheme, message.to_vec())
            .map_err(|error| {
                tracing::warn!(%error, "the chosen client certificate did not sign");
                auth.offered(Offer::Withheld((&error).into()));
                rustls::Error::General(error.to_string())
            })
    }

    fn scheme(&self) -> SignatureScheme {
        self.scheme.tls()
    }
}

/// How a connection that carried no answer broke, where that could be a
/// server refusing a client certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Broken {
    /// The server ended the TLS session and said why.
    Alert(AlertDescription),
    /// This side ended the handshake.
    Handshake,
    /// The connection closed or was reset with no word.
    Dropped,
}

impl Broken {
    /// Read `error` and everything behind it. `None` for a failure that says
    /// nothing about certificates: a refused connection, a timeout, a name
    /// that does not resolve.
    pub(crate) fn of(error: &(dyn StdError + 'static)) -> Option<Self> {
        let mut dropped = None;
        let mut next = Some(error);
        while let Some(cause) = next {
            if let Some(tls) = cause.downcast_ref::<rustls::Error>() {
                return Some(match tls {
                    rustls::Error::AlertReceived(alert) => Self::Alert(*alert),
                    _ => Self::Handshake,
                });
            }
            if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                use std::io::ErrorKind;
                if matches!(
                    io.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                        | ErrorKind::UnexpectedEof
                ) {
                    dropped = Some(Self::Dropped);
                }
                // An `io::Error`'s own `source` skips the error it wraps,
                // which is exactly where rustls puts its verdict.
                next = io
                    .get_ref()
                    .map(|inner| -> &(dyn StdError + 'static) { inner });
                continue;
            }
            if let Some(http) = cause.downcast_ref::<reqwest::Error>()
                && http.is_request()
                && !http.is_connect()
                && !http.is_timeout()
            {
                // Connected, sent, and closed on: hyper's "connection closed
                // before message completed", which has no I/O error behind it.
                dropped = Some(Self::Dropped);
            }
            next = cause.source();
        }
        dropped
    }
}

/// Runs each request, its handshake included, on the runtime rather than on
/// the thread that awaits it, and tells [`ClientAuth`] when one is answered.
///
/// UniFFI polls an exported future on whichever thread the foreign caller
/// resumes it from, which for a view model is the main thread. The handshake
/// calls [`PlatformTls`], and Android's `KeyChain` throws when it is called
/// there.
#[derive(Debug)]
pub struct HandshakeBackend {
    inner: Arc<dyn HttpBackend>,
    auth: Arc<ClientAuth>,
}

impl HandshakeBackend {
    /// `inner`, off the caller's thread.
    #[must_use]
    pub fn new(inner: Arc<dyn HttpBackend>, auth: Arc<ClientAuth>) -> Self {
        Self { inner, auth }
    }
}

impl HttpBackend for HandshakeBackend {
    fn execute(&self, request: ::http::Request<HttpBody>) -> ExecuteFuture<'_> {
        let inner = Arc::clone(&self.inner);
        let auth = Arc::clone(&self.auth);
        Box::pin(async move {
            let mut running =
                AbortOnDrop(tokio::spawn(async move { inner.execute(request).await }));
            let response = (&mut running.0)
                .await
                .map_err(TransportError::request)
                .flatten()
                .map_err(as_lost_connection)?;
            auth.answered(response.status().as_u16());
            Ok(response)
        })
    }
}

/// Class a connection that gave out under a request with the ones that never
/// opened.
///
/// reqwest reports it as a request it could not make, which reads as this
/// client's own fault: not retryable, and reason enough to drop a queued
/// position. It is how a server refuses a client certificate over TLS 1.3, and
/// how one that restarts looks to a request already on its way.
fn as_lost_connection(error: TransportError) -> TransportError {
    if Broken::of(&error).is_some() {
        TransportError::connection(error)
    } else {
        error
    }
}

/// A spawned request that ends with the call that made it: dropping a
/// `JoinHandle` alone would leave a cancelled request running.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
