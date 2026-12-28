//! TLS configuration, and the trust-on-first-use decision that self-hosted
//! servers make unavoidable.
//!
//! Two things are settled here that nothing else can settle:
//!
//! 1. **A crypto provider is installed.** `reqwest` is built with
//!    `rustls-no-provider`, which links no provider. `ClientBuilder::build()`
//!    *panics* with "No provider set" when none has been arranged -- it does
//!    not return `Err` -- so this is not a fallback path, it is the only path.
//!    That feature also compiles in `rustls-platform-verifier`, which reqwest
//!    uses only when given no TLS configuration. Every client here is given
//!    the one this module builds, so the roots and the verdict are its own.
//! 2. **A rejected certificate is remembered.** rustls reports a verification
//!    failure as an opaque `Error`, and by the time it surfaces at the call
//!    site the certificate is gone. Without capturing it here the trust
//!    prompt would have to open a second connection to the server that just
//!    failed, and race it. [`TrustDecision`] holds what was rejected so
//!    `map_error` can turn a transport failure into
//!    [`BeamError::UntrustedCertificate`] with the details already in hand.
//!
//! The pin is over the **whole DER certificate**, not the SubjectPublicKeyInfo.
//! That is deliberate: it is the digest `openssl x509 -fingerprint -sha256`
//! and every browser certificate viewer displays, so a user comparing what the
//! app shows against what their server reports is comparing like with like.
//! `spki_sha256_base64` is carried alongside for OkHttp's `CertificatePinner`,
//! which speaks only SPKI.

use crate::client_auth::{ClientAuth, ClientCertResolver};
use crate::error::BeamError;
use crate::ports::platform_tls::PlatformTls;
use crate::trust::CertificateDetails;
use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{WebPkiServerVerifier, verify_server_name};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, RwLock};

/// The cryptography every connection of this crate is made with.
///
/// `aws-lc-rs` rather than `ring`, which has no post-quantum key exchange. A
/// handshake offers the hybrid `X25519MLKEM768` first and P-384 beside it, each
/// with its key share, so a server that has either answers without a further
/// round trip. `X25519` and P-256 are listed after them, and a server that has
/// only those asks for one, at the cost of that round trip. The order and the
/// key shares are rustls's own defaults since 0.23.49.
pub(crate) fn crypto_provider() -> CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

/// Install the process-wide rustls crypto provider, once.
///
/// Installing twice is not an error worth propagating -- another crate in the
/// same process may legitimately have installed the same provider first -- so
/// a second call is a no-op.
pub fn install_crypto_provider() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        // Ignores the result: `install_default` fails only when a provider is
        // already installed, which is the outcome this function wants anyway.
        let _ = crypto_provider().install_default();
    });
}

/// What one server's verifier rejected, and what the user has agreed to.
///
/// Shared between the verifier and the client that owns it, so trusting a
/// certificate takes effect on the next handshake without rebuilding the
/// `reqwest::Client` -- which would discard the connection pool the core's
/// API calls reuse.
#[derive(Debug, Default)]
pub struct TrustDecision {
    trusted: RwLock<Vec<String>>,
    rejected: Mutex<Option<(String, CertificateDetails)>>,
}

impl TrustDecision {
    /// A decision seeded with the fingerprints the user already accepted.
    #[must_use]
    pub fn new(trusted: Vec<String>) -> Self {
        Self {
            trusted: RwLock::new(trusted.iter().map(|value| normalize(value)).collect()),
            rejected: Mutex::new(None),
        }
    }

    /// Accept a fingerprint from now on.
    pub fn trust(&self, fingerprint: &str) {
        let normalized = normalize(fingerprint);
        let mut trusted = self.trusted.write().expect("trust lock");
        if !trusted.contains(&normalized) {
            trusted.push(normalized);
        }
    }

    /// Whether this fingerprint has been accepted.
    #[must_use]
    pub fn is_trusted(&self, fingerprint: &str) -> bool {
        self.trusted
            .read()
            .expect("trust lock")
            .contains(&normalize(fingerprint))
    }

    /// Take the certificate most recently rejected, clearing it.
    ///
    /// Taking rather than reading: a stale rejection reported against a later,
    /// unrelated network failure would show the user a trust prompt for a
    /// problem that no longer exists.
    #[must_use]
    pub fn take_rejection(&self) -> Option<(String, CertificateDetails)> {
        self.rejected.lock().expect("rejection lock").take()
    }

    fn record_rejection(&self, host: String, details: CertificateDetails) {
        *self.rejected.lock().expect("rejection lock") = Some((host, details));
    }
}

/// Compare fingerprints without being defeated by formatting.
///
/// The same digest reaches this code as `AB:CD:EF`, `ab:cd:ef` and `abcdef`
/// depending on whether it came from the UI, storage, or a paste from
/// `openssl`. Comparing the raw strings would silently reject a certificate
/// the user had already trusted.
fn normalize(fingerprint: &str) -> String {
    fingerprint
        .chars()
        .filter(char::is_ascii_hexdigit)
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a pin admits a certificate the public roots refused.
///
/// Three conditions, all required. Dropping the SAN check would turn a pin
/// into a wildcard for every host the device later connects to, and dropping
/// the window check would make a pin permanent. The whole validity window,
/// not just the far end: a certificate whose window has not opened yet is as
/// invalid as an expired one, and checking only expiry would accept one a
/// public CA would refuse.
///
/// The one rule, shared by this crate's own verifier and -- through
/// [`pinned_certificate_accepted`] -- by every platform HTTP stack that does
/// its own TLS, so the two cannot drift apart.
fn pin_admits(details: &CertificateDetails, host: &str, pinned: bool, now_unix: u64) -> bool {
    let covers = details.covers_host(host);
    let live = now_unix >= details.not_before_unix.max(0).unsigned_abs()
        && now_unix <= details.not_after_unix.max(0).unsigned_abs();
    pinned && covers && live
}

/// Whether a certificate the platform's public trust store refused may be
/// accepted anyway, because the user pinned it for `host`.
///
/// Exported for the platform HTTP stacks that do their own TLS -- Media3's
/// data sources, the image loader and downloads on Android -- so they decide
/// with the rule this crate's own verifier applies rather than a second copy
/// of it. `der` is the leaf certificate as presented, `host` the host the
/// connection was made to, `trusted_fingerprints` the whole-certificate
/// SHA-256 digests the user accepted for that server in any formatting, and
/// `now_unix` the current time in Unix seconds.
///
/// Bytes that do not parse as a certificate are never accepted, and neither
/// is a time before the epoch.
#[uniffi::export]
#[must_use]
#[expect(
    clippy::needless_pass_by_value,
    reason = "an exported function receives its arguments owned from the foreign side"
)]
pub fn pinned_certificate_accepted(
    der: Vec<u8>,
    host: String,
    trusted_fingerprints: Vec<String>,
    now_unix: i64,
) -> bool {
    let Ok(now_secs) = u64::try_from(now_unix) else {
        return false;
    };
    let Some(details) = describe(&CertificateDer::from(der), now_unix) else {
        return false;
    };
    let fingerprint = normalize(&details.sha256_fingerprint);
    let pinned = trusted_fingerprints
        .iter()
        .any(|trusted| normalize(trusted) == fingerprint);
    pin_admits(&details, &host, pinned, now_secs)
}

/// The public roots, then the authorities installed on the device, then a
/// user-approved exception.
#[derive(Debug)]
struct TofuVerifier {
    inner: Arc<WebPkiServerVerifier>,
    platform: Option<Arc<dyn PlatformTls>>,
    decision: Arc<TrustDecision>,
}

impl TofuVerifier {
    /// Whether the device's own store vouches for the chain -- a private CA
    /// the person installed -- and the certificate is for this host.
    ///
    /// The name is checked here and not left to the platform, whose check is
    /// over the chain alone: without it any certificate that CA issued would
    /// pass for this server's.
    fn platform_admits(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        host: &str,
    ) -> bool {
        let Some(platform) = &self.platform else {
            return false;
        };
        let covers = ParsedCertificate::try_from(end_entity)
            .and_then(|certificate| verify_server_name(&certificate, server_name))
            .is_ok();
        if !covers {
            return false;
        }
        let chain = std::iter::once(end_entity)
            .chain(intermediates)
            .map(|certificate| certificate.to_vec())
            .collect();
        match platform.verify_server(chain, host.to_owned()) {
            Ok(()) => true,
            Err(error) => {
                tracing::info!(host, %error, "the device does not vouch for this certificate");
                false
            }
        }
    }
}

impl ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // The public trust store is always consulted first. A certificate that
        // verifies normally never reaches the pinning path, so a pin can only
        // ever widen trust for one specific certificate -- it can never be the
        // reason a publicly-valid certificate is rejected.
        let public = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        let Err(public_error) = public else {
            return Ok(ServerCertVerified::assertion());
        };

        let host = match server_name {
            ServerName::DnsName(name) => name.as_ref().to_owned(),
            // Spelled the way the URL and `render_ip`'s SANs spell it -- dotted
            // quad, or IPv6 without brackets -- so `covers_host` can match it
            // and the trust prompt names the host the user typed.
            ServerName::IpAddress(address) => std::net::IpAddr::from(*address).to_string(),
            _ => String::new(),
        };

        if self.platform_admits(end_entity, intermediates, server_name, &host) {
            return Ok(ServerCertVerified::assertion());
        }

        let Some(details) = describe(end_entity, now.as_secs().cast_signed()) else {
            // Unparseable certificates are rejected outright rather than
            // offered to the user: there is nothing truthful to show them.
            return Err(public_error);
        };

        let pinned = self.decision.is_trusted(&details.sha256_fingerprint);
        if pin_admits(&details, &host, pinned, now.as_secs()) {
            return Ok(ServerCertVerified::assertion());
        }

        self.decision.record_rejection(host, details);
        Err(public_error)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// A rustls configuration that honours public roots, the device's own store
/// and this server's pins, and answers a server that asks who the device is
/// with the client certificate `auth` holds.
///
/// # Errors
///
/// Returns [`BeamError::Network`] when the verifier cannot be constructed,
/// which in practice means the bundled root store is empty, or when the crypto
/// provider has no cipher suite for the TLS version asked for.
pub fn client_config(
    decision: Arc<TrustDecision>,
    platform: Option<Arc<dyn PlatformTls>>,
    auth: Arc<ClientAuth>,
) -> Result<rustls::ClientConfig, BeamError> {
    install_crypto_provider();

    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(crypto_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
        .build()
        .map_err(|error| BeamError::Network {
            detail: format!("could not build the certificate verifier: {error}"),
            retryable: false,
        })?;

    let versions = if auth.needs_tls12() {
        &[&rustls::version::TLS12][..]
    } else {
        rustls::DEFAULT_VERSIONS
    };
    // Given its provider rather than taking the process-wide one, which another
    // crate may have installed first and which need not offer the hybrid.
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(|error| BeamError::Network {
            detail: format!("could not configure TLS: {error}"),
            retryable: false,
        })?;
    Ok(builder
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TofuVerifier {
            inner,
            platform,
            decision,
        }))
        .with_client_cert_resolver(Arc::new(ClientCertResolver(auth))))
}

/// Everything a trust prompt needs, read out of a DER certificate.
///
/// `now_unix` is the time, in Unix seconds, that `is_expired` is decided
/// against: the caller's handshake or platform time, so the expiry the prompt
/// shows is the one the validity window was checked at, never a second read
/// of the wall clock.
///
/// Returns `None` when the bytes do not parse as X.509 at all.
#[must_use]
pub fn describe(der: &CertificateDer<'_>, now_unix: i64) -> Option<CertificateDetails> {
    use x509_parser::prelude::*;

    let (_, certificate) = X509Certificate::from_der(der.as_ref()).ok()?;

    let sha256_fingerprint = {
        let digest = Sha256::digest(der.as_ref());
        digest
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    };

    let spki_sha256_base64 = base64::engine::general_purpose::STANDARD
        .encode(Sha256::digest(certificate.tbs_certificate.subject_pki.raw));

    let subject_alt_names = certificate
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|extension| {
            extension
                .value
                .general_names
                .iter()
                .filter_map(|name| match name {
                    GeneralName::DNSName(value) => Some((*value).to_owned()),
                    GeneralName::IPAddress(bytes) => render_ip(bytes),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let subject = certificate.subject().to_string();
    let issuer = certificate.issuer().to_string();
    let not_before_unix = certificate.validity().not_before.timestamp();
    let not_after_unix = certificate.validity().not_after.timestamp();

    Some(CertificateDetails {
        sha256_fingerprint,
        spki_sha256_base64,
        is_self_signed: subject == issuer,
        subject,
        issuer,
        not_before_unix,
        not_after_unix,
        subject_alt_names,
        serial_hex: certificate.raw_serial_as_string().replace(':', ""),
        is_expired: now_unix > not_after_unix,
    })
}

/// Render an `iPAddress` SAN, which arrives as raw network-order bytes.
fn render_ip(bytes: &[u8]) -> Option<String> {
    match bytes.len() {
        4 => {
            let octets: [u8; 4] = bytes.try_into().ok()?;
            Some(std::net::Ipv4Addr::from(octets).to_string())
        }
        16 => {
            let octets: [u8; 16] = bytes.try_into().ok()?;
            Some(std::net::Ipv6Addr::from(octets).to_string())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::CertificateDer;

    /// A fixed instant (2027-01-15) inside the validity window `rcgen` gives a
    /// certificate by default, for the cases whose subject is not expiry.
    const NOW: i64 = 1_800_000_000;

    /// A real self-signed certificate for the given SANs.
    fn certificate(sans: &[&str]) -> CertificateDer<'static> {
        let names: Vec<String> = sans.iter().map(|name| (*name).to_owned()).collect();
        let certified = rcgen::generate_simple_self_signed(names).expect("generate");
        certified.cert.der().clone()
    }

    #[test]
    fn a_certificate_is_described_from_its_der() {
        let der = certificate(&["beam.local", "192.168.1.10"]);
        let details = describe(&der, NOW).expect("a generated certificate parses");

        assert!(details.is_self_signed);
        assert!(!details.is_expired);
        assert!(details.covers_host("beam.local"));
        assert!(details.covers_host("192.168.1.10"));
        assert!(!details.covers_host("elsewhere.local"));
        // 32 bytes rendered as colon-separated hex pairs.
        assert_eq!(details.sha256_fingerprint.len(), 32 * 3 - 1);
        assert!(!details.spki_sha256_base64.is_empty());
    }

    /// A certificate whose validity ended reads as expired, which the trust
    /// prompt shows rather than inviting the user to accept it unawares. Its
    /// last valid second is still inside the window -- the same inclusive end
    /// `pin_admits` checks -- so the prompt and the verifier agree there.
    #[test]
    fn a_certificate_expires_only_after_its_last_valid_second() {
        let mut params =
            rcgen::CertificateParams::new(vec!["beam.local".to_owned()]).expect("params");
        params.not_before = rcgen::date_time_ymd(2000, 1, 1);
        params.not_after = rcgen::date_time_ymd(2001, 1, 1);
        let key = rcgen::KeyPair::generate().expect("a key");
        let der = params.self_signed(&key).expect("signed").der().clone();
        let not_after = describe(&der, NOW).expect("parses").not_after_unix;

        let at_the_end = describe(&der, not_after).expect("parses");
        assert!(
            !at_the_end.is_expired,
            "a certificate is valid through its notAfter second"
        );

        let one_second_later = describe(&der, not_after + 1).expect("parses");
        assert!(one_second_later.is_expired);

        let pinned = vec![at_the_end.sha256_fingerprint];
        assert!(
            pinned_certificate_accepted(
                der.to_vec(),
                "beam.local".to_owned(),
                pinned.clone(),
                not_after
            ),
            "the verifier admits the same last second the prompt calls unexpired"
        );
        assert!(!pinned_certificate_accepted(
            der.to_vec(),
            "beam.local".to_owned(),
            pinned,
            not_after + 1
        ));
    }

    /// An IPv6 SAN is rendered as the address is written, so a server
    /// reached by one can be matched against it.
    #[test]
    fn an_ipv6_subject_alt_name_is_rendered_as_written() {
        let details = describe(&certificate(&["fd00::10"]), NOW).expect("parses");

        assert_eq!(details.subject_alt_names, vec!["fd00::10".to_owned()]);
        assert!(details.covers_host("fd00::10"));
    }

    #[test]
    fn the_fingerprint_is_over_the_whole_certificate() {
        // The digest must match what `openssl x509 -fingerprint -sha256`
        // prints, because that is what a user is asked to compare against.
        let der = certificate(&["beam.local"]);
        let details = describe(&der, NOW).expect("parses");

        let expected = Sha256::digest(der.as_ref())
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        assert_eq!(details.sha256_fingerprint, expected);
    }

    #[test]
    fn two_certificates_do_not_share_a_fingerprint() {
        let first = describe(&certificate(&["beam.local"]), NOW).expect("parses");
        let second = describe(&certificate(&["beam.local"]), NOW).expect("parses");
        assert_ne!(first.sha256_fingerprint, second.sha256_fingerprint);
    }

    #[test]
    fn bytes_that_are_not_a_certificate_describe_as_nothing() {
        let garbage = CertificateDer::from(vec![0x00, 0x01, 0x02, 0x03]);
        assert!(describe(&garbage, NOW).is_none());
    }

    #[test]
    fn a_fingerprint_is_matched_regardless_of_formatting() {
        let decision = TrustDecision::new(vec!["AB:CD:EF".to_owned()]);
        assert!(decision.is_trusted("ab:cd:ef"));
        assert!(decision.is_trusted("abcdef"));
        assert!(decision.is_trusted("AB CD EF"));
        assert!(!decision.is_trusted("AB:CD:E0"));
    }

    #[test]
    fn trusting_a_fingerprint_takes_effect_without_a_rebuild() {
        let decision = TrustDecision::new(Vec::new());
        assert!(!decision.is_trusted("AA:BB"));

        decision.trust("aa:bb");
        assert!(decision.is_trusted("AA:BB"));

        // Trusting twice must not accumulate duplicates.
        decision.trust("AA:BB");
        assert_eq!(decision.trusted.read().expect("lock").len(), 1);
    }

    #[test]
    fn a_rejection_is_taken_exactly_once() {
        let decision = TrustDecision::new(Vec::new());
        assert!(decision.take_rejection().is_none());

        let details = describe(&certificate(&["beam.local"]), NOW).expect("parses");
        decision.record_rejection("beam.local".to_owned(), details);

        assert!(decision.take_rejection().is_some());
        assert!(
            decision.take_rejection().is_none(),
            "a stale rejection would prompt about a problem that no longer exists"
        );
    }

    #[test]
    fn an_untrusted_self_signed_certificate_is_rejected_and_recorded() {
        install_crypto_provider();
        let decision = Arc::new(TrustDecision::new(Vec::new()));
        let verifier = verifier(Arc::clone(&decision));
        let der = certificate(&["beam.local"]);

        let outcome = verifier.verify_server_cert(
            &der,
            &[],
            &ServerName::try_from("beam.local").expect("name"),
            &[],
            UnixTime::now(),
        );

        assert!(outcome.is_err(), "an unpinned self-signed cert must fail");
        let (host, details) = decision.take_rejection().expect("the prompt needs details");
        assert_eq!(host, "beam.local");
        assert!(details.is_self_signed);
    }

    #[test]
    fn a_pinned_certificate_is_accepted_for_the_host_it_covers() {
        install_crypto_provider();
        let der = certificate(&["beam.local"]);
        let details = describe(&der, NOW).expect("parses");
        let decision = Arc::new(TrustDecision::new(vec![details.sha256_fingerprint]));
        let verifier = verifier(Arc::clone(&decision));

        let outcome = verifier.verify_server_cert(
            &der,
            &[],
            &ServerName::try_from("beam.local").expect("name"),
            &[],
            UnixTime::now(),
        );

        assert!(outcome.is_ok(), "the user pinned this exact certificate");
        assert!(decision.take_rejection().is_none());
    }

    /// A server added by IP address names that address in the trust prompt,
    /// spelled as the URL and the SAN spell it, and is admitted once pinned.
    #[test]
    fn a_pinned_certificate_is_accepted_for_the_address_it_covers() {
        install_crypto_provider();
        for address_text in ["192.168.1.10", "fd00::10"] {
            let der = certificate(&[address_text]);
            let details = describe(&der, NOW).expect("parses");
            let address = ServerName::try_from(address_text).expect("an address");

            let unpinned = Arc::new(TrustDecision::new(Vec::new()));
            let refused = verifier(Arc::clone(&unpinned)).verify_server_cert(
                &der,
                &[],
                &address,
                &[],
                UnixTime::now(),
            );
            assert!(
                refused.is_err(),
                "{address_text}: an unpinned self-signed cert must fail"
            );
            let (host, _) = unpinned
                .take_rejection()
                .expect("the rejection is recorded");
            assert_eq!(host, address_text);

            let pinned = Arc::new(TrustDecision::new(vec![details.sha256_fingerprint]));
            let outcome = verifier(Arc::clone(&pinned)).verify_server_cert(
                &der,
                &[],
                &address,
                &[],
                UnixTime::now(),
            );
            assert!(
                outcome.is_ok(),
                "{address_text}: the user pinned this exact certificate"
            );
            assert!(pinned.take_rejection().is_none());
        }
    }

    #[test]
    fn a_pin_does_not_generalise_to_another_host() {
        // The bug this guards against: treating a pin as "trust this
        // certificate everywhere" rather than "trust it for this server". A
        // certificate pinned for the home server would otherwise be accepted
        // for any host that could present it.
        install_crypto_provider();
        let der = certificate(&["beam.local"]);
        let details = describe(&der, NOW).expect("parses");
        let decision = Arc::new(TrustDecision::new(vec![details.sha256_fingerprint]));
        let verifier = verifier(Arc::clone(&decision));

        let outcome = verifier.verify_server_cert(
            &der,
            &[],
            &ServerName::try_from("bank.example.com").expect("name"),
            &[],
            UnixTime::now(),
        );

        assert!(outcome.is_err(), "a pin is per-host, never a wildcard");
    }

    #[test]
    fn an_unrelated_certificate_is_rejected_even_when_another_is_pinned() {
        install_crypto_provider();
        let pinned = describe(&certificate(&["beam.local"]), NOW).expect("parses");
        let decision = Arc::new(TrustDecision::new(vec![pinned.sha256_fingerprint]));
        let verifier = verifier(Arc::clone(&decision));

        // A different certificate for the same host -- the substitution a
        // pin exists to detect.
        let impostor = certificate(&["beam.local"]);
        let outcome = verifier.verify_server_cert(
            &impostor,
            &[],
            &ServerName::try_from("beam.local").expect("name"),
            &[],
            UnixTime::now(),
        );

        assert!(outcome.is_err(), "only the pinned certificate is accepted");
    }

    fn verifier(decision: Arc<TrustDecision>) -> TofuVerifier {
        install_crypto_provider();
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = crypto_provider();
        let inner =
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(provider))
                .build()
                .expect("verifier builds");
        TofuVerifier {
            inner,
            platform: None,
            decision,
        }
    }

    #[test]
    fn a_pinned_certificate_is_rejected_outside_its_validity_window() {
        // Both ends of the window. Checking only expiry would accept a
        // certificate a public CA would refuse for not having started yet.
        install_crypto_provider();
        let der = certificate(&["beam.local"]);
        let details = describe(&der, NOW).expect("parses");
        let decision = Arc::new(TrustDecision::new(vec![details.sha256_fingerprint.clone()]));
        let verifier = verifier(Arc::clone(&decision));
        let name = ServerName::try_from("beam.local").expect("name");

        let before_it_starts = UnixTime::since_unix_epoch(std::time::Duration::from_secs(
            details
                .not_before_unix
                .max(0)
                .unsigned_abs()
                .saturating_sub(3_600),
        ));
        assert!(
            verifier
                .verify_server_cert(&der, &[], &name, &[], before_it_starts)
                .is_err(),
            "a certificate whose validity has not begun must be refused"
        );
        let (_, not_yet_valid) = decision
            .take_rejection()
            .expect("the rejection is recorded");
        assert!(
            !not_yet_valid.is_expired,
            "the prompt's expiry is decided at the handshake's time"
        );

        let after_it_ends = UnixTime::since_unix_epoch(std::time::Duration::from_secs(
            details.not_after_unix.max(0).unsigned_abs() + 3_600,
        ));
        assert!(
            verifier
                .verify_server_cert(&der, &[], &name, &[], after_it_ends)
                .is_err(),
            "an expired certificate must be refused even when pinned"
        );
        let (_, expired) = decision
            .take_rejection()
            .expect("the rejection is recorded");
        assert!(
            expired.is_expired,
            "the prompt's expiry is decided at the handshake's time, not the wall clock's"
        );
    }

    #[test]
    fn a_client_config_can_be_built() {
        // Guards the panic this module exists to prevent: without an installed
        // provider, building a client aborts the process.
        let config = client_config(
            Arc::new(TrustDecision::new(Vec::new())),
            None,
            ClientAuth::new(None, None, Vec::new()),
        );
        assert!(config.is_ok());
        assert!(
            reqwest::Client::builder()
                .use_preconfigured_tls(config.expect("config"))
                .build()
                .is_ok()
        );
    }

    #[test]
    fn a_pin_is_honoured_only_for_its_host_and_window() {
        // The exported predicate the platform HTTP stacks call. Each case
        // breaks exactly one of the three conditions, so none of them can be
        // dropped without a case failing.
        let der = certificate(&["beam.local"]);
        let details = describe(&der, NOW).expect("parses");
        let pinned = vec![details.sha256_fingerprint.clone()];
        let inside = details.not_before_unix + 60;
        let before = details.not_before_unix - 3_600;
        let after = details.not_after_unix + 3_600;
        let unrelated = describe(&certificate(&["beam.local"]), NOW)
            .expect("parses")
            .sha256_fingerprint;

        let accepted = |host: &str, trusted: &[String], now: i64| {
            pinned_certificate_accepted(der.to_vec(), host.to_owned(), trusted.to_vec(), now)
        };

        assert!(
            accepted("beam.local", &pinned, inside),
            "pinned, covered, live"
        );
        assert!(
            accepted(
                "beam.local",
                &[details.sha256_fingerprint.replace(':', "").to_lowercase()],
                inside
            ),
            "a pin stored in another formatting still matches"
        );
        assert!(
            !accepted("bank.example.com", &pinned, inside),
            "another host"
        );
        assert!(
            !accepted("beam.local", &pinned, before),
            "before the window opens"
        );
        assert!(
            !accepted("beam.local", &pinned, after),
            "after the window closes"
        );
        assert!(!accepted("beam.local", &[], inside), "nothing pinned");
        assert!(
            !accepted("beam.local", &[unrelated], inside),
            "another certificate pinned"
        );
        assert!(
            !accepted("beam.local", &pinned, -1),
            "a time before the epoch"
        );
        assert!(
            !pinned_certificate_accepted(vec![0x00, 0x01], "beam.local".to_owned(), pinned, inside),
            "bytes that are not a certificate"
        );
    }
}
