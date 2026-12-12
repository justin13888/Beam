//! Subcutaneous tests for the same-origin enforcement itself.
//!
//! The unit tests beside `extract_origin` cover parsing in isolation; these
//! drive the interceptor against a real `AppState`, which is the only way to
//! reach the allow-list and the decision built on it. This is a CSRF control:
//! when it stops working, nothing observable changes until someone exploits it.

use kynos::http::StatusCode;
use kynos::prelude::*;
use kynos::response::status::NoContent;
use kynos::test::TestClient;

use crate::routes::test_support::make_app_state_with;
use crate::routes::v1_group;
use crate::state::AppState;

/// A route that does nothing, so the only thing under test is the interceptor.
#[kynos::post("/thing", operation_id = "csrfProbe")]
async fn probe() -> NoContent {
    NoContent
}

/// The same route on a safe method, to prove those are never checked.
#[kynos::get("/thing", operation_id = "csrfProbeSafe")]
async fn probe_safe() -> NoContent {
    NoContent
}

/// The same route on the other three unsafe methods Beam's operations use.
#[kynos::put("/thing", operation_id = "csrfProbePut")]
async fn probe_put() -> NoContent {
    NoContent
}

#[kynos::patch("/thing", operation_id = "csrfProbePatch")]
async fn probe_patch() -> NoContent {
    NoContent
}

#[kynos::delete("/thing", operation_id = "csrfProbeDelete")]
async fn probe_delete() -> NoContent {
    NoContent
}

fn client(extra_allowed_origins: Option<&str>) -> TestClient<AppState> {
    let state = make_app_state_with(|config| {
        config.web_url = "http://localhost:5173".to_owned();
        config.server_url = "http://localhost:3000".to_owned();
        config.extra_allowed_origins = extra_allowed_origins.map(str::to_owned);
    });

    // Mounted the way every `/v1` operation is, so the safe-method case below
    // tests the scoping the served router uses rather than a copy of it.
    let service = Router::new()
        .group(v1_group().mount(kynos::routes![
            probe,
            probe_safe,
            probe_put,
            probe_patch,
            probe_delete,
        ]))
        .build(state)
        .expect("the probe router describes itself");

    TestClient::new(service)
}

async fn post_with(client: &TestClient<AppState>, header: &str, value: &str) -> StatusCode {
    client
        .post("/thing")
        .header(header, value)
        .send()
        .await
        .status()
}

#[tokio::test]
async fn the_configured_web_and_server_origins_are_both_accepted() {
    let client = client(None);

    for origin in ["http://localhost:5173", "http://localhost:3000"] {
        assert_eq!(
            post_with(&client, "Origin", origin).await,
            StatusCode::NO_CONTENT,
            "{origin} is configured and must be accepted"
        );
    }
}

#[tokio::test]
async fn an_unrecognised_origin_is_rejected() {
    let client = client(None);
    assert_eq!(
        post_with(&client, "Origin", "http://evil.example.com").await,
        StatusCode::FORBIDDEN
    );
}

/// The reason `extract_origin` compares whole origins rather than prefixes.
#[tokio::test]
async fn a_lookalike_host_is_rejected() {
    let client = client(None);
    assert_eq!(
        post_with(&client, "Origin", "http://localhost:5173.evil.example").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn extra_allowed_origins_are_honoured_and_normalised() {
    // Trailing slashes and surrounding whitespace are what a human writing an
    // environment variable actually produces.
    let client = client(Some(" https://beam.example.com/ , https://tv.example.com "));

    for origin in ["https://beam.example.com", "https://tv.example.com"] {
        assert_eq!(
            post_with(&client, "Origin", origin).await,
            StatusCode::NO_CONTENT,
            "{origin} was configured and must be accepted"
        );
    }
}

#[tokio::test]
async fn referer_is_used_when_there_is_no_origin_header() {
    let client = client(None);
    assert_eq!(
        post_with(&client, "Referer", "http://localhost:5173/library/42?x=1").await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn a_malformed_header_is_rejected_rather_than_ignored() {
    let client = client(None);
    assert_eq!(
        post_with(&client, "Origin", "not-a-url").await,
        StatusCode::FORBIDDEN
    );
}

/// A header that is not printable ASCII is refused, not read as absent:
/// absent is the one case the check lets through, so an unreadable `Origin`
/// treated as missing would be a way past it.
#[tokio::test]
async fn an_unreadable_origin_or_referer_is_refused_rather_than_treated_as_absent() {
    let client = client(None);
    for header in ["Origin", "Referer"] {
        let status = post_with(&client, header, "http://évil.example").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{header}");
    }
}

/// Non-browser clients send neither header and never carry the cookie, so
/// `SameSite=Lax` is what actually stops the attack this guards against.
#[tokio::test]
async fn a_request_with_no_origin_or_referer_is_allowed() {
    let client = client(None);
    let status = client.post("/thing").send().await.status();
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn safe_methods_are_never_checked() {
    let client = client(None);
    let status = client
        .get("/thing")
        .header("Origin", "http://evil.example.com")
        .send()
        .await
        .status();
    // `probe_safe` answers `NoContent`, so reaching the handler is a 204. What
    // matters is that it is not the interceptor's 403.
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// The interceptor's 403 is a declared response, not something it renders on
/// the side. Under Salvo this status existed only at run time (issue #123).
#[tokio::test]
async fn the_rejection_is_a_declared_problem_document() {
    let client = client(None);
    client
        .post("/thing")
        .header("Origin", "http://evil.example.com")
        .send()
        .await
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(
            "https://beam.justinchung.net/reference/errors/#cross-origin-rejected",
        );
}

// ── The CSRF review of issue #526 ────────────────────────────────────────────
//
// Each case below is a way round a same-origin check that the review looked
// for and found closed. They pass on the code the review read; they are here
// so a change that opens one fails.

/// Every unsafe method is checked, not only `POST`: a cross-site page can send
/// `PUT`, `PATCH` and `DELETE` with `fetch`, and Beam's operations use all
/// three to change state.
#[tokio::test]
async fn every_unsafe_method_is_checked() {
    let client = client(None);
    for (method, request) in [
        ("PUT", client.put("/thing")),
        ("PATCH", client.patch("/thing")),
        ("DELETE", client.delete("/thing")),
    ] {
        let status = request
            .header("Origin", "http://evil.example.com")
            .send()
            .await
            .status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}");
    }
}

/// `Origin: null` is what a browser sends from a sandboxed frame, a `data:`
/// document and after some cross-origin redirects -- every one of them a page
/// an attacker can build. It is refused, not read as no origin at all.
#[tokio::test]
async fn a_null_origin_is_refused() {
    let client = client(None);
    assert_eq!(
        post_with(&client, "Origin", "null").await,
        StatusCode::FORBIDDEN
    );
}

/// The content-type half of CSRF. An HTML form can send only
/// `application/x-www-form-urlencoded`, `multipart/form-data` and
/// `text/plain`, and so can a `fetch` that is to skip the preflight. Every
/// operation that reads a body reads it as JSON, so even a request the origin
/// check let through -- here one with no `Origin` at all, carrying the session
/// -- is refused before the handler and changes nothing.
#[tokio::test]
async fn a_write_with_a_form_or_text_body_is_refused_and_changes_nothing() {
    let state = crate::routes::test_support::make_app_state();
    let client = crate::routes::test_support::signed_in_client(state).await;
    let preferences = "/v1/me/language-preferences";
    let body = r#"{"audio_languages":["fr"],"subtitle_languages":["fr"],"subtitle_mode":"always"}"#;

    for media_type in [
        "text/plain",
        "application/x-www-form-urlencoded",
        "multipart/form-data; boundary=x",
    ] {
        client
            .put(preferences)
            .body(media_type, body)
            .send()
            .await
            .assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    let stored: serde_json::Value = client
        .get(preferences)
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(stored["audio_languages"], serde_json::json!([]), "{stored}");
}
