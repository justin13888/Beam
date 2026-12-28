//! Each problem is listed while its cause lasts and no longer, to
//! administrators only, and gives nothing away (issue #692).

use std::future::poll_fn;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::Poll;

use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::models::{CreateLibrary, EnrichmentTargetId};
use beam_domain::providers::releases::in_memory::InMemoryReleaseSource;
use beam_domain::services::{RealClock, TestClock};
use kynos::http::StatusCode;
use kynos::test::TestClient;
use semver::Version;
use uuid::Uuid;

use super::*;
use crate::config::ServerConfig;
use crate::models::problems::AdminProblemConnection;
use crate::routes::test_support::{
    WithSession, idle_trickplay, make_app_state_with, make_app_state_with_clock, served_client,
    signed_in_client, state_with,
};
use crate::services::live::Sighting;
use crate::services::release_check::ReleaseCheck;
use crate::services::trickplay::{FreeSpace, TrickplayConfig, TrickplayService};

/// A server with nothing wrong with it.
fn sound(config: &mut ServerConfig) {
    config.cookie_secure = Some(true);
    config.oidc_admin_claim = Some("groups".to_owned());
}

fn sound_state() -> AppState {
    make_app_state_with(sound)
}

async fn codes(state: &AppState) -> Vec<Code> {
    let listed = current(state).await.unwrap();
    listed.into_iter().map(|problem| problem.code).collect()
}

async fn admin_client(state: &AppState) -> TestClient<AppState> {
    let user = CreateUser {
        oidc_issuer: "https://test.example".to_owned(),
        oidc_subject: "admin".to_owned(),
        email: None,
        display_name: "admin".to_owned(),
        avatar_url: None,
        is_admin: true,
    };
    let services = &state.services;
    let session = SessionData {
        user_id: services
            .user_repo
            .create(user)
            .await
            .unwrap()
            .id
            .to_string(),
        ..SessionData::default()
    };
    let token = services.session_store.create(&session, 86_400, 86_400);
    served_client(state.clone()).with_session(&token.await.unwrap())
}

async fn add_library(state: &AppState, name: &str, root: &Path) {
    let library = CreateLibrary {
        name: name.to_owned(),
        root_path: root.to_path_buf(),
        description: None,
    };
    state.services.library_repo.create(library).await.unwrap();
}

#[tokio::test]
async fn a_server_with_nothing_wrong_lists_nothing() {
    assert_eq!(codes(&sound_state()).await, []);
}

#[tokio::test]
async fn cookies_that_are_not_secure_are_worst_where_the_sites_are_https() {
    for (scheme, severity) in [("http", Severity::Caution), ("https", Severity::Critical)] {
        let state = make_app_state_with(|config| {
            sound(config);
            config.server_url = format!("{scheme}://beam.example");
            config.web_url = format!("{scheme}://beam.example");
            config.cookie_secure = Some(false);
        });
        let listed = current(&state).await.unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(
            (listed[0].code, listed[0].severity),
            (Code::CookiesNotSecure, severity)
        );
    }
}

#[tokio::test]
async fn no_admin_claim_is_listed_unset_and_empty() {
    for claim in [None, Some(String::new())] {
        let state = make_app_state_with(|config| {
            sound(config);
            config.oidc_admin_claim = claim;
        });
        assert_eq!(codes(&state).await, [Code::NoAdminClaim]);
    }
}

/// Requests through the served router: what they show is remembered a day.
#[tokio::test]
async fn a_proxy_and_exposed_metrics_are_seen_in_the_requests() {
    let clock = Arc::new(TestClock::new());
    let state = make_app_state_with_clock(
        |config| {
            sound(config);
            config.enable_metrics = true;
        },
        clock.clone(),
    );
    let client = served_client(state.clone());
    let proxy = "172.18.0.2:40000".parse().unwrap();

    client.get("/v1/health").peer(proxy).send().await;
    client.get("/metrics").peer(proxy).send().await;
    assert_eq!(codes(&state).await, [], "nothing was forwarded");

    let forwarded = client.get("/v1/health").peer(proxy);
    forwarded
        .header("x-forwarded-for", "203.0.113.9")
        .send()
        .await;
    assert_eq!(codes(&state).await, [Code::ProxyNotTrusted]);

    let outside = "203.0.113.9:40000".parse().unwrap();
    client.get("/metrics").peer(outside).send().await;
    assert_eq!(
        codes(&state).await,
        [Code::MetricsExposed, Code::ProxyNotTrusted]
    );

    clock.advance(Sighting::REMEMBERED);
    assert_eq!(codes(&state).await, []);
}

#[tokio::test]
async fn a_library_is_listed_while_its_folder_is_missing_or_writable() {
    let state = sound_state();
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("films");
    add_library(&state, "Films", &root).await;
    assert_eq!(codes(&state).await, [Code::LibraryMissing]);

    std::fs::create_dir(&root).unwrap();
    let listed = current(&state).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].code, Code::LibraryWritable);
    assert_eq!(listed[0].subject.as_deref(), Some("Films"));

    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root may write whatever the mode says.
    let still_writable = std::fs::File::create(root.join("probe")).is_ok();
    assert_eq!(codes(&state).await.is_empty(), !still_writable);
}

/// A folder that is there, but not for the user Beam runs as.
#[tokio::test]
async fn a_library_beam_may_not_list_or_look_into_is_missing() {
    let state = sound_state();
    let root = tempfile::tempdir().unwrap();
    add_library(&state, "Films", root.path()).await;
    let set_mode = |mode| {
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o000);
    // Root may read whatever the mode says.
    let is_root = std::fs::read_dir(root.path()).is_ok();
    // Neither, then listing without looking inside, then the reverse.
    for mode in [0o000, 0o444, 0o111] {
        set_mode(mode);
        let is_missing = codes(&state).await == [Code::LibraryMissing];
        assert_eq!(is_missing, !is_root, "{mode:o}");
    }
    set_mode(0o700);
}

/// Folders that never answer share one timeout, however many there are.
#[tokio::test(start_paused = true)]
async fn folders_that_do_not_answer_are_given_up_on_together() {
    static ANSWERED: OnceLock<()> = OnceLock::new();
    let roots = vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
    let mut looks = Box::pin(look_at(roots, |_| {
        ANSWERED.wait();
        Folder::ReadOnly
    }));
    let at_first = poll_fn(|cx| Poll::Ready(looks.as_mut().poll(cx))).await;
    tokio::time::advance(FOLDER_TIMEOUT).await;
    let in_the_end = poll_fn(|cx| Poll::Ready(looks.as_mut().poll(cx))).await;
    // Before anything can fail: the runtime waits for the looks to end.
    ANSWERED.set(()).unwrap();
    assert_eq!(at_first, Poll::Pending);
    assert_eq!(in_the_end, Poll::Ready(vec![Folder::Missing; 3]));
}

#[tokio::test]
async fn metadata_is_listed_while_it_fails() {
    // Asked for, and the running server has no client for it.
    let state = make_app_state_with(|config| {
        sound(config);
        config.tmdb_api_token = Some("tmdb-secret".to_owned());
    });
    let listed = current(&state).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].code, Code::MetadataProviderUnavailable);
    assert_eq!(listed[0].subject.as_deref(), Some("tmdb"));

    let state = sound_state();
    let queue = &state.services.enrichment_repo;
    let title = EnrichmentTargetId::Movie(Uuid::new_v4());
    queue.ensure_pending(title).await.unwrap();
    assert_eq!(codes(&state).await, []);
    let row = queue.find_by_target(title).await.unwrap().unwrap();
    let now = chrono::Utc::now();
    queue
        .mark_failed(row.id, "401 for key tmdb-secret", now)
        .await
        .unwrap();
    assert_eq!(codes(&state).await, [Code::MetadataFailing]);
    queue.request_refresh_all(false).await.unwrap();
    assert_eq!(codes(&state).await, []);
}

/// A disk with as much free as a test says.
#[derive(Debug)]
struct Disk(AtomicU64);

impl FreeSpace for Disk {
    fn available_bytes(&self, _path: &Path) -> std::io::Result<u64> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

#[tokio::test]
async fn low_space_is_listed_while_it_holds_previews_back() {
    let disk = Arc::new(Disk(AtomicU64::new(99)));
    let with_previews = |enabled| {
        let config = TrickplayConfig {
            enabled,
            min_free_bytes: 100,
        };
        let service = Arc::into_inner(idle_trickplay()).unwrap();
        let service: Arc<TrickplayService> = Arc::new(service.with_config(config, disk.clone()));
        let mut services = sound_state().services.clone();
        services.trickplay = service;
        let sound = sound_state();
        AppState::new(sound.config.clone(), services, sound.probe.clone(), None)
    };
    let state = with_previews(true);
    assert_eq!(codes(&state).await, [Code::PreviewSpaceLow]);
    assert_eq!(codes(&with_previews(false)).await, [], "none are wanted");
    disk.0.store(100, Ordering::SeqCst);
    assert_eq!(codes(&state).await, []);
}

#[tokio::test]
async fn a_newer_release_is_listed_with_its_version() {
    let source = Arc::new(InMemoryReleaseSource::default());
    source.publish(&["v3.1.0"]);
    let clock = Arc::new(TestClock::new());
    let running = Version::new(3, 0, 0);
    let check = Arc::new(ReleaseCheck::new(Some(source), clock.clone(), running));
    tokio::spawn({
        let check = check.clone();
        async move { check.run().await }
    });
    while clock.waiter_count() == 0 {
        tokio::task::yield_now().await;
    }
    let state = state_with(|services| services.release_check = check);
    let listed = current(&state).await.unwrap();
    let newest = listed
        .iter()
        .find(|problem| problem.code == Code::NewerRelease);
    assert_eq!(newest.unwrap().subject.as_deref(), Some("3.1.0"));
    assert!(!codes(&sound_state()).await.contains(&Code::NewerRelease));
}

/// Everything wrong at once, through the served router: the worst first, each
/// with a page of its own, and none of what must stay on the server.
#[tokio::test]
async fn the_list_is_ordered_and_gives_nothing_away() {
    let state = make_app_state_with_clock(
        |config| {
            config.server_url = "https://hidden.example".to_owned();
            config.web_url = "https://hidden.example".to_owned();
            config.database_url = "postgres://beam:hidden@db/beam".to_owned();
            config.tmdb_api_token = Some("hidden".to_owned());
            config.oidc_client_secret = Some("hidden".to_owned());
        },
        Arc::new(RealClock),
    );
    let folder = tempfile::Builder::new().prefix("hidden").tempdir().unwrap();
    add_library(&state, "Films", folder.path()).await;
    add_library(&state, "Shows", &folder.path().join("gone")).await;

    let response = admin_client(&state)
        .await
        .get("/v1/admin/problems")
        .send()
        .await;
    response.assert_status(StatusCode::OK);
    let body = response.text();
    assert!(!body.contains("hidden"), "{body}");
    let listed: AdminProblemConnection = serde_json::from_str(body).unwrap();
    assert!(listed.items.is_sorted_by_key(|problem| problem.severity));
    let found: Vec<_> = listed.items.iter().map(|problem| problem.code).collect();
    assert_eq!(
        found,
        [
            Code::CookiesNotSecure,
            Code::NoAdminClaim,
            Code::LibraryMissing,
            Code::MetadataProviderUnavailable,
            Code::LibraryWritable,
        ]
    );
}

#[tokio::test]
async fn only_administrators_read_the_list() {
    let state = sound_state();
    let signed_out = served_client(state.clone());
    let response = signed_out.get("/v1/admin/problems").send().await;
    response.assert_status(StatusCode::UNAUTHORIZED);
    let user = signed_in_client(state).await;
    let status = user.get("/v1/admin/problems").send().await.status();
    assert!(status.is_client_error(), "{status}");
}

/// Every problem links to a section that exists, so a new one cannot be added
/// without saying how to fix it.
#[test]
fn every_problem_has_its_section_on_the_help_page() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../beam-docs/src/content/docs/operate/problems.mdx");
    let page = std::fs::read_to_string(page).unwrap();
    for code in [
        Code::CookiesNotSecure,
        Code::ProxyNotTrusted,
        Code::NoAdminClaim,
        Code::MetricsExposed,
        Code::LibraryMissing,
        Code::LibraryWritable,
        Code::MetadataProviderUnavailable,
        Code::MetadataFailing,
        Code::PreviewSpaceLow,
        Code::NewerRelease,
    ] {
        let heading = help_section(code).replace('-', " ");
        let found = page.lines().any(|line| {
            line.strip_prefix("## ")
                .is_some_and(|title| title.to_lowercase() == heading)
        });
        assert!(found, "no section {heading:?}");
    }
}
