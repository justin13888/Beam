//! Telling one's own sessions apart: what a sign-in is named, renaming it, and
//! which one is asking (issue #692).

use std::sync::Arc;

use beam_auth::utils::session_store::SessionData;
use beam_auth::utils::session_store::in_memory::InMemorySessionStore;
use kynos::http::StatusCode;
use kynos::test::TestClient;
use serde_json::json;
use uuid::Uuid;

use crate::models::SessionConnection;
use crate::routes::test_support::{WithSession, served_client, state_with};
use crate::state::AppState;

struct Device {
    id: Uuid,
    client: TestClient<AppState>,
}

/// One device of `user`, signed in and named `name`.
async fn device(state: &AppState, user: Uuid, name: &str) -> Device {
    let store = &state.services.session_store;
    let session = SessionData {
        user_id: user.to_string(),
        name: name.to_owned(),
        ..SessionData::default()
    };
    let token = store.create(&session, 3600, 3600).await.unwrap();
    Device {
        id: store.get(&token).await.unwrap().unwrap().id,
        client: served_client(state.clone()).with_session(&token),
    }
}

fn state() -> AppState {
    state_with(|services| {
        services.session_store = Arc::new(InMemorySessionStore::default());
    })
}

impl Device {
    /// Each session this device's user has: its name, and whether it is this.
    async fn sessions(&self) -> Vec<(Uuid, String, bool)> {
        let listed: SessionConnection = self.client.get("/v1/sessions").send().await.json();
        listed
            .items
            .into_iter()
            .map(|session| (session.id, session.name, session.current))
            .collect()
    }

    async fn rename(&self, id: Uuid, name: &str) -> StatusCode {
        let path = format!("/v1/sessions/{id}");
        let body = json!({ "name": name });
        let response = self.client.patch(&path).json(&body).send().await;
        response.status()
    }
}

/// Two phones of one model, renamed apart, each seeing itself as current.
#[tokio::test]
async fn a_renamed_session_is_listed_by_its_new_name_and_the_caller_is_marked() {
    let state = state();
    let user = Uuid::new_v4();
    let kitchen = device(&state, user, "Beam for Android").await;
    let bedroom = device(&state, user, "Beam for Android (2)").await;

    let renamed = kitchen.rename(bedroom.id, "  Bedroom tablet ").await;
    assert_eq!(renamed, StatusCode::NO_CONTENT);

    for (asking, other) in [(&kitchen, &bedroom), (&bedroom, &kitchen)] {
        let sessions = asking.sessions().await;
        assert_eq!(sessions.len(), 2);
        for (id, name, current) in sessions {
            assert_eq!(current, id == asking.id && id != other.id);
            let expected = if id == bedroom.id {
                "Bedroom tablet"
            } else {
                "Beam for Android"
            };
            assert_eq!(name, expected);
        }
    }
}

#[tokio::test]
async fn nobody_renames_somebody_elses_session() {
    let state = state();
    let mine = device(&state, Uuid::new_v4(), "Mine").await;
    let theirs = device(&state, Uuid::new_v4(), "Theirs").await;

    let foreign = mine.rename(theirs.id, "Gotcha").await;
    let unknown = mine.rename(Uuid::new_v4(), "Gotcha").await;

    assert_eq!(foreign, StatusCode::NOT_FOUND);
    assert_eq!(unknown, foreign, "whether it exists is not said");
    assert_eq!(theirs.sessions().await[0].1, "Theirs");
}

#[tokio::test]
async fn a_name_that_is_empty_or_unreasonable_is_refused() {
    let state = state();
    let mine = device(&state, Uuid::new_v4(), "Mine").await;
    for name in ["", "   ", "a\nb", &"x".repeat(1000)] {
        let refused = mine.rename(mine.id, name).await;
        assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY, "{name:?}");
    }
    assert_eq!(mine.sessions().await[0].1, "Mine");
}

/// A stored second no `DateTime` can hold is a corrupt row: reported as
/// an error rather than rendered as some other instant. The in-memory
/// store stamps from a `DateTime` clock, so only the SQL store can hold
/// such a row, and the conversion is exercised directly.
#[test]
fn a_session_with_an_unrepresentable_timestamp_is_an_error() {
    use crate::models::auth::SessionSummary;

    let id = uuid::Uuid::nil();
    let data = |created_at: i64, last_active: i64| SessionData {
        user_id: "00000000-0000-0000-0000-000000000001".to_string(),
        device_hash: "device".to_string(),
        ip: "127.0.0.1".to_string(),
        created_at,
        last_active,
        ..SessionData::default()
    };

    assert!(SessionSummary::from_store(id, data(i64::MAX, 0), id).is_err());
    assert!(SessionSummary::from_store(id, data(0, i64::MAX), id).is_err());
    let summary = SessionSummary::from_store(id, data(1_700_000_000, 1_700_007_200), id)
        .expect("representable seconds convert");
    assert_eq!(summary.created_at.as_second(), 1_700_000_000);
    assert_eq!(summary.last_active_at.as_second(), 1_700_007_200);
}
