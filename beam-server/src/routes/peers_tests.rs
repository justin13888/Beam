//! The peer operations through the served router, called by a Stacks server
//! that is real but for its key being read without HTTP: every signature is
//! made and checked by the protocol's own crate.

use std::sync::Arc;

use async_trait::async_trait;
use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::repositories::LinkNonceRepository;
use beam_domain::repositories::link_nonce::in_memory::InMemoryLinkNonceRepository;
use beam_domain::services::{Clock as _, TestClock};
use chrono::{DateTime, Utc};
use kynos::http::{HeaderMap, StatusCode};
use kynos::test::{TestClient, TestResponse};
use sea_orm::DbErr;
use stacks_link::verify::CLOCK_SKEW_SECS;
use stacks_link::wire::problems;
use stacks_link::{Fingerprint, PeerAddress, PublicKeyDocument, RequestHead, SecretKey};

use super::*;
use crate::models::time::timestamp;
use crate::models::{StacksConnection, StacksServer, StacksServerState};
use crate::routes::rate_limit::PEER_REQUESTS_PER_MINUTE;
use crate::routes::test_support::{
    WithSession, make_app_state, make_app_state_with_clock, outage, served_client, signed_in_client,
};
use crate::services::stacks_link::in_memory::InMemoryStacksKeySource;
use crate::services::stacks_link::{Answer, CheckError, StacksLink, StacksSettings};

const END_LINK: &str = "/v1/peer/links/end";
const KEY: &str = "/v1/peer/key";

/// A Stacks server, and the Beam server it is connected to.
struct Servers {
    beam: Arc<SecretKey>,
    stacks: SecretKey,
    source: Arc<InMemoryStacksKeySource>,
    nonces: Arc<dyn LinkNonceRepository>,
    clock: Arc<TestClock>,
}

impl Servers {
    fn new() -> Self {
        Self::with_nonces(Arc::new(InMemoryLinkNonceRepository::default()))
    }

    fn with_nonces(nonces: Arc<dyn LinkNonceRepository>) -> Self {
        let (beam, _) = SecretKey::generate().unwrap();
        let (stacks, _) = SecretKey::generate().unwrap();
        Self {
            source: Arc::new(InMemoryStacksKeySource::showing(stacks.public_key())),
            beam: Arc::new(beam),
            stacks,
            nonces,
            clock: Arc::new(TestClock::new()),
        }
    }

    /// Beam, just started: it knows what the database remembers, and nothing
    /// else.
    fn start(&self) -> AppState {
        let address = PeerAddress::new("https://stacks.example.com").unwrap();
        let server_address = PeerAddress::new("https://10.0.0.2:3000").unwrap();
        let settings = StacksSettings {
            key: self.beam.clone(),
            address,
            server_address,
            fingerprint: self.stacks.fingerprint(),
        };
        let link = StacksLink::new(
            settings,
            self.source.clone(),
            self.nonces.clone(),
            self.clock.clone(),
        );
        let base = make_app_state_with_clock(|_| {}, self.clock.clone());
        let mut services = base.services.clone();
        services.stacks_link = Some(Arc::new(link));
        AppState::with_clock(
            base.config.clone(),
            services,
            base.probe.clone(),
            self.clock.clone(),
            None,
        )
    }

    /// `body` for `POST /v1/peer/links/end`, signed now by `key` for the
    /// server `receiver` names.
    fn signed(&self, key: &SecretKey, receiver: &Fingerprint, body: &[u8]) -> HeaderMap {
        let head = RequestHead {
            method: &Method::POST,
            uri: &Uri::from_static(END_LINK),
        };
        key.sign_request(head, body, receiver, timestamp(self.clock.now()))
            .unwrap()
    }

    /// `body` signed as the protocol says.
    fn valid(&self, body: &[u8]) -> HeaderMap {
        self.signed(&self.stacks, &self.beam.fingerprint(), body)
    }
}

fn end_link() -> Vec<u8> {
    serde_json::to_vec(&EndLink {
        link: uuid::Uuid::new_v4(),
    })
    .unwrap()
}

async fn send(client: &TestClient<AppState>, headers: &HeaderMap, body: &[u8]) -> TestResponse {
    headers
        .iter()
        .fold(client.post(END_LINK), |request, (name, value)| {
            request.header(name.as_str(), value.to_str().unwrap())
        })
        .body("application/json", body.to_vec())
        .send()
        .await
}

/// The protocol's 401, for `reason`.
#[track_caller]
fn assert_refused(response: &TestResponse, reason: &str) {
    response.assert_problem(
        StatusCode::UNAUTHORIZED,
        &format!("{}{}", problems::BASE, problems::SIGNATURE_REFUSED),
    );
    assert_eq!(response.header("www-authenticate"), Some("Signature"));
    let problem: serde_json::Value = response.json();
    let detail = problem["detail"].as_str().unwrap();
    assert!(detail.contains(reason), "{detail}");
}

fn status(state: &AppState) -> StacksServer {
    StacksServer::from(state.services.stacks_link.as_deref().unwrap())
}

#[tokio::test]
async fn the_connected_stacks_server_is_accepted() {
    let servers = Servers::new();
    let state = servers.start();
    let client = served_client(state.clone());
    let body = end_link();
    send(&client, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Its key is not fetched again for the next one, and a request counts as
    // contact.
    servers.clock.advance(std::time::Duration::from_secs(3600));
    send(&client, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(servers.source.asked(), 1);
    assert_eq!(
        status(&state).last_contact_at,
        Some(timestamp(servers.clock.now()))
    );
}

/// Each request below is good but for one thing.
#[tokio::test]
async fn a_request_that_is_not_the_stacks_servers_is_refused_and_says_why() {
    let servers = Servers::new();
    let (stranger, _) = SecretKey::generate().unwrap();
    let client = served_client(servers.start());
    let body = end_link();
    let beam = servers.beam.fingerprint();

    let unknown = servers.signed(&stranger, &beam, &body);
    assert_refused(&send(&client, &unknown, &body).await, "not configured");
    let elsewhere = servers.signed(&servers.stacks, &stranger.fingerprint(), &body);
    assert_refused(&send(&client, &elsewhere, &body).await, "another server");
    assert_eq!(servers.source.asked(), 0, "nobody else makes Beam call");

    let other_body = send(&client, &servers.valid(&body), &end_link()).await;
    assert_refused(&other_body, "digest");
    assert_refused(&client.post(END_LINK).send().await, "missing");

    let old = servers.valid(&body);
    servers.clock.advance(std::time::Duration::from_secs(3600));
    assert_refused(&send(&client, &old, &body).await, "expired");
}

/// The server at the address has another key than the one the administrator
/// was given, and a request claims to be from the right one.
#[tokio::test]
async fn a_server_with_another_key_is_never_trusted() {
    let servers = Servers::new();
    let (impostor, _) = SecretKey::generate().unwrap();
    servers.source.answer(Answer {
        date: None,
        key: Ok(impostor.public_key().document()),
    });
    let state = servers.start();
    let client = served_client(state.clone());
    let body = end_link();

    let headers = servers.valid(&body);
    for _ in 0..3 {
        let response = send(&client, &headers, &body).await;
        response.assert_status(StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.header("retry-after").is_some());
    }
    assert_eq!(servers.source.asked(), 1, "asked once within the cooldown");
    let found = status(&state);
    assert_eq!(found.state, StacksServerState::Unreachable);
    let reason = found.last_failure.unwrap().reason;
    assert!(
        reason.contains(&impostor.fingerprint().to_string()),
        "{reason}"
    );

    let forged = servers.signed(&impostor, &servers.beam.fingerprint(), &body);
    assert_refused(&send(&client, &forged, &body).await, "not configured");

    // The right server is back, and the same request is now accepted.
    servers.source.answer(Answer {
        date: None,
        key: Ok(servers.stacks.public_key().document()),
    });
    servers.clock.advance(CHECK_COOLDOWN);
    send(&client, &headers, &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_request_is_not_replayed_even_across_a_restart() {
    let servers = Servers::new();
    let body = end_link();
    let headers = servers.valid(&body);
    let before = served_client(servers.start());
    send(&before, &headers, &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_refused(&send(&before, &headers, &body).await, "already received");

    let after = served_client(servers.start());
    assert_refused(&send(&after, &headers, &body).await, "already received");
    send(&after, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_session_is_no_signature_and_a_signature_is_no_session() {
    let servers = Servers::new();
    let client = signed_in_client(servers.start()).await;
    let body = end_link();
    client
        .get("/v1/sessions")
        .send()
        .await
        .assert_status(StatusCode::OK);
    assert_refused(
        &send(&client, &HeaderMap::new(), &body).await,
        "header is missing",
    );

    let client = served_client(servers.start());
    let head = RequestHead {
        method: &Method::GET,
        uri: &Uri::from_static("/v1/sessions"),
    };
    let headers = servers
        .stacks
        .sign_request(
            head,
            b"",
            &servers.beam.fingerprint(),
            timestamp(servers.clock.now()),
        )
        .unwrap();
    headers
        .iter()
        .fold(client.get("/v1/sessions"), |request, (name, value)| {
            request.header(name.as_str(), value.to_str().unwrap())
        })
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[derive(Debug)]
struct NoNonces;

#[async_trait]
impl LinkNonceRepository for NoNonces {
    async fn spend(&self, _: &str, _: &str, _: DateTime<Utc>) -> Result<bool, DbErr> {
        Err(outage())
    }
    async fn forget_expired(&self, _: DateTime<Utc>) -> Result<u64, DbErr> {
        Err(outage())
    }
}

/// The request may be good, so Stacks is told to send it again rather than
/// that it was refused.
#[tokio::test]
async fn a_nonce_that_cannot_be_recorded_is_a_503() {
    let servers = Servers::with_nonces(Arc::new(NoNonces));
    let client = served_client(servers.start());
    let body = end_link();
    let response = send(&client, &servers.valid(&body), &body).await;
    response.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.header("retry-after").is_some());
}

/// A body of any size can be signed, so the limit holds for the Stacks server
/// too, whether or not it says how long its body is.
#[tokio::test]
async fn a_body_over_the_limit_is_refused() {
    let servers = Servers::new();
    let client = served_client(servers.start());
    let mut body = end_link();
    body.resize(usize::try_from(MAX_BODY).unwrap(), b' ');
    send(&client, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    body.push(b' ');
    send(&client, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_signed_body_that_is_not_the_operations_is_a_client_error() {
    let servers = Servers::new();
    let client = served_client(servers.start());
    let response = send(&client, &servers.valid(b"{}"), b"{}").await;
    assert!(
        response.status().is_client_error() && response.status() != StatusCode::UNAUTHORIZED,
        "{}",
        response.status()
    );
}

/// Refused requests spend it, and the key and the sign-in have budgets of
/// their own.
#[tokio::test]
async fn the_signed_operations_have_a_budget_of_their_own() {
    let servers = Servers::new();
    let client = served_client(servers.start()).with_peer("198.51.100.9:4000".parse().unwrap());
    for _ in 0..PEER_REQUESTS_PER_MINUTE {
        client
            .post(END_LINK)
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
    client
        .post(END_LINK)
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    client.get(KEY).send().await.assert_status(StatusCode::OK);
    assert_ne!(
        client.get("/v1/auth/login").send().await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn anybody_reads_the_public_key_and_it_has_the_servers_fingerprint() {
    let servers = Servers::new();
    let client = served_client(servers.start());
    let document: PublicKeyDocument = client.get(KEY).send().await.json();
    assert!(document.accept(&servers.beam.fingerprint()).is_ok());
}

#[tokio::test]
async fn without_a_stacks_server_there_is_no_key_and_nobody_is_trusted() {
    let servers = Servers::new();
    let client = served_client(make_app_state());
    client.get(KEY).send().await.assert_problem(
        StatusCode::NOT_FOUND,
        &format!("{ERROR_BASE}link-not-configured"),
    );
    let body = end_link();
    assert_refused(
        &send(&client, &servers.valid(&body), &body).await,
        NOT_CONNECTED,
    );
}

/// The client of an administrator of `state`.
async fn administrator(state: AppState) -> TestClient<AppState> {
    let services = &state.services;
    let user = services
        .user_repo
        .create(CreateUser {
            oidc_issuer: "https://idp.test".to_owned(),
            oidc_subject: "admin".to_owned(),
            email: None,
            display_name: "Admin".to_owned(),
            avatar_url: None,
            is_admin: true,
        })
        .await
        .unwrap();
    let session = SessionData {
        user_id: user.id.to_string(),
        ..SessionData::default()
    };
    let token = services
        .session_store
        .create(&session, 86_400, 86_400)
        .await
        .unwrap();
    served_client(state).with_session(&token)
}

async fn shown(client: &TestClient<AppState>) -> StacksConnection {
    client.get("/v1/admin/stacks").send().await.json()
}

#[tokio::test]
async fn an_administrator_sees_the_connection_and_why_it_last_failed() {
    let servers = Servers::new();
    let client = administrator(servers.start()).await;
    let before = shown(&client).await.server.unwrap();
    assert_eq!(
        before,
        StacksServer {
            own_fingerprint: servers.beam.fingerprint().to_string(),
            fingerprint: servers.stacks.fingerprint().to_string(),
            url: "https://stacks.example.com".to_owned(),
            server_url: "https://10.0.0.2:3000".to_owned(),
            state: StacksServerState::Unchecked,
            checked_at: None,
            last_contact_at: None,
            clock_difference_secs: None,
            clock_tolerance_secs: CLOCK_SKEW_SECS,
            last_failure: None,
        }
    );

    servers.source.answer(Answer {
        date: Some(servers.clock.now() - chrono::Duration::seconds(90)),
        key: Err(CheckError::NotAKey),
    });
    let body = end_link();
    send(&client, &servers.valid(&body), &body)
        .await
        .assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let after = shown(&client).await.server.unwrap();
    let now = timestamp(servers.clock.now());
    assert_eq!(after.state, StacksServerState::Unreachable);
    assert_eq!(after.checked_at, Some(now));
    assert_eq!(after.clock_difference_secs, Some(-90));
    let failure = after.last_failure.unwrap();
    assert_eq!(failure.failed_at, now);
    assert!(
        failure.reason.contains("is not a link key"),
        "{}",
        failure.reason
    );
}

#[tokio::test]
async fn an_administrator_is_told_when_no_server_is_connected() {
    let client = administrator(make_app_state()).await;
    assert_eq!(shown(&client).await, StacksConnection { server: None });
}
