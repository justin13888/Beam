//! The administrators' streams and a user's sessions, and the changes that need
//! a recent sign-in, through the served router (issue #692).

use std::sync::Arc;
use std::time::Duration;

use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_auth::utils::session_store::in_memory::InMemorySessionStore;
use beam_domain::models::AdminLogCategory;
use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
use beam_domain::repositories::stream::in_memory::InMemoryMediaStreamRepository;
use beam_domain::services::{RealClock, TestClock};
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};
use serde_json::json;
use uuid::Uuid;

use super::RECENT_SIGN_IN_SECS;
use crate::models::streams::{AdminStreamConnection, AdminStreamKind};
use crate::routes::test_support::{WithSession, served_client, state_with};
use crate::services::playback_telemetry::{PlaybackTelemetryConfig, PlaybackTelemetryService};
use crate::services::stream_registry::{OpenStream, StreamKey, StreamKind, Viewer};
use crate::state::AppState;

const TOO_OLD: &str = "https://beam.justinchung.net/reference/errors/#recent-sign-in-required";

struct Fixture {
    state: AppState,
    clock: Arc<TestClock>,
    /// A file named after the film it is, which must never be shown.
    file_id: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let clock = Arc::new(TestClock::starting_at(chrono::Utc::now()));
        let files = Arc::new(InMemoryFileRepository::default());
        let file = beam_domain::test_utils::media_file(Uuid::new_v4(), "/videos/Secret Film.mkv");
        let file_id = file.id;
        files.files.lock().unwrap().insert(file_id, file);
        let state = state_with(|services| {
            services.session_store = Arc::new(InMemorySessionStore::new(clock.clone()));
            services.playback_telemetry = Arc::new(PlaybackTelemetryService::new(
                PlaybackTelemetryConfig {
                    enabled: true,
                    retention_days: 30,
                },
                Arc::new(
                    beam_domain::repositories::playback_telemetry::in_memory::InMemoryPlaybackTelemetryRepository::default(),
                ),
                files,
                Arc::new(InMemoryMediaStreamRepository::default()),
                Arc::new(RealClock),
            ));
        });
        Self {
            state,
            clock,
            file_id,
        }
    }

    async fn sign_in(&self, name: &str, is_admin: bool) -> (Uuid, TestClient<AppState>) {
        let user = self
            .state
            .services
            .user_repo
            .create(CreateUser {
                oidc_issuer: "https://test.example".to_owned(),
                oidc_subject: name.to_owned(),
                email: None,
                display_name: name.to_owned(),
                avatar_url: None,
                is_admin,
            })
            .await
            .unwrap();
        let session = SessionData {
            user_id: user.id.to_string(),
            ..SessionData::default()
        };
        let token = self
            .state
            .services
            .session_store
            .create(&session, 86_400, 86_400)
            .await
            .unwrap();
        let client = served_client(self.state.clone()).with_session(&token);
        (user.id, client)
    }

    fn stream(&self, user_id: Uuid) -> OpenStream {
        let key = StreamKey {
            session_id: Uuid::new_v4(),
            file_id: self.file_id,
            kind: StreamKind::Playback,
        };
        let viewer = Viewer {
            user_id,
            device: "Firefox on Linux".to_owned(),
            address: "192.0.2.4".to_owned(),
        };
        self.state.live.streams.open(key, viewer).unwrap()
    }

    /// How many administrator changes were recorded, and what they say.
    async fn records(&self) -> Vec<String> {
        let log = &self.state.services.admin_log;
        log.list_by_category(AdminLogCategory::System, 100, 0)
            .await
            .unwrap()
            .into_iter()
            .map(|entry| format!("{} {:?}", entry.message, entry.details))
            .collect()
    }

    async fn sessions_of(&self, user_id: Uuid) -> usize {
        let store = &self.state.services.session_store;
        store
            .list_for_user(&user_id.to_string())
            .await
            .unwrap()
            .len()
    }
}

/// Who, on what, from where, which version and since when -- and nothing that
/// says what is playing.
#[tokio::test]
async fn an_administrator_sees_who_is_streaming_and_never_what() {
    let fixture = Fixture::new();
    let (_, admin) = fixture.sign_in("admin", true).await;
    let (viewer, _) = fixture.sign_in("Viewer", false).await;
    let _open = fixture.stream(viewer);

    let response = admin.get("/v1/admin/streams").send().await;

    let listed: AdminStreamConnection = response.json();
    let [stream] = &listed.items[..] else {
        panic!("one stream runs: {listed:?}");
    };
    assert_eq!(stream.user_id, viewer);
    assert_eq!(stream.user_name.as_deref(), Some("Viewer"));
    assert_eq!(stream.device, "Firefox on Linux");
    assert_eq!(stream.address, "192.0.2.4");
    assert_eq!(stream.kind, AdminStreamKind::Playback);
    let version = stream.version.as_ref().expect("the file is known");
    assert_eq!(version.container, "matroska");
    let text = response.text();
    assert!(!text.contains("Secret"), "{text}");
    assert!(!text.contains(&fixture.file_id.to_string()), "{text}");
}

#[tokio::test]
async fn stopping_a_stream_ends_it_once_and_is_recorded_without_the_file() {
    let fixture = Fixture::new();
    let (_, admin) = fixture.sign_in("admin", true).await;
    let (viewer, _) = fixture.sign_in("Viewer", false).await;
    let open = fixture.stream(viewer);
    let untouched = fixture.stream(viewer);
    let id = fixture.state.live.streams.list()[0].id;
    let stop = async || {
        admin
            .delete(&format!("/v1/admin/streams/{id}"))
            .send()
            .await
    };

    stop().await.assert_status(StatusCode::NO_CONTENT);

    assert_ne!(open.is_stopped(), untouched.is_stopped(), "one of the two");
    let records = fixture.records().await;
    assert_eq!(records.len(), 1);
    assert!(records[0].contains(&viewer.to_string()));
    assert!(!records[0].contains(&fixture.file_id.to_string()));
    stop().await.assert_problem(
        StatusCode::NOT_FOUND,
        "https://beam.justinchung.net/reference/errors/#stream-not-found",
    );
    assert_eq!(fixture.records().await.len(), 1);
}

/// Another person's streams are neither listed for nor stopped by anybody but
/// an administrator.
#[tokio::test]
async fn a_member_can_neither_list_nor_stop_streams() {
    let fixture = Fixture::new();
    let (_, member) = fixture.sign_in("member", false).await;
    let (viewer, _) = fixture.sign_in("Viewer", false).await;
    let open = fixture.stream(viewer);
    let id = fixture.state.live.streams.list()[0].id;

    for request in [
        member.get("/v1/admin/streams"),
        member.delete(&format!("/v1/admin/streams/{id}")),
        member.delete(&format!("/v1/admin/users/{viewer}/sessions")),
    ] {
        request.send().await.assert_status(StatusCode::FORBIDDEN);
    }

    assert!(!open.is_stopped());
    assert_eq!(fixture.sessions_of(viewer).await, 1);
}

#[tokio::test]
async fn signing_a_user_out_everywhere_ends_their_sessions_only() {
    let fixture = Fixture::new();
    let (admin_id, admin) = fixture.sign_in("admin", true).await;
    let (target, _) = fixture.sign_in("Target", false).await;

    admin
        .delete(&format!("/v1/admin/users/{target}/sessions"))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);

    assert_eq!(fixture.sessions_of(target).await, 0);
    assert_eq!(fixture.sessions_of(admin_id).await, 1);
    assert!(fixture.records().await[0].contains(&target.to_string()));

    admin
        .delete(&format!("/v1/admin/users/{}/sessions", Uuid::new_v4()))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

/// The changes to users that need a recent sign-in are allowed up to the limit
/// and refused past it, changing nothing; stopping a stream and reading are not
/// among them. Deleting a library, the other one, is only tried past it: this
/// fixture's library service is a stand-in.
#[tokio::test]
async fn only_the_risky_changes_need_a_recent_sign_in() {
    let fixture = Fixture::new();
    let (_, admin) = fixture.sign_in("admin", true).await;
    let (target, _) = fixture.sign_in("Target", false).await;
    let _open = fixture.stream(target);
    let risky = async || -> Vec<TestResponse> {
        let user = format!("/v1/admin/users/{target}");
        vec![
            admin
                .patch(&user)
                .json(&json!({ "disabled": false }))
                .send()
                .await,
            admin
                .put(&format!("{user}/access"))
                .json(&json!({ "all_libraries": true, "library_ids": [] }))
                .send()
                .await,
            admin.delete(&format!("{user}/sessions")).send().await,
        ]
    };

    fixture
        .clock
        .advance(Duration::from_secs(RECENT_SIGN_IN_SECS.unsigned_abs()));
    for response in risky().await {
        assert_ne!(response.status(), StatusCode::FORBIDDEN);
    }
    let before = fixture.records().await.len();

    fixture.clock.advance(Duration::from_secs(1));
    for response in risky().await {
        response.assert_problem(StatusCode::FORBIDDEN, TOO_OLD);
    }
    admin
        .delete(&format!("/v1/admin/libraries/{}", Uuid::new_v4()))
        .send()
        .await
        .assert_problem(StatusCode::FORBIDDEN, TOO_OLD);
    assert_eq!(fixture.records().await.len(), before, "nothing was changed");

    for path in ["/v1/admin/streams", "/v1/admin/users", "/v1/admin/status"] {
        admin.get(path).send().await.assert_status(StatusCode::OK);
    }
    let stream = fixture.state.live.streams.list()[0].id;
    admin
        .delete(&format!("/v1/admin/streams/{stream}"))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);
}
