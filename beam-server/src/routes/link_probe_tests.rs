//! The link probe through the served router (issue #695).

use std::sync::Arc;
use std::time::Duration;

use beam_auth::utils::session_store::SessionData;
use beam_domain::services::{Clock, TestClock};
use kynos::http::StatusCode;
use kynos::test::TestClient;
use uuid::Uuid;

use super::{DEFAULT_PROBE_BYTES, MAX_PROBE_BYTES};
use crate::routes::rate_limit::LINK_PROBES_PER_MINUTE;
use crate::routes::test_support::{
    WithSession, make_app_state_with, make_app_state_with_clock, served_client,
};
use crate::state::AppState;

const PATH: &str = "/v1/link-probe";

async fn signed_in(state: &AppState) -> TestClient<AppState> {
    let session = SessionData {
        user_id: Uuid::new_v4().to_string(),
        ..SessionData::default()
    };
    let sessions = &state.services.session_store;
    let token = sessions.create(&session, 86_400, 86_400).await.unwrap();
    served_client(state.clone()).with_session(&token)
}

#[tokio::test]
async fn a_caller_who_is_not_signed_in_is_sent_nothing_to_time() {
    let state = make_app_state_with(|_| {});
    let response = served_client(state).get(PATH).send().await;
    response.assert_status(StatusCode::UNAUTHORIZED);
    assert!(response.bytes().len() < 4096);
}

#[tokio::test]
async fn the_size_asked_for_is_sent_up_to_the_cap() {
    let client = signed_in(&make_app_state_with(|_| {})).await;
    for (query, expected) in [
        ("", DEFAULT_PROBE_BYTES),
        ("?bytes=1", 1),
        // Not a whole number of pieces.
        ("?bytes=100000", 100_000),
        ("?bytes=4194304", MAX_PROBE_BYTES),
        ("?bytes=4194305", MAX_PROBE_BYTES),
        ("?bytes=4294967295", MAX_PROBE_BYTES),
    ] {
        let response = client.get(&format!("{PATH}{query}")).send().await;
        response.assert_status(StatusCode::OK);
        assert_eq!(response.bytes().len(), expected as usize, "{query}");
    }
}

/// A cached or a compressed answer would arrive faster than the link carries
/// anything else.
#[tokio::test]
async fn no_two_answers_are_alike_and_none_may_be_stored_or_recoded() {
    let client = signed_in(&make_app_state_with(|_| {})).await;
    let first = client.get(PATH).send().await;
    let second = client.get(PATH).send().await;
    first.assert_header("cache-control", "no-store, no-transform");
    first.assert_header("content-type", "application/octet-stream");
    assert_ne!(first.bytes(), second.bytes());

    // Random bytes use every value about equally. Anything a proxy could
    // shrink does not.
    let mut seen = [0_usize; 256];
    for byte in first.bytes() {
        seen[usize::from(*byte)] += 1;
    }
    let even = DEFAULT_PROBE_BYTES as usize / 256;
    assert!(
        seen.iter()
            .all(|count| (even / 2..even * 2).contains(count)),
        "{seen:?}"
    );
}

#[tokio::test]
async fn a_client_that_probes_without_end_is_refused() {
    let state = make_app_state_with(|_| {});
    let client = signed_in(&state).await;
    let probe = async || {
        client
            .get(&format!("{PATH}?bytes=1"))
            .peer("203.0.113.7:41000".parse().unwrap())
            .send()
            .await
            .status()
    };
    for _ in 0..LINK_PROBES_PER_MINUTE {
        assert_eq!(probe().await, StatusCode::OK);
    }
    assert_eq!(probe().await, StatusCode::TOO_MANY_REQUESTS);
}

/// The speed a viewer is told is the one a stream would get, not the line's.
#[tokio::test(start_paused = true)]
async fn the_upload_limits_hold_the_probe_as_they_hold_a_stream() {
    let clock = Arc::new(TestClock::new());
    let state = make_app_state_with_clock(
        // 1 MB a second.
        |config| config.upload.limit_kbps = Some(8_000),
        clock.clone(),
    );
    let client = signed_in(&state).await;
    let began = clock.monotonic();
    let path = format!("{PATH}?bytes=1000000");
    let mut probe = std::pin::pin!(client.get(&path).send());
    let response = loop {
        tokio::select! {
            biased;
            response = &mut probe => break response,
            // Everything that can go on without time passing has.
            () = tokio::time::sleep(Duration::from_millis(1)) => {
                clock.advance(Duration::from_millis(50));
            }
        }
    };
    assert_eq!(response.bytes().len(), 1_000_000);
    let took = clock.monotonic().saturating_duration_since(began);
    assert!(
        took >= Duration::from_millis(700) && took <= Duration::from_secs(2),
        "{took:?}"
    );
}
