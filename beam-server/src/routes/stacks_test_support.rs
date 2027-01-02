//! A Stacks server and the Beam server it is connected to, for the route tests
//! of either direction. Stacks' requests are real: signed and checked by the
//! protocol's own crate. What Beam asks of Stacks is answered by in-memory
//! doubles.

use std::sync::Arc;

use beam_auth::utils::models::{CreateUser, User};
use beam_auth::utils::session_store::SessionData;
use beam_domain::repositories::LinkNonceRepository;
use beam_domain::repositories::link_nonce::in_memory::InMemoryLinkNonceRepository;
use beam_domain::repositories::stacks_link::in_memory::InMemoryStacksLinkRepository;
use beam_domain::services::{Clock as _, TestClock};
use kynos::http::{HeaderMap, Method, Uri};
use kynos::test::{TestClient, TestResponse};
use stacks_link::{Fingerprint, PeerAddress, RequestHead, SecretKey};

use super::test_support::{WithSession, make_app_state_with_clock, served_client};
use crate::models::time::timestamp;
use crate::services::stacks_link::in_memory::{InMemoryStacksKeySource, InMemoryStacksPeer};
use crate::services::stacks_link::{StacksDependencies, StacksLink, StacksSettings};
use crate::state::AppState;

/// See the module documentation.
pub(crate) struct Servers {
    pub(crate) beam: Arc<SecretKey>,
    pub(crate) stacks: SecretKey,
    pub(crate) source: Arc<InMemoryStacksKeySource>,
    pub(crate) peer: Arc<InMemoryStacksPeer>,
    pub(crate) nonces: Arc<dyn LinkNonceRepository>,
    pub(crate) links: Arc<InMemoryStacksLinkRepository>,
    pub(crate) clock: Arc<TestClock>,
}

impl Servers {
    pub(crate) fn new() -> Self {
        Self::with_nonces(Arc::new(InMemoryLinkNonceRepository::default()))
    }

    pub(crate) fn with_nonces(nonces: Arc<dyn LinkNonceRepository>) -> Self {
        let (beam, _) = SecretKey::generate().unwrap();
        let (stacks, _) = SecretKey::generate().unwrap();
        Self {
            source: Arc::new(InMemoryStacksKeySource::showing(stacks.public_key())),
            peer: Arc::default(),
            beam: Arc::new(beam),
            stacks,
            nonces,
            links: Arc::default(),
            clock: Arc::new(TestClock::new()),
        }
    }

    /// Beam, just started: it knows what the database remembers of Stacks, and
    /// nothing else.
    pub(crate) fn start(&self) -> AppState {
        let address = PeerAddress::new("https://stacks.example.com").unwrap();
        let server_address = PeerAddress::new("https://10.0.0.2:3000").unwrap();
        let settings = StacksSettings {
            key: self.beam.clone(),
            address,
            server_address,
            fingerprint: self.stacks.fingerprint(),
        };
        let base = make_app_state_with_clock(|_| {}, self.clock.clone());
        let mut services = base.services.clone();
        let dependencies = StacksDependencies {
            source: self.source.clone(),
            peer: self.peer.clone(),
            nonces: self.nonces.clone(),
            links: self.links.clone(),
            users: services.user_repo.clone(),
            clock: self.clock.clone(),
        };
        services.stacks_link = Some(Arc::new(StacksLink::new(settings, dependencies)));
        AppState::with_clock(
            base.config.clone(),
            services,
            base.probe.clone(),
            self.clock.clone(),
            None,
        )
    }

    /// The signature headers of `body` for `POST path`, signed now by `key`
    /// for the server `receiver` names.
    pub(crate) fn sign(
        &self,
        key: &SecretKey,
        receiver: &Fingerprint,
        path: &str,
        body: &[u8],
    ) -> HeaderMap {
        let head = RequestHead {
            method: &Method::POST,
            uri: &path.parse::<Uri>().unwrap(),
        };
        key.sign_request(head, body, receiver, timestamp(self.clock.now()))
            .unwrap()
    }

    /// What Beam answers Stacks' call of `POST path` with `body`.
    pub(crate) async fn call(
        &self,
        beam: &TestClient<AppState>,
        path: &str,
        body: &impl serde::Serialize,
    ) -> TestResponse {
        let body = serde_json::to_vec(body).unwrap();
        let headers = self.sign(&self.stacks, &self.beam.fingerprint(), path, &body);
        send(beam, path, &headers, &body).await
    }
}

pub(crate) async fn send(
    client: &TestClient<AppState>,
    path: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> TestResponse {
    headers
        .iter()
        .fold(client.post(path), |request, (name, value)| {
            request.header(name.as_str(), value.to_str().unwrap())
        })
        .body("application/json", body.to_vec())
        .send()
        .await
}

/// A new account on `state`.
pub(crate) async fn account(state: &AppState, name: &str, is_admin: bool) -> User {
    state
        .services
        .user_repo
        .create(CreateUser {
            oidc_issuer: "https://idp.test".to_owned(),
            oidc_subject: name.to_owned(),
            email: None,
            display_name: name.to_owned(),
            avatar_url: None,
            is_admin,
        })
        .await
        .unwrap()
}

/// A browser `user` just signed in to.
pub(crate) async fn browser(state: &AppState, user: &User) -> TestClient<AppState> {
    let session = SessionData {
        user_id: user.id.to_string(),
        ..SessionData::default()
    };
    let token = state
        .services
        .session_store
        .create(&session, 86_400, 86_400)
        .await
        .unwrap();
    served_client(state.clone()).with_session(&token)
}
