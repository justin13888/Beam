//! A TLS terminator on loopback, as an operator puts one in front of Beam,
//! and a device's certificate store, both over certificates made for the test.
//!
//! Real sockets rather than two halves passing bytes in memory: what a
//! refused client certificate looks like depends on what the HTTP client makes
//! of a connection closed under it, and that is the subject.

use crate::ports::platform_tls::{ClientIdentity, ClientKeyScheme, PlatformTls, PlatformTlsError};
use crate::tls::crypto_provider;
use rcgen::{CertificateParams, DnType, Issuer, KeyPair, SignatureAlgorithm};
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::{CryptoProvider, SupportedKxGroup};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::WebPkiClientVerifier;
use rustls::{HandshakeKind, NamedGroup, ProtocolVersion, RootCertStore, SupportedProtocolVersion};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

/// An authority made for one test, and what it signs.
pub(super) struct Authority {
    issuer: Issuer<'static, KeyPair>,
    der: CertificateDer<'static>,
}

/// A certificate and its key.
#[derive(Clone)]
pub(super) struct Leaf {
    pub(super) der: CertificateDer<'static>,
    key: Vec<u8>,
}

impl Leaf {
    fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
    }
}

impl Authority {
    pub(super) fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::new()).expect("params");
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.distinguished_name.push(DnType::CommonName, name);
        let key = KeyPair::generate().expect("a key");
        let certificate = params.self_signed(&key).expect("self-signed");
        Self {
            der: certificate.der().clone(),
            issuer: Issuer::new(params, key),
        }
    }

    /// A certificate for `name`, a host or an address.
    pub(super) fn server(&self, name: &str) -> Leaf {
        self.sign(
            CertificateParams::new(vec![name.to_owned()]).expect("params"),
            &rcgen::PKCS_ECDSA_P256_SHA256,
        )
    }

    /// A certificate that says who a device is, valid until `not_after`.
    pub(super) fn client(
        &self,
        algorithm: &'static SignatureAlgorithm,
        not_after: Option<(i32, u8, u8)>,
    ) -> Leaf {
        let mut params = CertificateParams::new(Vec::new()).expect("params");
        params
            .distinguished_name
            .push(DnType::CommonName, "Ada's phone");
        if let Some((year, month, day)) = not_after {
            params.not_after = rcgen::date_time_ymd(year, month, day);
        }
        self.sign(params, algorithm)
    }

    fn sign(&self, params: CertificateParams, algorithm: &'static SignatureAlgorithm) -> Leaf {
        let key = KeyPair::generate_for(algorithm).expect("a key");
        let certificate = params.signed_by(&key, &self.issuer).expect("signed");
        Leaf {
            der: certificate.der().clone(),
            key: key.serialize_der(),
        }
    }

    fn roots(&self) -> Arc<RootCertStore> {
        let mut roots = RootCertStore::empty();
        roots.add(self.der.clone()).expect("a root");
        Arc::new(roots)
    }
}

/// How the terminator treats a client certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Policy {
    /// It asks for none.
    Ignore,
    /// It refuses a connection without a good one, and says so in an alert.
    Require,
    /// As [`Self::Require`], closing the connection without a word, and
    /// resuming no session.
    RequireSilently,
    /// It finishes every handshake and leaves the rest to its answer, as
    /// nginx does.
    Ask,
}

/// One request that got through to the terminator.
#[derive(Debug, Clone)]
pub(super) struct Arrival {
    pub(super) version: ProtocolVersion,
    pub(super) group: NamedGroup,
    pub(super) handshake: HandshakeKind,
    pub(super) client: Option<Vec<u8>>,
}

/// The status line, headers and body of an answer, given whether the client
/// presented a certificate.
pub(super) type Answer = fn(presented: bool) -> (&'static str, String, String);

pub(super) struct Terminator {
    address: SocketAddr,
    connections: Arc<Mutex<usize>>,
    arrivals: Arc<Mutex<Vec<Arrival>>>,
    stopped: Arc<AtomicBool>,
}

impl Terminator {
    pub(super) fn start(
        server: &Leaf,
        clients: &Authority,
        versions: &[&'static SupportedProtocolVersion],
        policy: Policy,
        answer: Answer,
    ) -> Self {
        let groups = crypto_provider().kx_groups;
        Self::start_exchanging(groups, server, clients, versions, policy, answer)
    }

    /// As [`Self::start`], accepting only `groups` for the key exchange.
    pub(super) fn start_exchanging(
        groups: Vec<&'static dyn SupportedKxGroup>,
        server: &Leaf,
        clients: &Authority,
        versions: &[&'static SupportedProtocolVersion],
        policy: Policy,
        answer: Answer,
    ) -> Self {
        let provider = Arc::new(CryptoProvider {
            kx_groups: groups,
            ..crypto_provider()
        });
        let builder = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(versions)
            .expect("versions");
        let verifier = WebPkiClientVerifier::builder_with_provider(clients.roots(), provider);
        let builder = match policy {
            Policy::Ignore => builder.with_no_client_auth(),
            Policy::Require | Policy::RequireSilently => {
                builder.with_client_cert_verifier(verifier.build().expect("a verifier"))
            }
            Policy::Ask => builder.with_client_cert_verifier(Arc::new(AnyClient)),
        };
        let mut config = builder
            .with_single_cert(vec![server.der.clone()], server.private_key())
            .expect("a server config");
        if policy == Policy::RequireSilently {
            // Every connection is asked afresh, as by a terminator that was
            // restarted: a resumed session asks for no certificate.
            config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        }
        let config = Arc::new(config);

        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        let connections = Arc::new(Mutex::new(0));
        let arrivals = Arc::new(Mutex::new(Vec::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        std::thread::spawn({
            let (connections, arrivals) = (Arc::clone(&connections), Arc::clone(&arrivals));
            let stopped = Arc::clone(&stopped);
            move || {
                for stream in listener.incoming().map_while(Result::ok) {
                    if stopped.load(Ordering::SeqCst) {
                        return;
                    }
                    *connections.lock().expect("connections") += 1;
                    let (config, arrivals) = (Arc::clone(&config), Arc::clone(&arrivals));
                    std::thread::spawn(move || {
                        serve(stream, config, policy, answer, &arrivals);
                    });
                }
            }
        });
        Self {
            address,
            connections,
            arrivals,
            stopped,
        }
    }

    /// Its address, by IP: no name, so no SNI goes out.
    pub(super) fn url(&self) -> String {
        format!("https://{}", self.address)
    }

    pub(super) fn connections(&self) -> usize {
        *self.connections.lock().expect("connections")
    }

    pub(super) fn arrivals(&self) -> Vec<Arrival> {
        self.arrivals.lock().expect("arrivals").clone()
    }
}

impl Drop for Terminator {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        // Wakes the accept loop so that it sees the flag.
        let _ = TcpStream::connect(self.address);
    }
}

/// One connection: a handshake, then an answer to every request on it.
fn serve(
    mut stream: TcpStream,
    config: Arc<rustls::ServerConfig>,
    policy: Policy,
    answer: Answer,
    arrivals: &Mutex<Vec<Arrival>>,
) {
    let mut tls = rustls::ServerConnection::new(config).expect("a connection");
    let mut request = Vec::new();
    loop {
        // Read by hand rather than through `complete_io`, which sends the
        // alert a silent refusal is about not sending.
        while tls.wants_write() {
            if tls.write_tls(&mut stream).is_err() {
                return;
            }
        }
        match tls.read_tls(&mut stream) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if tls.process_new_packets().is_err() {
            if policy != Policy::RequireSilently {
                while tls.wants_write() && tls.write_tls(&mut stream).is_ok() {}
                // Drained, or closing over unread bytes would reset the
                // connection and could take the alert with it.
                let _ = stream.shutdown(Shutdown::Write);
                let _ = stream.read_to_end(&mut Vec::new());
            }
            return;
        }
        let mut plain = [0; 4096];
        while let Ok(read @ 1..) = tls.reader().read(&mut plain) {
            request.extend_from_slice(&plain[..read]);
        }
        if !request.ends_with(b"\r\n\r\n") {
            continue;
        }
        request.clear();
        let client = tls
            .peer_certificates()
            .and_then(<[_]>::first)
            .map(|leaf| leaf.to_vec());
        let (status, headers, body) = answer(client.is_some());
        arrivals.lock().expect("arrivals").push(Arrival {
            version: tls.protocol_version().expect("negotiated"),
            group: tls
                .negotiated_key_exchange_group()
                .expect("negotiated")
                .name(),
            handshake: tls.handshake_kind().expect("negotiated"),
            client,
        });
        write!(
            tls.writer(),
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\n{headers}\r\n{body}",
            body.len()
        )
        .expect("buffered");
    }
}

/// Asks for a client certificate and takes whatever comes, or nothing.
#[derive(Debug)]
struct AnyClient;

impl rustls::server::danger::ClientCertVerifier for AnyClient {
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
        Ok(rustls::server::danger::ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let provider = crypto_provider();
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let provider = crypto_provider();
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// How a keystore misbehaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    /// It signs PKCS#1 with an RSA key and refuses PSS.
    NoPss,
    /// It returns bytes that are no signature.
    Lies,
    /// It will not sign at all.
    NoSigning,
    /// It has the certificate and no longer its key.
    NoKey,
}

/// A device: the authorities it trusts, and its client certificates.
#[mutants::skip]
#[derive(Default)]
pub(super) struct Device {
    anchors: Mutex<Option<Arc<RootCertStore>>>,
    identities: Mutex<HashMap<String, Leaf>>,
    fault: Mutex<Option<Fault>>,
    /// The threads it was called on.
    called_on: Mutex<Vec<ThreadId>>,
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Device")
    }
}

#[mutants::skip]
impl Device {
    pub(super) fn trusting(authority: &Authority) -> Arc<Self> {
        let device = Self::default();
        *device.anchors.lock().expect("anchors") = Some(authority.roots());
        Arc::new(device)
    }

    pub(super) fn install(&self, alias: &str, leaf: &Leaf) {
        self.identities
            .lock()
            .expect("identities")
            .insert(alias.to_owned(), leaf.clone());
    }

    pub(super) fn remove(&self, alias: &str) {
        self.identities.lock().expect("identities").remove(alias);
    }

    pub(super) fn break_with(&self, fault: Fault) {
        *self.fault.lock().expect("fault") = Some(fault);
    }

    pub(super) fn called_on(&self) -> Vec<ThreadId> {
        self.called_on.lock().expect("threads").clone()
    }

    fn called(&self) {
        self.called_on
            .lock()
            .expect("threads")
            .push(std::thread::current().id());
    }

    fn leaf(&self, alias: &str) -> Result<Leaf, PlatformTlsError> {
        let identities = self.identities.lock().expect("identities");
        identities
            .get(alias)
            .cloned()
            .ok_or_else(|| PlatformTlsError::IdentityUnavailable {
                detail: "removed".to_owned(),
            })
    }
}

#[mutants::skip]
impl PlatformTls for Device {
    /// The chain alone, as Android's answer is: the name is swapped for one
    /// the certificate has, so nothing here can catch a wrong host.
    fn verify_server(&self, chain: Vec<Vec<u8>>, _host: String) -> Result<(), PlatformTlsError> {
        self.called();
        let untrusted = |detail: String| PlatformTlsError::Untrusted { detail };
        let Some(roots) = self.anchors.lock().expect("anchors").clone() else {
            return Err(untrusted("no authorities installed".to_owned()));
        };
        let leaf = CertificateDer::from(chain[0].clone());
        let own_name = own_name(&leaf);
        rustls::client::WebPkiServerVerifier::builder_with_provider(
            roots,
            Arc::new(crypto_provider()),
        )
        .build()
        .expect("a verifier")
        .verify_server_cert(&leaf, &[], &own_name, &[], UnixTime::now())
        .map(|_| ())
        .map_err(|error| untrusted(error.to_string()))
    }

    fn identity(&self, alias: String) -> Result<ClientIdentity, PlatformTlsError> {
        self.called();
        let leaf = self.leaf(&alias)?;
        let schemes = match signing_key(&leaf).algorithm() {
            rustls::SignatureAlgorithm::RSA => vec![
                ClientKeyScheme::RsaPssSha256,
                ClientKeyScheme::RsaPssSha384,
                ClientKeyScheme::RsaPssSha512,
                ClientKeyScheme::RsaPkcs1Sha256,
                ClientKeyScheme::RsaPkcs1Sha384,
                ClientKeyScheme::RsaPkcs1Sha512,
            ],
            // A type with no scheme of its own, as P-521 is on a phone.
            rustls::SignatureAlgorithm::ED25519 => Vec::new(),
            _ if signs(&leaf, ClientKeyScheme::EcdsaP256Sha256) => {
                vec![ClientKeyScheme::EcdsaP256Sha256]
            }
            _ => vec![ClientKeyScheme::EcdsaP384Sha384],
        };
        Ok(ClientIdentity {
            chain: vec![leaf.der.to_vec()],
            schemes,
        })
    }

    fn sign(
        &self,
        alias: String,
        scheme: ClientKeyScheme,
        message: Vec<u8>,
    ) -> Result<Vec<u8>, PlatformTlsError> {
        self.called();
        let leaf = self.leaf(&alias)?;
        let fault = *self.fault.lock().expect("fault");
        let is_pss = matches!(
            scheme,
            ClientKeyScheme::RsaPssSha256
                | ClientKeyScheme::RsaPssSha384
                | ClientKeyScheme::RsaPssSha512
        );
        match fault {
            Some(Fault::Lies) => return Ok(vec![0; 64]),
            Some(Fault::NoKey) => {
                return Err(PlatformTlsError::IdentityUnavailable {
                    detail: "no key".to_owned(),
                });
            }
            Some(Fault::NoPss) if !is_pss => {}
            None => {}
            Some(Fault::NoPss | Fault::NoSigning) => {
                return Err(PlatformTlsError::SigningFailed {
                    detail: "unsupported padding".to_owned(),
                });
            }
        }
        let signer = signing_key(&leaf)
            .choose_scheme(&[scheme.tls()])
            .expect("the key makes this signature");
        Ok(signer.sign(&message).expect("signed"))
    }
}

fn signing_key(leaf: &Leaf) -> Arc<dyn rustls::sign::SigningKey> {
    rustls::crypto::aws_lc_rs::sign::any_supported_type(&leaf.private_key()).expect("a key")
}

fn signs(leaf: &Leaf, scheme: ClientKeyScheme) -> bool {
    signing_key(leaf).choose_scheme(&[scheme.tls()]).is_some()
}

/// The name a test certificate was issued for.
fn own_name(leaf: &CertificateDer<'_>) -> ServerName<'static> {
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf).expect("a certificate");
    let names = parsed
        .subject_alternative_name()
        .expect("readable")
        .expect("present");
    match &names.value.general_names[0] {
        x509_parser::extensions::GeneralName::DNSName(name) => {
            ServerName::try_from((*name).to_owned()).expect("a name")
        }
        x509_parser::extensions::GeneralName::IPAddress(bytes) => {
            let octets: [u8; 4] = (*bytes).try_into().expect("an IPv4 address");
            ServerName::from(std::net::IpAddr::from(octets))
        }
        other => panic!("unexpected name {other:?}"),
    }
}
