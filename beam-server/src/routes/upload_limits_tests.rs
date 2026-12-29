//! The upload limits through the served router (issue #691).

use std::sync::Arc;

use async_trait::async_trait;
use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::models::AdminLogCategory;
use beam_domain::models::upload_limits::UploadLimits;
use beam_domain::repositories::UploadLimitsRepository;
use kynos::http::StatusCode;
use kynos::test::TestClient;
use sea_orm::DbErr;
use serde_json::{Value, json};

use crate::routes::test_support::{
    WithSession, make_app_state_with, outage, served_client, state_with,
};
use crate::state::AppState;

const PATH: &str = "/v1/admin/upload-limits";

/// A server configured with a limit of 20 Mbit/s.
fn configured() -> AppState {
    make_app_state_with(|config| config.upload.limit_kbps = Some(20_000))
}

async fn signed_in_as(state: &AppState, is_admin: bool) -> TestClient<AppState> {
    let user = state
        .services
        .user_repo
        .create(CreateUser {
            oidc_issuer: "https://test.example".to_owned(),
            oidc_subject: format!("admin: {is_admin}"),
            email: None,
            display_name: "Somebody".to_owned(),
            avatar_url: None,
            is_admin,
        })
        .await
        .unwrap();
    let session = SessionData {
        user_id: user.id.to_string(),
        ..SessionData::default()
    };
    let sessions = &state.services.session_store;
    let token = sessions.create(&session, 86_400, 86_400).await.unwrap();
    served_client(state.clone()).with_session(&token)
}

async fn records(state: &AppState) -> usize {
    let log = &state.services.admin_log;
    let entries = log.list_by_category(AdminLogCategory::System, 100, 0).await;
    entries.unwrap().len()
}

#[tokio::test]
async fn an_administrator_replaces_the_configured_limits_and_returns_to_them() {
    let state = configured();
    let admin = signed_in_as(&state, true).await;
    let read = async || admin.get(PATH).send().await.json::<Value>();
    let from_configuration = json!({ "server_kbps": 20_000, "per_user_kbps": null });
    assert_eq!(read().await, from_configuration);

    let chosen = json!({ "server_kbps": null, "per_user_kbps": 8_000 });
    let response = admin.put(PATH).json(&chosen).send().await;
    assert_eq!(response.json::<Value>(), chosen);
    assert_eq!(read().await, chosen);
    let stored = state.services.upload_limits.find().await.unwrap();
    assert_eq!(
        stored,
        Some(state.live.uploads.limits()),
        "it outlives a restart"
    );

    let response = admin.delete(PATH).send().await;
    assert_eq!(response.json::<Value>(), from_configuration);
    assert_eq!(read().await, from_configuration);
    assert_eq!(state.services.upload_limits.find().await.unwrap(), None);
    assert_eq!(records(&state).await, 2, "each change is recorded");
}

#[tokio::test]
async fn a_limit_out_of_bounds_is_refused_and_changes_nothing() {
    let state = configured();
    let admin = signed_in_as(&state, true).await;
    let before = state.live.uploads.limits();
    for (server, per_user) in [(499, 500), (500, 100_000_001), (0, 500)] {
        let body = json!({ "server_kbps": server, "per_user_kbps": per_user });
        let response = admin.put(PATH).json(&body).send().await;
        response.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let bounds = json!({ "server_kbps": 500, "per_user_kbps": 100_000_000 });
    assert_eq!(state.live.uploads.limits(), before);
    let response = admin.put(PATH).json(&bounds).send().await;
    response.assert_status(StatusCode::OK);
}

/// A limit left out is a mistake, not a limit lifted.
#[tokio::test]
async fn a_body_that_does_not_name_both_limits_is_refused_and_changes_nothing() {
    let state = configured();
    let admin = signed_in_as(&state, true).await;
    let before = state.live.uploads.limits();
    for body in [
        json!({}),
        json!({ "server_kbps": 8_000 }),
        json!({ "per_user_kbps": null }),
        json!({ "server_kbps": 8_000, "per_user_kpbs": 8_000 }),
    ] {
        let response = admin.put(PATH).json(&body).send().await;
        response.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(state.live.uploads.limits(), before);
    assert_eq!(state.services.upload_limits.find().await.unwrap(), None);
}

/// The server as `main` starts it, over `state`'s own configuration and stores.
async fn restarted(state: &AppState) -> Result<AppState, DbErr> {
    AppState::start(
        state.config.clone(),
        state.services.clone(),
        state.probe.clone(),
        state.clock().clone(),
        None,
    )
    .await
}

#[tokio::test]
async fn a_restart_keeps_an_administrators_limits() {
    let state = configured();
    let admin = signed_in_as(&state, true).await;
    let chosen = json!({ "server_kbps": null, "per_user_kbps": 8_000 });
    let response = admin.put(PATH).json(&chosen).send().await;
    response.assert_status(StatusCode::OK);

    let again = restarted(&state).await.unwrap();
    assert_ne!(
        again.live.uploads.limits(),
        configured().live.uploads.limits()
    );
    assert_eq!(again.live.uploads.limits(), state.live.uploads.limits());
}

/// Starting without the stored limits would lift them unnoticed.
#[tokio::test]
async fn a_server_that_cannot_read_its_limits_does_not_start() {
    let state = state_with(|services| services.upload_limits = Arc::new(Unavailable));
    assert!(restarted(&state).await.is_err());
}

#[tokio::test]
async fn a_member_can_neither_read_nor_change_them() {
    let state = configured();
    let member = signed_in_as(&state, false).await;
    let before = state.live.uploads.limits();
    let none = json!({ "server_kbps": null, "per_user_kbps": null });
    for request in [
        member.get(PATH),
        member.put(PATH).json(&none),
        member.delete(PATH),
    ] {
        request.send().await.assert_status(StatusCode::FORBIDDEN);
    }
    assert_eq!(state.live.uploads.limits(), before);
}

#[derive(Debug)]
struct Unavailable;

#[async_trait]
impl UploadLimitsRepository for Unavailable {
    async fn find(&self) -> Result<Option<UploadLimits>, DbErr> {
        Err(outage())
    }

    async fn replace(&self, _: UploadLimits) -> Result<(), DbErr> {
        Err(outage())
    }

    async fn clear(&self) -> Result<(), DbErr> {
        Err(outage())
    }
}

/// A change that would be lost at the next restart is not made.
#[tokio::test]
async fn limits_that_cannot_be_stored_are_not_put_in_force() {
    let state = state_with(|services| services.upload_limits = Arc::new(Unavailable));
    let admin = signed_in_as(&state, true).await;
    let body = json!({ "server_kbps": 500, "per_user_kbps": null });
    for request in [admin.put(PATH).json(&body), admin.delete(PATH)] {
        let response = request.send().await;
        response.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert!(state.live.uploads.limits().is_unlimited());
    assert_eq!(records(&state).await, 0);
}
