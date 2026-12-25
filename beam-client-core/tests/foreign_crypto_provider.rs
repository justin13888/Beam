//! What the core offers when another crate installed the process-wide rustls
//! provider first.
//!
//! A test binary of its own, holding one test: the provider is installed once
//! per process, and every other test of this crate installs the crate's own.

use beam_client_core::TrustDecision;
use beam_client_core::client_auth::ClientAuth;
use beam_client_core::tls::client_config;
use rustls::NamedGroup;
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::ServerName;
use rustls::server::Acceptor;
use std::sync::Arc;

#[test]
fn the_hybrid_is_offered_whatever_provider_the_process_has() {
    CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519],
        ..aws_lc_rs::default_provider()
    }
    .install_default()
    .expect("nothing installed a provider before this test");

    let config = client_config(
        Arc::new(TrustDecision::new(Vec::new())),
        None,
        ClientAuth::new(None, None, Vec::new()),
    )
    .expect("config");

    // Read from the first message of a handshake, which is what a server sees.
    let name = ServerName::try_from("beam.local").expect("name");
    let mut client = rustls::ClientConnection::new(Arc::new(config), name).expect("client");
    let mut hello = Vec::new();
    client.write_tls(&mut hello).expect("hello");
    let mut acceptor = Acceptor::default();
    acceptor.read_tls(&mut hello.as_slice()).expect("read");
    let accepted = acceptor
        .accept()
        .expect("a valid hello")
        .expect("a whole hello");
    let offered = accepted
        .client_hello()
        .named_groups()
        .expect("the hello names its groups")
        .to_vec();

    assert_eq!(offered.first(), Some(&NamedGroup::X25519MLKEM768));
    assert!(offered.contains(&NamedGroup::X25519));
}
