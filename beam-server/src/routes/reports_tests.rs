use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::models::{CreateMovie, CreateShow};
use beam_domain::repositories::admin_log::AdminLogFilter;
use kynos::http::StatusCode;
use kynos::test::TestClient;
use serde_json::json;
use uuid::Uuid;

use crate::models::{TitleKind, TitleReportConnection, TitleReportReason};
use crate::routes::test_support::{WithSession, access_over, served_client, state_with};
use crate::state::AppState;

const ERRORS: &str = "https://beam.justinchung.net/reference/errors/";

/// Access is judged by the titles the test holds, so an id resolves to one.
fn app_state() -> AppState {
    state_with(|services| {
        services.access = access_over(
            services.movie_repo.clone(),
            services.show_repo.clone(),
            services.file_repo.clone(),
        );
    })
}

async fn sign_in(state: &AppState, name: &str, is_admin: bool) -> (Uuid, TestClient<AppState>) {
    let user = state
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
    let token = state
        .services
        .session_store
        .create(&session, 86_400, 86_400)
        .await
        .unwrap();
    let client = served_client(state.clone()).with_session(&token);
    (user.id, client)
}

async fn movie(state: &AppState, title: &str, year: u32) -> Uuid {
    state
        .services
        .movie_repo
        .find_or_create_by_identity(CreateMovie::new(title.to_owned(), Some(year), None))
        .await
        .unwrap()
        .id
}

async fn reports(admin: &TestClient<AppState>, query: &str) -> TitleReportConnection {
    admin
        .get(&format!("/v1/admin/reports{query}"))
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json()
}

#[tokio::test]
async fn a_viewers_report_reaches_an_administrator_until_it_is_closed() {
    let state = app_state();
    let (viewer_id, viewer) = sign_in(&state, "Grace", false).await;
    let (_, admin) = sign_in(&state, "Ada", true).await;
    let film = movie(&state, "20", 2009).await;

    viewer
        .post(&format!("/v1/media/{film}/reports"))
        .json(&json!({ "reason": "wrong_title", "note": "  It is the 2024 film \n" }))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let mut listed = reports(&admin, "").await;
    assert_eq!(listed.total, 1);
    let report = listed.items.remove(0);
    assert_eq!(report.media_id, film);
    assert_eq!((report.title.as_str(), report.year), ("20", Some(2009)));
    assert_eq!(report.kind, TitleKind::Movie);
    assert_eq!(report.reason, TitleReportReason::WrongTitle);
    assert_eq!(report.note.as_deref(), Some("It is the 2024 film"));
    assert_eq!(report.user_id, viewer_id);
    assert_eq!(report.user_name.as_deref(), Some("Grace"));

    let path = format!("/v1/admin/reports/{}", report.id);
    admin
        .delete(&path)
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(reports(&admin, "").await.total, 0);
    let log = state
        .services
        .admin_log
        .count_matching(&AdminLogFilter::default())
        .await
        .unwrap();
    assert_eq!(log, 1, "closing is in the admin log");

    admin
        .delete(&path)
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND)
        .assert_problem_type(&format!("{ERRORS}#title-report-not-found"));
}

/// A viewer watching an episode reports the show it is of.
#[tokio::test]
async fn a_report_of_a_season_is_one_of_its_show() {
    let state = app_state();
    let (_, viewer) = sign_in(&state, "Grace", false).await;
    let (_, admin) = sign_in(&state, "Ada", true).await;
    let shows = &state.services.show_repo;
    let show = shows
        .find_or_create_by_identity(CreateShow::new("Dark".to_owned(), None))
        .await
        .unwrap();
    let season = shows.find_or_create_season(show.id, 1).await.unwrap();

    viewer
        .post(&format!("/v1/media/{}/reports", season.id))
        .json(&json!({ "reason": "audio_or_subtitles" }))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let listed = reports(&admin, "").await;
    assert_eq!(listed.items[0].media_id, show.id);
    assert_eq!(listed.items[0].kind, TitleKind::Show);
    assert_eq!(listed.items[0].note, None);
}

#[tokio::test]
async fn a_viewer_may_neither_read_nor_close_reports() {
    let state = app_state();
    let (_, viewer) = sign_in(&state, "Grace", false).await;
    let (_, admin) = sign_in(&state, "Ada", true).await;
    let film = movie(&state, "20", 2009).await;
    viewer
        .post(&format!("/v1/media/{film}/reports"))
        .json(&json!({ "reason": "other" }))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let report = reports(&admin, "").await.items.remove(0);

    let refused = format!("{ERRORS}#admin-required");
    viewer
        .get("/v1/admin/reports")
        .send()
        .await
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(&refused);
    viewer
        .delete(&format!("/v1/admin/reports/{}", report.id))
        .send()
        .await
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(&refused);
    assert_eq!(reports(&admin, "").await.total, 1);
}

#[tokio::test]
async fn a_report_of_no_title_or_with_an_unusable_note_is_refused_and_not_kept() {
    let state = app_state();
    let (_, viewer) = sign_in(&state, "Grace", false).await;
    let (_, admin) = sign_in(&state, "Ada", true).await;
    let film = movie(&state, "20", 2009).await;

    viewer
        .post(&format!("/v1/media/{}/reports", Uuid::new_v4()))
        .json(&json!({ "reason": "wrong_title" }))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND)
        .assert_problem_type(&format!("{ERRORS}#media-not-found"));

    let report = format!("/v1/media/{film}/reports");
    // Too long, and holding a NUL, which a Postgres text column refuses.
    for note in ["é".repeat(1001), "a\0b".to_owned()] {
        let refused = viewer
            .post(&report)
            .json(&json!({ "reason": "other", "note": note }))
            .send()
            .await;
        refused
            .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
            .assert_problem_type(&format!("{ERRORS}#validation-failed"));
        assert!(refused.text().contains("/note"));
    }
    assert_eq!(reports(&admin, "").await.total, 0);

    // The longest note there is, once trimmed.
    viewer
        .post(&report)
        .json(&json!({ "reason": "other", "note": format!(" {} ", "é".repeat(1000)) }))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn the_list_pages_last_filed_first() {
    let state = app_state();
    let (_, viewer) = sign_in(&state, "Grace", false).await;
    let (_, admin) = sign_in(&state, "Ada", true).await;
    for title in ["Heat", "Alien", "Dune"] {
        let film = movie(&state, title, 1995).await;
        viewer
            .post(&format!("/v1/media/{film}/reports"))
            .json(&json!({ "reason": "playback_problem" }))
            .send()
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }

    let first = reports(&admin, "?first=2").await;
    assert_eq!(first.total, 3);
    assert!(first.page_info.has_next_page);
    assert!(!first.page_info.has_previous_page);
    let after = first.page_info.end_cursor.expect("a cursor to page on");
    let second = reports(&admin, &format!("?first=2&after={after}")).await;
    assert!(!second.page_info.has_next_page);
    assert!(second.page_info.has_previous_page);
    let titles: Vec<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|report| report.title.as_str())
        .collect();
    assert_eq!(titles, ["Dune", "Alien", "Heat"]);

    admin
        .get("/v1/admin/reports?after=not-a-cursor")
        .send()
        .await
        .assert_status(StatusCode::BAD_REQUEST)
        .assert_problem_type(&format!("{ERRORS}#invalid-cursor"));
}
