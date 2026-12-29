//! The administrator's enrichment routes (issue #185) through the served
//! router: real handlers over the real `EnrichmentControl`, with in-memory
//! stores and the in-memory provider below the trait line. Each test asserts
//! the response and what it changed in the stores.

use std::sync::Arc;

use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::models::enrichment::{EnrichmentStatus, EnrichmentTargetId, MetadataField};
use beam_domain::models::{
    CreateLibrary, CreateMediaFile, CreateMovie, CreateMovieEntry, CreateShow, FileStatus,
    MediaFileContent, PinSource,
};
use beam_domain::providers::enrichment::test_utils::InMemoryEnrichmentProvider;
use beam_domain::providers::enrichment::{EnrichmentError, ExternalMediaRef, MovieSearchHit};
use beam_domain::test_utils::create_media_file;
use chrono::Utc;
use kynos::http::StatusCode;
use kynos::test::TestClient;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::models::{MediaEnrichment, MediaEnrichmentConnection, TitleFile};
use crate::routes::test_support::{WithSession, served_client};
use crate::state::AppState;

const VALIDATION_FAILED: &str = "https://beam.justinchung.net/reference/errors/#validation-failed";

struct Fixture {
    /// The served router, signed in as an administrator.
    client: TestClient<AppState>,
    state: AppState,
}

async fn fixture(provider: InMemoryEnrichmentProvider) -> Fixture {
    let state = crate::routes::test_support::make_app_state_with_enrichment(Arc::new(provider));
    let admin = session(&state, true).await;
    Fixture {
        client: served_client(state.clone()).with_session(&admin),
        state,
    }
}

/// Seeds a user and a session and returns the `beam_session` cookie value.
async fn session(state: &AppState, is_admin: bool) -> String {
    let user = state
        .services
        .user_repo
        .create(CreateUser {
            oidc_issuer: "https://test.example".to_string(),
            oidc_subject: format!("subject-{is_admin}"),
            email: None,
            display_name: "Someone".to_string(),
            avatar_url: None,
            is_admin,
        })
        .await
        .unwrap();
    state
        .services
        .session_store
        .create(
            &SessionData {
                user_id: user.id.to_string(),
                device_hash: "test-device".to_string(),
                ip: "127.0.0.1".to_string(),
                ..SessionData::default()
            },
            86400,
            86400,
        )
        .await
        .unwrap()
}

impl Fixture {
    /// A movie, queued.
    async fn movie(&self, title: &str, year: Option<u32>) -> Uuid {
        let movie = self
            .state
            .services
            .movie_repo
            .find_or_create_by_identity(CreateMovie::new(title.to_string(), year, None))
            .await
            .unwrap();
        self.state
            .services
            .enrichment_repo
            .ensure_pending(EnrichmentTargetId::Movie(movie.id))
            .await
            .unwrap();
        movie.id
    }

    /// A show, queued.
    async fn show(&self, title: &str) -> Uuid {
        let show = self
            .state
            .services
            .show_repo
            .find_or_create_by_identity(CreateShow::new(title.to_string(), None))
            .await
            .unwrap();
        self.state
            .services
            .enrichment_repo
            .ensure_pending(EnrichmentTargetId::Show(show.id))
            .await
            .unwrap();
        show.id
    }

    async fn mark_unmatched(&self, target: EnrichmentTargetId, secs: i64) {
        let repo = &self.state.services.enrichment_repo;
        let row = repo.find_by_target(target).await.unwrap().unwrap();
        repo.mark_unmatched(
            row.id,
            "no candidate cleared the match threshold",
            chrono::DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap(),
        )
        .await
        .unwrap();
    }

    async fn mark_enriched(&self, target: EnrichmentTargetId, matched_ref: &str) {
        let repo = &self.state.services.enrichment_repo;
        let row = repo.find_by_target(target).await.unwrap().unwrap();
        repo.mark_enriched(row.id, matched_ref, 0.9, Utc::now())
            .await
            .unwrap();
    }

    async fn row(&self, target: EnrichmentTargetId) -> beam_domain::models::EnrichmentState {
        self.state
            .services
            .enrichment_repo
            .find_by_target(target)
            .await
            .unwrap()
            .unwrap()
    }
}

fn hit(provider_ref: &str, title: &str, year: Option<u32>) -> MovieSearchHit {
    let (provider, native) = provider_ref.split_once(':').unwrap();
    MovieSearchHit {
        external_ref: ExternalMediaRef::new(provider, native),
        title: title.to_string(),
        original_title: None,
        year,
        popularity: None,
        vote_average: None,
    }
}

#[tokio::test]
async fn every_enrichment_route_is_for_administrators_only() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let regular = session(&f.state, false).await;
    let regular = served_client(f.state.clone()).with_session(&regular);
    let anonymous = served_client(f.state.clone());
    let id = f.movie("Heat", None).await;
    let routes = [
        ("GET", "/v1/admin/enrichment".to_string()),
        ("GET", format!("/v1/admin/media/{id}/enrichment")),
        ("GET", format!("/v1/admin/media/{id}/match-candidates")),
        ("POST", format!("/v1/admin/media/{id}/match")),
        ("DELETE", format!("/v1/admin/media/{id}/match")),
        ("PUT", format!("/v1/admin/media/{id}/enrichment/locks")),
        ("POST", "/v1/admin/media/refresh".to_string()),
        ("POST", format!("/v1/admin/libraries/{id}/refresh")),
    ];
    fn request<'a>(
        client: &'a TestClient<AppState>,
        method: &str,
        path: &str,
    ) -> kynos::test::TestRequest<'a, AppState> {
        match method {
            "GET" => client.get(path),
            "PUT" => client.put(path).json(&json!({ "locked_fields": [] })),
            "DELETE" => client.delete(path),
            _ => client.post(path).json(&json!({ "external_ref": "tmdb:1" })),
        }
    }
    for (method, path) in &routes {
        assert_eq!(
            request(&anonymous, method, path).send().await.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            request(&regular, method, path).send().await.status(),
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    assert_eq!(
        f.row(EnrichmentTargetId::Movie(id)).await.status,
        EnrichmentStatus::Pending,
        "a refused request changed nothing"
    );
}

/// An enrichment-state store that fails every call: what a database outage
/// looks like from the enrichment control.
#[derive(Debug)]
struct FailingStates;

#[async_trait::async_trait]
impl beam_domain::repositories::EnrichmentStateRepository for FailingStates {
    async fn ensure_pending(&self, _: EnrichmentTargetId) -> Result<(), sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn fetch_due(
        &self,
        _: chrono::DateTime<Utc>,
        _: u32,
    ) -> Result<Vec<beam_domain::models::EnrichmentState>, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn find_by_target(
        &self,
        _: EnrichmentTargetId,
    ) -> Result<Option<beam_domain::models::EnrichmentState>, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn mark_enriched(
        &self,
        _: Uuid,
        _: &str,
        _: f32,
        _: chrono::DateTime<Utc>,
    ) -> Result<(), sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn mark_unmatched(
        &self,
        _: Uuid,
        _: &str,
        _: chrono::DateTime<Utc>,
    ) -> Result<(), sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn mark_retrying(
        &self,
        _: Uuid,
        _: &str,
        _: u32,
        _: chrono::DateTime<Utc>,
        _: chrono::DateTime<Utc>,
    ) -> Result<(), sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn mark_failed(
        &self,
        _: Uuid,
        _: &str,
        _: chrono::DateTime<Utc>,
    ) -> Result<(), sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn request_refresh(
        &self,
        _: EnrichmentTargetId,
        _: bool,
    ) -> Result<bool, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn request_refresh_library(&self, _: Uuid, _: bool) -> Result<u64, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn request_refresh_all(&self, _: bool) -> Result<u64, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn set_locked_fields(
        &self,
        _: EnrichmentTargetId,
        _: &beam_domain::models::enrichment::FieldLocks,
    ) -> Result<beam_domain::models::EnrichmentState, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn list(
        &self,
        _: &beam_domain::models::enrichment::EnrichmentListQuery,
    ) -> Result<Vec<beam_domain::models::EnrichmentState>, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn count(
        &self,
        _: &beam_domain::models::enrichment::EnrichmentListFilter,
    ) -> Result<u64, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
    async fn count_by_status(
        &self,
    ) -> Result<beam_domain::models::enrichment::EnrichmentStatusCounts, sea_orm::DbErr> {
        Err(crate::routes::test_support::outage())
    }
}

/// NFR-205: an enrichment queue that cannot be read is a 500 on the list,
/// never an empty page that tells an administrator nothing needs fixing, and
/// one that cannot be written is a 500 on a refresh, never the 204 that says
/// the title was queued.
#[tokio::test]
async fn an_enrichment_store_failure_is_a_500_never_an_empty_queue_or_a_queued_refresh() {
    let state = crate::routes::test_support::state_with(|services| {
        services.enrichment_control = crate::routes::test_support::enrichment_control(
            services.movie_repo.clone(),
            services.show_repo.clone(),
            Arc::new(FailingStates),
            services.file_repo.clone(),
            services.library_repo.clone(),
            Arc::new(InMemoryEnrichmentProvider::new(&["tmdb"])),
            services.admin_log.clone(),
        );
    });
    let admin = session(&state, true).await;
    let client = served_client(state).with_session(&admin);

    let list = client.get("/v1/admin/enrichment").send().await;
    list.assert_status(StatusCode::INTERNAL_SERVER_ERROR)
        .assert_problem_type("https://beam.justinchung.net/reference/errors/#internal");
    assert!(!list.text().contains("items"), "no page is answered");

    client
        .post("/v1/admin/media/refresh")
        .send()
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR)
        .assert_problem_type("https://beam.justinchung.net/reference/errors/#internal");
}

#[tokio::test]
async fn the_list_pages_unmatched_titles_newest_first_with_their_errors() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let older = f.movie("Heat", Some(1995)).await;
    let newer = f.show("The Office").await;
    let _pending = f.movie("Alien", None).await;
    f.mark_unmatched(EnrichmentTargetId::Movie(older), 1).await;
    f.mark_unmatched(EnrichmentTargetId::Show(newer), 2).await;

    let first: MediaEnrichmentConnection = f
        .client
        .get("/v1/admin/enrichment?status=unmatched&first=1")
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(first.total, 2);
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].media_id, newer);
    assert_eq!(first.items[0].title, "The Office");
    assert_eq!(
        first.items[0].last_error.as_deref(),
        Some("no candidate cleared the match threshold")
    );
    assert!(first.page_info.has_next_page);
    assert!(!first.page_info.has_previous_page);

    let after = first.page_info.end_cursor.expect("a cursor to page on");
    let second: MediaEnrichmentConnection = f
        .client
        .get(&format!(
            "/v1/admin/enrichment?status=unmatched&first=1&after={after}"
        ))
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].media_id, older);
    assert_eq!(second.items[0].year, Some(1995));
    assert!(!second.page_info.has_next_page);
    assert!(second.page_info.has_previous_page);

    let movies: MediaEnrichmentConnection = f
        .client
        .get("/v1/admin/enrichment?kind=movie")
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(movies.total, 2, "both movies, whatever their status");
}

#[tokio::test]
async fn the_list_refuses_a_page_it_cannot_serve() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    // A page size outside its published 1-100 is refused by Kynos's
    // `QueryParams` check, before the handler's own.
    for (query, problem_type) in [
        ("first=0", "about:blank"),
        ("first=101", "about:blank"),
        (
            "after=not-a-cursor",
            "https://beam.justinchung.net/reference/errors/#invalid-cursor",
        ),
    ] {
        f.client
            .get(&format!("/v1/admin/enrichment?{query}"))
            .send()
            .await
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(problem_type);
    }
    assert_eq!(
        f.client
            .get("/v1/admin/enrichment?status=lost")
            .send()
            .await
            .status(),
        StatusCode::BAD_REQUEST,
        "a status no title has"
    );
}

#[tokio::test]
async fn one_titles_enrichment_is_read_by_its_id() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let id = f.movie("Heat", Some(1995)).await;
    f.mark_unmatched(EnrichmentTargetId::Movie(id), 1).await;

    let detail: MediaEnrichment = f
        .client
        .get(&format!("/v1/admin/media/{id}/enrichment"))
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(detail.media_id, id);
    assert_eq!(detail.status, crate::models::EnrichmentStatus::Unmatched);
    assert_eq!(detail.kind, crate::models::TitleKind::Movie);
    assert!(detail.locked_fields.is_empty());

    f.client
        .get(&format!("/v1/admin/media/{}/enrichment", Uuid::new_v4()))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND)
        .assert_problem_type("https://beam.justinchung.net/reference/errors/#media-not-found");
    assert_eq!(
        f.client
            .get("/v1/admin/media/not-a-uuid/enrichment")
            .send()
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

/// An entry titled "20" and matched to nothing is identified by its files, on
/// the list and on its own; a viewer is told of neither.
#[tokio::test]
async fn an_unmatched_title_names_the_library_and_path_of_its_file_to_administrators_only() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let id = f.movie("20", None).await;
    f.mark_unmatched(EnrichmentTargetId::Movie(id), 1).await;
    let services = &f.state.services;
    let library = services
        .library_repo
        .create(CreateLibrary {
            name: "Films".to_string(),
            root_path: "/srv/private/films".into(),
            description: None,
        })
        .await
        .unwrap();
    let entry = services
        .movie_repo
        .find_or_create_entry(CreateMovieEntry {
            library_id: library.id,
            movie_id: id,
            edition: None,
        })
        .await
        .unwrap();
    let file = services
        .file_repo
        .create(CreateMediaFile {
            content: Some(MediaFileContent::movie(entry.id)),
            status: FileStatus::Known,
            ..create_media_file(library.id, "/srv/private/films/20/20.1080p.mkv")
        })
        .await
        .unwrap();
    let expected = vec![TitleFile {
        file_id: file.id,
        library_id: library.id,
        library_name: "Films".to_string(),
        path: "20/20.1080p.mkv".to_string(),
    }];
    let paths = [
        "/v1/admin/enrichment?status=unmatched".to_string(),
        format!("/v1/admin/media/{id}/enrichment"),
    ];

    let listed = f.client.get(&paths[0]).send().await;
    assert!(!listed.text().contains("/srv"), "never an absolute path");
    let listed: MediaEnrichmentConnection = listed.json();
    assert_eq!(listed.items[0].files, expected);
    assert_eq!(listed.items[0].file_count, 1);
    let detail: MediaEnrichment = f.client.get(&paths[1]).send().await.json();
    assert_eq!(detail.files, expected);

    let viewer = session(&f.state, false).await;
    let viewer = served_client(f.state.clone()).with_session(&viewer);
    for path in &paths {
        let refused = viewer.get(path).send().await;
        refused.assert_status(StatusCode::FORBIDDEN);
        assert!(!refused.text().contains("20.1080p"), "{path}");
    }
}

#[tokio::test]
async fn candidates_come_from_the_providers_search_best_first() {
    let provider = InMemoryEnrichmentProvider::new(&["tmdb"]).with_movie_search(
        "Heat",
        vec![
            hit("tmdb:1", "Heat Wave", Some(1990)),
            hit("tmdb:949", "Heat", Some(1995)),
        ],
    );
    let f = fixture(provider).await;
    let id = f.movie("Heat", Some(1995)).await;

    let body: Value = f
        .client
        .get(&format!("/v1/admin/media/{id}/match-candidates"))
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    let refs: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["external_ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, vec!["tmdb:949", "tmdb:1"]);
    assert_eq!(body["page_info"]["has_next_page"], false);
}

#[tokio::test]
async fn candidates_say_when_no_provider_can_search_or_the_provider_fails() {
    let none = fixture(InMemoryEnrichmentProvider::new(&[])).await;
    let id = none.movie("Heat", None).await;
    none.client
        .get(&format!("/v1/admin/media/{id}/match-candidates"))
        .send()
        .await
        .assert_status(StatusCode::CONFLICT)
        .assert_problem_type(
            "https://beam.justinchung.net/reference/errors/#provider-not-configured",
        );

    let failing = fixture(
        InMemoryEnrichmentProvider::new(&["tmdb"])
            .with_search_error(|| EnrichmentError::RateLimited { retry_after: None }),
    )
    .await;
    let id = failing.movie("Heat", None).await;
    failing
        .client
        .get(&format!("/v1/admin/media/{id}/match-candidates?query=Heat"))
        .send()
        .await
        .assert_status(StatusCode::BAD_GATEWAY)
        .assert_problem_type(
            "https://beam.justinchung.net/reference/errors/#enrichment-provider-error",
        );
}

#[tokio::test]
async fn fixing_a_match_pins_the_title_as_the_administrators_and_queues_it() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let id = f.movie("Heat", Some(1995)).await;
    let target = EnrichmentTargetId::Movie(id);

    let detail: MediaEnrichment = f
        .client
        .post(&format!("/v1/admin/media/{id}/match"))
        .json(&json!({ "external_ref": "tmdb:949" }))
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED)
        .json();

    assert_eq!(detail.pinned_ref.as_deref(), Some("tmdb:949"));
    assert_eq!(detail.pin_source, Some(crate::models::PinSource::Admin));
    let movie = f
        .state
        .services
        .movie_repo
        .find_by_id(id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(movie.pin_source, Some(PinSource::Admin));
    let row = f.row(target).await;
    assert_eq!(row.status, EnrichmentStatus::Pending);
    assert!(row.force_refresh);

    // Cleared: back to no pin (this fixture's titles have no NFO), queued to
    // be matched afresh.
    f.client
        .delete(&format!("/v1/admin/media/{id}/match"))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let movie = f
        .state
        .services
        .movie_repo
        .find_by_id(id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((movie.pinned_ref, movie.pin_source), (None, None));
    let row = f.row(target).await;
    assert_eq!(row.status, EnrichmentStatus::Pending);
    assert_eq!(row.matched_ref, None);
}

/// `DELETE .../match` on a title no administrator pinned is a no-op: its
/// match is kept and it is not queued. Rematching any title is a refresh
/// with `rematch=true`.
#[tokio::test]
async fn clearing_the_match_of_a_title_no_administrator_pinned_keeps_it() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let id = f.movie("Heat", Some(1995)).await;
    let target = EnrichmentTargetId::Movie(id);
    f.mark_enriched(target, "tmdb:949").await;

    f.client
        .delete(&format!("/v1/admin/media/{id}/match"))
        .send()
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let row = f.row(target).await;
    assert_eq!(row.status, EnrichmentStatus::Enriched, "not queued");
    assert_eq!(row.matched_ref.as_deref(), Some("tmdb:949"), "kept");

    f.client
        .delete(&format!("/v1/admin/media/{}/match", Uuid::new_v4()))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_fix_match_is_refused_for_an_id_that_cannot_be_pinned() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["anilist"])).await;
    let id = f.movie("Heat", None).await;
    let other = f.movie("Other", None).await;
    f.client
        .post(&format!("/v1/admin/media/{other}/match"))
        .json(&json!({ "external_ref": "anilist:5" }))
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED);

    let invalid: Value = f
        .client
        .post(&format!("/v1/admin/media/{id}/match"))
        .json(&json!({ "external_ref": "603" }))
        .send()
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_problem_type(VALIDATION_FAILED)
        .json();
    assert_eq!(invalid["errors"][0]["pointer"], "/external_ref");
    assert_eq!(
        f.client
            .post(&format!("/v1/admin/media/{id}/match"))
            .json(&json!({ "externalRef": "anilist:7" }))
            .send()
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "a body without the id is refused, never read as a clear"
    );

    for (external_ref, code) in [
        ("tmdb:603", "provider-not-configured"),
        ("anilist:5", "external-ref-taken"),
    ] {
        f.client
            .post(&format!("/v1/admin/media/{id}/match"))
            .json(&json!({ "external_ref": external_ref }))
            .send()
            .await
            .assert_status(StatusCode::CONFLICT)
            .assert_problem_type(&format!(
                "https://beam.justinchung.net/reference/errors/#{code}"
            ));
    }
    f.client
        .post(&format!("/v1/admin/media/{}/match", Uuid::new_v4()))
        .json(&json!({ "external_ref": "anilist:6" }))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);

    let movie = f
        .state
        .services
        .movie_repo
        .find_by_id(id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(movie.pinned_ref, None, "no refusal pinned anything");
}

#[tokio::test]
async fn locks_are_replaced_whole_and_a_show_has_no_release_date_to_lock() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let movie = f.movie("Heat", None).await;
    let show = f.show("The Office").await;

    let detail: MediaEnrichment = f
        .client
        .put(&format!("/v1/admin/media/{movie}/enrichment/locks"))
        .json(&json!({ "locked_fields": ["poster", "title", "runtime"] }))
        .send()
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(
        detail.locked_fields,
        vec![
            crate::models::MetadataField::Title,
            crate::models::MetadataField::Runtime,
            crate::models::MetadataField::Poster,
        ]
    );
    let stored = f.row(EnrichmentTargetId::Movie(movie)).await.locked_fields;
    assert!(stored.is_locked(MetadataField::Runtime));
    assert!(!stored.is_locked(MetadataField::Genres));

    let refused: Value = f
        .client
        .put(&format!("/v1/admin/media/{show}/enrichment/locks"))
        .json(&json!({ "locked_fields": ["poster", "release_date"] }))
        .send()
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_problem_type(VALIDATION_FAILED)
        .json();
    assert_eq!(refused["errors"][0]["pointer"], "/locked_fields/1");
    assert!(
        f.row(EnrichmentTargetId::Show(show))
            .await
            .locked_fields
            .is_empty()
    );
    assert_eq!(
        f.client
            .put(&format!("/v1/admin/media/{movie}/enrichment/locks"))
            .json(&json!({ "locked_fields": ["tmdb_id"] }))
            .send()
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "an id is not a lockable field"
    );
}

#[tokio::test]
async fn refreshes_queue_everything_or_one_librarys_titles() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let library = f
        .state
        .services
        .library_repo
        .create(CreateLibrary {
            name: "Films".to_string(),
            root_path: "/films".into(),
            description: None,
        })
        .await
        .unwrap();
    let inside = f.movie("Heat", None).await;
    let outside = f.movie("Alien", None).await;
    f.state
        .services
        .movie_repo
        .ensure_library_association(library.id, inside)
        .await
        .unwrap();
    for id in [inside, outside] {
        f.mark_unmatched(EnrichmentTargetId::Movie(id), 1).await;
    }

    let queued: Value = f
        .client
        .post(&format!("/v1/admin/libraries/{}/refresh", library.id))
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED)
        .json();
    assert_eq!(queued["queued_count"], 1);
    assert_eq!(
        f.row(EnrichmentTargetId::Movie(inside)).await.status,
        EnrichmentStatus::Pending
    );
    assert_eq!(
        f.row(EnrichmentTargetId::Movie(outside)).await.status,
        EnrichmentStatus::Unmatched
    );

    f.client
        .post(&format!("/v1/admin/libraries/{}/refresh", Uuid::new_v4()))
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND)
        .assert_problem_type("https://beam.justinchung.net/reference/errors/#library-not-found");

    let all: Value = f
        .client
        .post("/v1/admin/media/refresh")
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED)
        .json();
    assert_eq!(all["queued_count"], 2);
    assert_eq!(
        f.row(EnrichmentTargetId::Movie(outside)).await.status,
        EnrichmentStatus::Pending
    );
}

/// Every refresh -- of a title, a library, everything -- keeps each match
/// by default and, with `rematch=true`, discards it to be matched afresh
/// (FR-308, issue #185).
#[tokio::test]
async fn every_refresh_keeps_the_match_unless_asked_to_rematch() {
    let f = fixture(InMemoryEnrichmentProvider::new(&["tmdb"])).await;
    let library = f
        .state
        .services
        .library_repo
        .create(CreateLibrary {
            name: "Films".to_string(),
            root_path: "/films".into(),
            description: None,
        })
        .await
        .unwrap();
    let id = f.movie("Heat", Some(1995)).await;
    let target = EnrichmentTargetId::Movie(id);
    f.state
        .services
        .movie_repo
        .ensure_library_association(library.id, id)
        .await
        .unwrap();
    let routes = [
        (
            format!("/v1/admin/media/{id}/refresh"),
            StatusCode::NO_CONTENT,
        ),
        (
            format!("/v1/admin/libraries/{}/refresh", library.id),
            StatusCode::ACCEPTED,
        ),
        ("/v1/admin/media/refresh".to_string(), StatusCode::ACCEPTED),
    ];

    for (route, status) in &routes {
        for (query, rematched) in [
            ("", false),
            ("?rematch=false", false),
            ("?rematch=true", true),
        ] {
            f.mark_enriched(target, "tmdb:949").await;

            f.client
                .post(&format!("{route}{query}"))
                .send()
                .await
                .assert_status(*status);

            let row = f.row(target).await;
            assert_eq!(row.status, EnrichmentStatus::Pending, "{route}{query}");
            assert!(row.force_refresh, "{route}{query}");
            let expected = if rematched { None } else { Some("tmdb:949") };
            assert_eq!(row.matched_ref.as_deref(), expected, "{route}{query}");
        }
        f.client
            .post(&format!("{route}?rematch=maybe"))
            .send()
            .await
            .assert_status(StatusCode::BAD_REQUEST);
    }
}
