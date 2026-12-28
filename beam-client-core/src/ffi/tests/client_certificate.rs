//! Servers behind a private CA, a demand for a client certificate, or both,
//! and servers with one key exchange, over real handshakes with a terminator
//! on loopback.

mod terminator;

use super::*;
use crate::trust::ClientCertificateProblem;
use rustls::crypto::SupportedKxGroup;
use rustls::crypto::aws_lc_rs::kx_group::{SECP384R1, X25519, X25519MLKEM768};
use rustls::version::{TLS12, TLS13};
use rustls::{HandshakeKind, ProtocolVersion};
use terminator::{Answer, Authority, Device, Fault, Leaf, Policy, Terminator};

const ALIAS: &str = "Ada's phone";
const HOST: &str = "127.0.0.1";

fn healthy(_presented: bool) -> (&'static str, String, String) {
    (
        "200 OK",
        "content-type: application/json\r\n".to_owned(),
        health_body("healthy"),
    )
}

fn health_body(status: &str) -> String {
    format!(
        r#"{{"status":"{status}","version":"0.2.0","uptime_secs":1,
            "checked_at":"2026-01-01T00:00:00Z",
            "checks":{{"database":{{"status":"ok","detail":null}}}}}}"#
    )
}

/// Everything one test needs: a device that trusts the authority, and a
/// client over it.
struct Setup {
    authority: Authority,
    server: Leaf,
    device: Arc<Device>,
    storage: Arc<InMemoryKeyValueStore>,
    client: Arc<BeamClient>,
}

impl Setup {
    fn new() -> Self {
        let authority = Authority::new("Home CA");
        let device = Device::trusting(&authority);
        let storage = Arc::new(InMemoryKeyValueStore::new());
        Self {
            server: authority.server(HOST),
            client: BeamClient::with_platform_tls(
                Arc::clone(&storage) as Arc<dyn KeyValueStore>,
                Arc::clone(&device) as _,
            ),
            authority,
            device,
            storage,
        }
    }

    fn start(
        &self,
        versions: &[&'static rustls::SupportedProtocolVersion],
        policy: Policy,
        answer: Answer,
    ) -> Terminator {
        Terminator::start(&self.server, &self.authority, versions, policy, answer)
    }

    async fn add(&self, terminator: &Terminator) -> String {
        add(&self.client, terminator).await
    }

    /// Install `leaf` on the device and choose it for `server`.
    async fn choose(&self, server: &str, leaf: &Leaf) -> Result<(), BeamError> {
        self.device.install(ALIAS, leaf);
        self.client
            .set_client_certificate(server.to_owned(), Some(ALIAS.to_owned()))
            .await
    }
}

async fn add(client: &BeamClient, terminator: &Terminator) -> String {
    client
        .add_server(terminator.url(), None)
        .await
        .expect("adding a server is offline")
        .id
}

fn required() -> BeamError {
    BeamError::ClientCertificateRequired {
        host: HOST.to_owned(),
    }
}

fn rejected(reason: ClientCertificateProblem) -> BeamError {
    BeamError::ClientCertificateRejected {
        host: HOST.to_owned(),
        reason,
    }
}

#[tokio::test]
async fn every_kind_of_key_proves_the_device_over_both_versions() {
    let setup = Setup::new();
    for algorithm in [
        &rcgen::PKCS_RSA_SHA256,
        &rcgen::PKCS_ECDSA_P256_SHA256,
        &rcgen::PKCS_ECDSA_P384_SHA384,
    ] {
        for version in [&TLS12, &TLS13] {
            let terminator = setup.start(&[version], Policy::Require, healthy);
            let id = setup.add(&terminator).await;
            let leaf = setup.authority.client(algorithm, None);

            setup.choose(&id, &leaf).await.expect("usable");
            setup
                .client
                .probe_server(id)
                .await
                .unwrap_or_else(|error| panic!("{algorithm:?} over {version:?}: {error:?}"));

            let arrivals = terminator.arrivals();
            assert_eq!(arrivals.len(), 1);
            assert_eq!(arrivals[0].version, version.version);
            assert_eq!(arrivals[0].client, Some(leaf.der.to_vec()));
        }
    }
}

/// A server with nothing but the hybrid key exchange is reachable, and so is
/// one that has only a classical one. The hybrid and P-384 are met on a key
/// share sent up front, which is what a full handshake with no retry request
/// shows: they are preferred, not merely listed. X25519 has to be asked for,
/// which costs a round trip and nothing else.
#[tokio::test]
async fn a_server_with_one_key_exchange_is_met_on_it() {
    let setup = Setup::new();
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    for (only, handshake) in [
        (X25519MLKEM768, HandshakeKind::Full),
        (SECP384R1, HandshakeKind::Full),
        (X25519, HandshakeKind::FullWithHelloRetryRequest),
    ] {
        let name = SupportedKxGroup::name(only);
        let terminator = Terminator::start_exchanging(
            vec![only],
            &setup.server,
            &setup.authority,
            &[&TLS13],
            Policy::Require,
            healthy,
        );
        let id = setup.add(&terminator).await;

        setup.choose(&id, &leaf).await.expect("usable");
        setup
            .client
            .probe_server(id)
            .await
            .unwrap_or_else(|error| panic!("{name:?}: {error:?}"));

        let arrivals = terminator.arrivals();
        assert_eq!(arrivals.len(), 1);
        assert_eq!(arrivals[0].group, name);
        assert_eq!(arrivals[0].handshake, handshake, "{name:?}");
        assert_eq!(arrivals[0].client, Some(leaf.der.to_vec()));
    }
}

/// An RSA key whose keystore will not make a PSS signature has none that TLS
/// 1.3 accepts, so a server offering both has to be met on 1.2.
#[tokio::test]
async fn a_key_that_cannot_sign_pss_is_offered_over_tls_1_2() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS12, &TLS13], Policy::Require, healthy);
    let id = sign_in_to(&setup.client, &terminator.url(), "cookie").await;
    setup.device.break_with(Fault::NoPss);
    let leaf = setup.authority.client(&rcgen::PKCS_RSA_SHA256, None);

    setup.choose(&id, &leaf).await.expect("usable");
    setup.client.probe_server(id).await.expect("reachable");

    assert_eq!(terminator.arrivals()[0].version, ProtocolVersion::TLSv1_2);
    let config = setup.client.server_http_config().expect("a config");
    assert_eq!(config.client_certificate_alias.as_deref(), Some(ALIAS));
    assert!(config.client_certificate_needs_tls12);
}

/// The device's authorities vouch for the server with no pin and no prompt --
/// and only for the host the certificate names, which the device itself does
/// not check.
#[tokio::test]
async fn an_installed_authority_vouches_for_its_own_hosts_only() {
    let mut setup = Setup::new();
    let ours = setup.start(&[&TLS13], Policy::Ignore, healthy);
    let id = setup.add(&ours).await;
    setup.client.probe_server(id).await.expect("vouched for");

    setup.server = setup.authority.server("elsewhere.test");
    let theirs = setup.start(&[&TLS13], Policy::Ignore, healthy);
    let id = setup.add(&theirs).await;
    let error = setup.client.probe_server(id).await.expect_err("refused");
    assert!(
        matches!(&error, BeamError::UntrustedCertificate { host, .. } if host == HOST),
        "{error:?}"
    );
    assert!(theirs.arrivals().is_empty());
}

#[tokio::test]
async fn an_authority_nobody_installed_is_still_a_certificate_to_trust() {
    let setup = Setup::new();
    let stranger = Authority::new("Somebody else's CA");
    let terminator = Terminator::start(
        &stranger.server(HOST),
        &setup.authority,
        &[&TLS13],
        Policy::Ignore,
        healthy,
    );
    let id = setup.add(&terminator).await;

    let error = setup
        .client
        .probe_server(id.clone())
        .await
        .expect_err("refused");
    let BeamError::UntrustedCertificate { details, .. } = error else {
        panic!("expected an untrusted certificate, got {error:?}");
    };

    // The pin still works beside the platform's store.
    setup
        .client
        .trust_certificate(id.clone(), details.sha256_fingerprint)
        .await
        .expect("trusted");
    setup.client.probe_server(id).await.expect("pinned");
}

/// Refused with an alert or with silence, over either version: the four ways a
/// terminator that insists turns away a device that has chosen nothing.
#[tokio::test]
async fn a_demand_nothing_answers_asks_for_a_certificate() {
    let setup = Setup::new();
    // Apple's client passes no platform, and must hear the same.
    let plain = BeamClient::new(Arc::new(InMemoryKeyValueStore::new()));
    for version in [&TLS12, &TLS13] {
        for policy in [Policy::Require, Policy::RequireSilently] {
            let terminator = setup.start(&[version], policy, healthy);
            let id = setup.add(&terminator).await;
            let error = setup.client.probe_server(id).await.expect_err("refused");
            assert_eq!(error, required(), "{version:?}, {policy:?}");

            let id = add(&plain, &terminator).await;
            let fingerprint = crate::tls::describe(&setup.server.der, 0)
                .expect("readable")
                .sha256_fingerprint;
            plain
                .trust_certificate(id.clone(), fingerprint)
                .await
                .expect("trusted");
            let error = plain.probe_server(id).await.expect_err("refused");
            assert_eq!(error, required(), "{version:?}, {policy:?}, no platform");
        }
    }
}

#[tokio::test]
async fn a_certificate_the_server_does_not_accept_is_named_as_refused() {
    let setup = Setup::new();
    let stranger = Authority::new("Somebody else's CA");
    for version in [&TLS12, &TLS13] {
        for policy in [Policy::Require, Policy::RequireSilently] {
            let terminator = setup.start(&[version], policy, healthy);
            let id = setup.add(&terminator).await;

            let foreign = stranger.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
            setup.choose(&id, &foreign).await.expect("it signs");
            let error = setup
                .client
                .probe_server(id.clone())
                .await
                .expect_err("refused");
            assert_eq!(
                error,
                rejected(ClientCertificateProblem::Refused),
                "{version:?}, {policy:?}"
            );

            let expired = setup
                .authority
                .client(&rcgen::PKCS_ECDSA_P256_SHA256, Some((2020, 1, 1)));
            setup.choose(&id, &expired).await.expect("it signs");
            let error = setup.client.probe_server(id).await.expect_err("refused");
            assert_eq!(
                error,
                rejected(ClientCertificateProblem::Expired {
                    not_after_unix: 1_577_836_800
                }),
                "{version:?}, {policy:?}"
            );
        }
    }
}

/// nginx completes the handshake and answers with a page of its own.
#[tokio::test]
async fn a_proxy_that_refuses_in_http_is_understood() {
    fn page(status: &'static str) -> (&'static str, String, String) {
        (
            status,
            "content-type: text/html\r\n".to_owned(),
            "<html>No required SSL certificate was sent</html>".to_owned(),
        )
    }
    let answers: [Answer; 4] = [
        |_| page("400 Bad Request"),
        |_| page("403 Forbidden"),
        |_| page("495 SSL Certificate Error"),
        |_| page("496 SSL Certificate Required"),
    ];

    let setup = Setup::new();
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    for answer in answers {
        let status = answer(false).0;
        let terminator = setup.start(&[&TLS13], Policy::Ask, answer);
        let id = setup.add(&terminator).await;
        let error = setup
            .client
            .probe_server(id.clone())
            .await
            .expect_err("refused");
        assert_eq!(error, required(), "{status}");

        setup.choose(&id, &leaf).await.expect("usable");
        let error = setup.client.probe_server(id).await.expect_err("refused");
        assert_eq!(
            error,
            rejected(ClientCertificateProblem::Refused),
            "{status}"
        );
    }

    // The same page from a server that never asked is not about one.
    let terminator = setup.start(&[&TLS13], Policy::Ignore, answers[0]);
    let id = setup.add(&terminator).await;
    let error = setup.client.probe_server(id).await.expect_err("refused");
    assert!(
        !matches!(
            error,
            BeamError::ClientCertificateRequired { .. }
                | BeamError::ClientCertificateRejected { .. }
        ),
        "{error:?}"
    );
}

/// Beam's own refusals carry a problem document, and are Beam's to explain
/// even behind a terminator that asks for a certificate.
#[tokio::test]
async fn a_refusal_of_beams_own_is_not_mistaken_for_the_proxys() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Ask, |_| {
        (
            "403 Forbidden",
            "content-type: application/problem+json\r\n".to_owned(),
            r#"{"type":"https://beam.justinchung.net/reference/errors/#forbidden",
                "title":"Forbidden","status":403,"detail":"Administrators only."}"#
                .to_owned(),
        )
    });
    let id = setup.add(&terminator).await;
    setup.client.select_server(id).await.expect("selected");

    let error = setup.client.health().await.expect_err("refused");

    assert!(
        !matches!(error, BeamError::ClientCertificateRequired { .. }),
        "{error:?}"
    );
}

/// Once a server has answered, a dropped connection is only that. A LAN server
/// restarting must not send its viewer to choose another certificate.
#[tokio::test]
async fn a_connection_lost_after_an_answer_is_a_network_failure() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let id = setup.add(&terminator).await;
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    setup.choose(&id, &leaf).await.expect("usable");
    setup
        .client
        .probe_server(id.clone())
        .await
        .expect("reachable");

    let dropped = failure_broken_by(crate::client_auth::Broken::Dropped);
    let error = setup.client.fail(&id, &dropped).await;
    assert!(
        matches!(
            error,
            BeamError::Network {
                retryable: true,
                ..
            }
        ),
        "{error:?}"
    );

    // An alert is the server's word, whenever it comes.
    let revoked = failure_broken_by(crate::client_auth::Broken::Alert(
        rustls::AlertDescription::CertificateRevoked,
    ));
    assert_eq!(
        setup.client.fail(&id, &revoked).await,
        rejected(ClientCertificateProblem::Refused)
    );
}

fn failure_broken_by(broken: crate::client_auth::Broken) -> TransportFailure {
    TransportFailure {
        broken: Some(broken),
        ..failure(FailureKind::Unreachable, None)
    }
}

/// Removed in the device's settings, or its key gone bad, after it was chosen:
/// only the first is a reason to install it again.
#[tokio::test]
async fn a_certificate_the_device_lost_is_told_from_one_that_stopped_signing() {
    let setup = Setup::new();
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    for version in [&TLS12, &TLS13] {
        let terminator = setup.start(&[version], Policy::Require, healthy);
        let id = setup.add(&terminator).await;
        setup.choose(&id, &leaf).await.expect("usable");
        setup.device.remove(ALIAS);

        let error = setup.client.probe_server(id).await.expect_err("refused");

        assert_eq!(
            error,
            rejected(ClientCertificateProblem::Unavailable),
            "{version:?}"
        );
    }

    // Replaced under the same name by one no server here takes.
    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let id = setup.add(&terminator).await;
    setup.choose(&id, &leaf).await.expect("usable");
    let ed25519 = setup.authority.client(&rcgen::PKCS_ED25519, None);
    setup.device.install(ALIAS, &ed25519);
    assert_eq!(
        setup.client.probe_server(id).await.expect_err("refused"),
        rejected(ClientCertificateProblem::Unusable)
    );

    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let id = setup.add(&terminator).await;
    setup.choose(&id, &leaf).await.expect("usable");
    setup.device.break_with(Fault::NoSigning);
    assert_eq!(
        setup.client.probe_server(id).await.expect_err("refused"),
        rejected(ClientCertificateProblem::Unusable)
    );
}

/// The server was content with the certificate it was shown, which says nothing
/// of the connection after, made with none.
#[tokio::test]
async fn a_certificate_lost_after_an_answer_is_still_named() {
    fn one_answer(presented: bool) -> (&'static str, String, String) {
        let (status, headers, body) = healthy(presented);
        (status, format!("{headers}connection: close\r\n"), body)
    }

    for version in [&TLS12, &TLS13] {
        let setup = Setup::new();
        let terminator = setup.start(&[version], Policy::RequireSilently, one_answer);
        let id = setup.add(&terminator).await;
        let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
        setup.choose(&id, &leaf).await.expect("usable");
        let probe = || setup.client.probe_server(id.clone());
        probe().await.expect("reachable");

        setup.device.remove(ALIAS);
        assert_eq!(
            probe().await,
            Err(rejected(ClientCertificateProblem::Unavailable)),
            "{version:?}"
        );

        setup.device.install(ALIAS, &leaf);
        probe().await.expect("reachable again");
    }
}

/// Found out when it is chosen, and the choice before it stands.
#[tokio::test]
async fn a_certificate_that_cannot_sign_is_never_kept() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let id = setup.add(&terminator).await;
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    setup.choose(&id, &leaf).await.expect("usable");
    setup.device.install("other", &leaf);
    let ed25519 = setup.authority.client(&rcgen::PKCS_ED25519, None);
    setup.device.install("ed25519", &ed25519);
    let refusal = async |alias: &str| {
        setup
            .client
            .set_client_certificate(id.clone(), Some(alias.to_owned()))
            .await
            .expect_err("unusable")
    };

    assert_eq!(
        refusal("removed").await,
        rejected(ClientCertificateProblem::Unavailable)
    );
    assert_eq!(
        refusal("ed25519").await,
        rejected(ClientCertificateProblem::Unusable),
        "a key of a type nothing here signs with"
    );
    for (fault, problem) in [
        (Fault::NoSigning, ClientCertificateProblem::Unusable),
        (Fault::Lies, ClientCertificateProblem::Unusable),
        (Fault::NoKey, ClientCertificateProblem::Unavailable),
    ] {
        setup.device.break_with(fault);
        assert_eq!(refusal("other").await, rejected(problem), "{fault:?}");
    }

    assert_eq!(
        setup.client.client_certificate_alias(id).expect("known"),
        Some(ALIAS.to_owned())
    );
}

/// The choice outlives the process and leaves the session alone; forgetting it
/// does too.
#[tokio::test]
async fn the_choice_survives_a_restart_and_the_session_survives_the_choice() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let id = sign_in_to(&setup.client, &terminator.url(), "cookie").await;
    let signed_in = setup.client.session_state(id.clone()).expect("known");
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    setup.choose(&id, &leaf).await.expect("usable");
    assert_eq!(
        setup.client.session_state(id.clone()).expect("known"),
        signed_in
    );

    let restarted = BeamClient::with_platform_tls(
        Arc::clone(&setup.storage) as Arc<dyn KeyValueStore>,
        Arc::clone(&setup.device) as _,
    );
    restarted.restore().await.expect("restored");
    restarted.probe_server(id.clone()).await.expect("reachable");
    assert_eq!(terminator.arrivals()[0].client, Some(leaf.der.to_vec()));

    restarted
        .set_client_certificate(id.clone(), None)
        .await
        .expect("forgotten");
    assert_eq!(
        restarted.probe_server(id.clone()).await,
        Err(required()),
        "the connections made with it are gone"
    );
    assert_eq!(restarted.client_certificate_alias(id), Ok(None));
}

/// A degraded server is still a server: the person can sign in when its
/// database is back, and is told nothing about certificates meanwhile.
#[tokio::test]
async fn any_answer_of_beams_own_is_reachable() {
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Ignore, |_| {
        (
            "503 Service Unavailable",
            "content-type: application/json\r\n".to_owned(),
            health_body("degraded"),
        )
    });
    let id = setup.add(&terminator).await;
    assert_eq!(setup.client.probe_server(id).await, Ok(()));

    let terminator = setup.start(&[&TLS13], Policy::Ignore, |_| {
        (
            "200 OK",
            "content-type: text/html\r\n".to_owned(),
            "<html>Welcome to the router</html>".to_owned(),
        )
    });
    let id = setup.add(&terminator).await;
    let error = setup.client.probe_server(id).await.expect_err("not Beam");
    assert!(!error.is_retryable(), "{error:?}");
}

/// Connected to and then silent: nothing below the probe gives up on it, and
/// the person is looking at "Connecting" meanwhile.
#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_is_given_up_on() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = silent.local_addr().expect("an address");
    let client = BeamClient::new(Arc::new(InMemoryKeyValueStore::new()));
    let id = client
        .add_server(format!("https://{address}"), None)
        .await
        .expect("adding a server is offline")
        .id;

    let started = tokio::time::Instant::now();
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(60), client.probe_server(id))
        .await
        .expect("given up on within a minute");

    assert!(
        matches!(
            outcome,
            Err(BeamError::Network {
                retryable: true,
                ..
            })
        ),
        "{outcome:?}"
    );
    // Not at once, either: a server waking its disks is slow to answer.
    assert!(started.elapsed() >= std::time::Duration::from_secs(10));
}

/// The certificate is for one host. One that redirects elsewhere does not take
/// it along: the other host is never even dialled.
#[tokio::test]
async fn a_redirect_elsewhere_is_never_offered_the_certificate() {
    static ELSEWHERE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    let setup = Setup::new();
    let elsewhere = setup.start(&[&TLS13], Policy::Ask, healthy);
    ELSEWHERE.set(elsewhere.url()).expect("set once");
    let terminator = setup.start(&[&TLS13], Policy::Require, |_| {
        (
            "302 Found",
            format!("location: {}/v1/health\r\n", ELSEWHERE.wait()),
            String::new(),
        )
    });
    let id = setup.add(&terminator).await;
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);
    setup.choose(&id, &leaf).await.expect("usable");

    setup.client.probe_server(id).await.expect_err("refused");

    assert_eq!(terminator.arrivals().len(), 1);
    assert_eq!(elsewhere.connections(), 0);
}

/// The caller here stands for a phone's main thread, where Android's
/// `KeyChain` throws.
#[test]
fn the_device_is_never_asked_on_the_thread_that_awaits() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime");
    let setup = Setup::new();
    let terminator = setup.start(&[&TLS13], Policy::Require, healthy);
    let leaf = setup.authority.client(&rcgen::PKCS_ECDSA_P256_SHA256, None);

    runtime.block_on(async {
        let id = setup.add(&terminator).await;
        setup.choose(&id, &leaf).await.expect("usable");
        setup.client.probe_server(id).await.expect("reachable");
    });

    let called_on = setup.device.called_on();
    assert!(called_on.len() >= 4, "{called_on:?}");
    assert!(!called_on.contains(&std::thread::current().id()));
}
