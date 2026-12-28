//! `POST /v1/auth/backchannel-logout` through the served router. What makes a
//! token good is `beam_auth::utils::oidc::logout`'s to test, with real
//! signatures; these are what the endpoint does and says with one.

use std::sync::Arc;

use beam_auth::utils::models::CreateUser;
use beam_auth::utils::oidc::{FakeOidcClient, LogoutClaims, provider_session};
use beam_auth::utils::session_store::in_memory::{
    FailingSessionStore, InMemorySessionStore, SessionStoreOperation,
};
use beam_auth::utils::session_store::{SessionData, SessionStore};
use beam_domain::services::{Clock as _, RealClock, TestClock};
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};

use crate::routes::rate_limit::BACKCHANNEL_LOGOUTS_PER_MINUTE;
use crate::routes::test_support::{WithSession, served_client, state_with};
use crate::state::AppState;

const PATH: &str = "/v1/auth/backchannel-logout";
const ISSUER: &str = "https://idp.example";
const TOKEN: &str = "a-good-logout-token";

/// Claims ending the provider session `sid`, whoever it belongs to.
fn ends(sid: &str) -> LogoutClaims {
    LogoutClaims {
        issuer: ISSUER.to_owned(),
        subject: None,
        session: Some(sid.to_owned()),
        token_id: "jti-1".to_owned(),
        expires_at: RealClock.now() + chrono::Duration::minutes(2),
    }
}

fn state(claims: LogoutClaims, sessions: Arc<dyn SessionStore>) -> AppState {
    state_with(|services| {
        services.oidc_client = Arc::new(FakeOidcClient::default().with_logout_token(TOKEN, claims));
        services.session_store = sessions;
    })
}

/// Signs `subject` in from the provider session `sid`: the cookie's value.
async fn sign_in(state: &AppState, subject: &str, sid: &str) -> String {
    let services = &state.services;
    let user = match services
        .user_repo
        .find_by_oidc_identity(ISSUER, subject)
        .await
        .unwrap()
    {
        Some(user) => user,
        None => services
            .user_repo
            .create(CreateUser {
                oidc_issuer: ISSUER.to_owned(),
                oidc_subject: subject.to_owned(),
                email: None,
                display_name: subject.to_owned(),
                avatar_url: None,
                is_admin: false,
            })
            .await
            .unwrap(),
    };
    let session = SessionData {
        user_id: user.id.to_string(),
        provider_session: Some(provider_session(ISSUER, sid)),
        ..SessionData::default()
    };
    services
        .session_store
        .create(&session, 3600, 3600)
        .await
        .unwrap()
}

async fn post(client: &TestClient<AppState>, token: &str) -> TestResponse {
    client
        .post(PATH)
        .form(&[("logout_token", token)])
        .send()
        .await
}

async fn is_signed_in(state: &AppState, token: &str) -> bool {
    let session = state.services.session_store.get(token).await.unwrap();
    session.is_some()
}

/// The issue's own case: the provider ends a session, and Beam's sessions that
/// came from it end with it. The same person's session from another sign-in at
/// the provider goes on, and so does everybody else's.
#[tokio::test]
async fn a_logout_token_ends_the_sessions_of_that_provider_session_only() {
    let state = state(ends("sid-1"), Arc::new(InMemorySessionStore::default()));
    let ended = sign_in(&state, "one", "sid-1").await;
    let same_person = sign_in(&state, "one", "sid-2").await;
    let other_person = sign_in(&state, "two", "sid-3").await;
    let client = served_client(state.clone());

    let response = post(&client, TOKEN).await;

    response.assert_status(StatusCode::NO_CONTENT);
    response.assert_header("cache-control", "no-store");
    assert!(!is_signed_in(&state, &ended).await);
    assert!(is_signed_in(&state, &same_person).await);
    assert!(is_signed_in(&state, &other_person).await);
    client
        .with_session(&ended)
        .get("/v1/sessions")
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// A token that matched nobody is answered as one that did: anything else says
/// who has an account.
#[tokio::test]
async fn the_answer_does_not_say_whether_anybody_was_signed_in() {
    let unknown_person = LogoutClaims {
        subject: Some("nobody-here".to_owned()),
        ..ends("sid-1")
    };
    let mut answers = Vec::new();
    for claims in [ends("sid-1"), ends("sid-unknown"), unknown_person] {
        let state = state(claims, Arc::new(InMemorySessionStore::default()));
        sign_in(&state, "one", "sid-1").await;
        let response = post(&served_client(state), TOKEN).await;
        let mut headers: Vec<_> = response
            .header_map()
            .iter()
            .filter(|(name, _)| !name.as_str().contains("request-id"))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        headers.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
        answers.push((response.status(), headers, response.bytes().clone()));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0], answers[2]);
}

/// A bad token and a replayed one are the same 400, and end nothing.
#[tokio::test]
async fn a_refused_or_replayed_token_ends_nothing() {
    let state = state(ends("sid-1"), Arc::new(InMemorySessionStore::default()));
    let session = sign_in(&state, "one", "sid-1").await;
    let client = served_client(state.clone());
    const REFUSED: &str = "https://beam.justinchung.net/reference/errors/#logout-token-refused";

    let forged = post(&client, "somebody-elses-token").await;
    forged.assert_problem(StatusCode::BAD_REQUEST, REFUSED);
    assert!(is_signed_in(&state, &session).await);

    post(&client, TOKEN)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let again = sign_in(&state, "one", "sid-1").await;
    let replayed = post(&client, TOKEN).await;
    replayed.assert_problem(StatusCode::BAD_REQUEST, REFUSED);
    assert_eq!(forged.text(), replayed.text(), "which it was is not said");
    assert!(is_signed_in(&state, &again).await);
}

/// A store that fails is a 500, never the 204 that would tell the provider the
/// session ended.
#[tokio::test]
async fn a_store_that_fails_is_a_500() {
    let sessions = FailingSessionStore::new(
        InMemorySessionStore::default(),
        SessionStoreOperation::DeleteByProviderSession,
    );
    let state = state(ends("sid-1"), Arc::new(sessions));
    post(&served_client(state), TOKEN)
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR);
}

/// Tokens are tried only so fast from one address, and spending that budget
/// leaves the one people sign in on alone.
#[tokio::test]
async fn the_endpoint_has_a_budget_of_its_own() {
    // Time stands still, or a slow run would earn some of the budget back.
    let ticking = state(ends("sid-1"), Arc::new(InMemorySessionStore::default()));
    let state = AppState::with_clock(
        ticking.config.clone(),
        ticking.services.clone(),
        ticking.probe.clone(),
        Arc::new(TestClock::new()),
        None,
    );
    let client = served_client(state).with_peer("198.51.100.9:4000".parse().unwrap());
    for _ in 0..BACKCHANNEL_LOGOUTS_PER_MINUTE {
        post(&client, "guess")
            .await
            .assert_status(StatusCode::BAD_REQUEST);
    }
    post(&client, "guess")
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_ne!(
        client.get("/v1/auth/login").send().await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}
