//! A response already being sent stops when its caller's access ends (issue
//! #692): the delivery routes' real bodies, read a frame at a time so access
//! can end between two of them.

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use beam_auth::utils::{
    models::CreateUser,
    repository::{UserRepository, in_memory::InMemoryUserRepository},
    session_store::{
        SessionData, SessionStore,
        in_memory::{FailingSessionStore, InMemorySessionStore, SessionStoreOperation},
    },
};
use beam_domain::models::access::{AccessPolicy, LibraryAccess};
use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
use beam_domain::repositories::movie::in_memory::InMemoryMovieRepository;
use beam_domain::repositories::show::in_memory::InMemoryShowRepository;
use beam_domain::services::TestClock;
use http_body::Body as _;
use kynos::http::body::Body;
use kynos::http::{Request, StatusCode, header};
use kynos::prelude::*;
use kynos::router::service::Service;
use tempfile::TempDir;
use uuid::Uuid;

use super::{download_file, grant_file, stream_file};
use crate::routes::test_support::{WithSession, access_over, idle_services};
use crate::services::library::{InMemoryPathValidator, LocalLibraryService};
use crate::services::library::{LibraryService, LibraryServiceDependencies};
use crate::services::stream_access::{RECHECK_INTERVAL, UNCONFIRMED_LIMIT};
use crate::state::{AppServices, AppState};

/// Longer than any number of spans a body may read ahead.
const LENGTH: usize = 2 * 1024 * 1024;
/// How long a fixture's sessions last.
const SESSION_SECS: u64 = 3600;

struct Fixture {
    _dir: TempDir,
    clock: Arc<TestClock>,
    users: Arc<InMemoryUserRepository>,
    sessions: Arc<dyn SessionStore>,
    file_id: Uuid,
    state: AppState,
}

impl Fixture {
    async fn new() -> Self {
        let clock = Arc::new(TestClock::starting_at(chrono::Utc::now()));
        let sessions = Arc::new(InMemorySessionStore::new(clock.clone()));
        Self::over(clock, sessions).await
    }

    async fn over(clock: Arc<TestClock>, sessions: Arc<dyn SessionStore>) -> Self {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("film.mkv");
        std::fs::write(&path, vec![7u8; LENGTH]).unwrap();

        let library_repo = Arc::new(
            beam_domain::repositories::library::in_memory::InMemoryLibraryRepository::default(),
        );
        let library = beam_domain::repositories::LibraryRepository::create(
            library_repo.as_ref(),
            beam_domain::models::CreateLibrary {
                name: "Films".to_owned(),
                description: None,
                root_path: dir.path().to_owned(),
            },
        )
        .await
        .unwrap();
        let files = Arc::new(InMemoryFileRepository::default());
        let file = beam_domain::test_utils::media_file(library.id, path);
        let file_id = file.id;
        files.files.lock().unwrap().insert(file_id, file);

        let users = Arc::new(InMemoryUserRepository::default());
        let idle = idle_services();
        let services = AppServices {
            library: Arc::new(LocalLibraryService::new(LibraryServiceDependencies {
                library_repo: library_repo.clone(),
                file_repo: files.clone(),
                video_dir: dir.path().to_owned(),
                data_dir: PathBuf::from("/beam-data"),
                notification_service: idle.notification.clone(),
                index_service: Arc::new(beam_index::services::index::MockIndexService::new()),
                path_validator: Arc::new(InMemoryPathValidator::success(dir.path().to_owned())),
                watch_hook: Arc::new(beam_index::runtime::LibraryWatches::new(None)),
            })) as Arc<dyn LibraryService>,
            access: access_over(
                Arc::new(InMemoryMovieRepository::with_files(files.clone())),
                Arc::new(InMemoryShowRepository::with_files(files.clone())),
                files.clone(),
            ),
            library_repo,
            file_repo: files,
            user_repo: users.clone(),
            session_store: sessions.clone(),
            ..idle
        };
        let state = AppState::with_clock(
            crate::config::ServerConfig {
                cookie_secure: Some(false),
                ..Default::default()
            },
            services,
            Arc::new(crate::services::health::InMemoryDependencyProbe::healthy()),
            clock.clone(),
            None,
        );
        Self {
            _dir: dir,
            clock,
            users,
            sessions,
            file_id,
            state,
        }
    }

    /// Signs somebody in: their user id, and the session's cookie value.
    async fn sign_in(&self, subject: &str) -> (Uuid, String) {
        let user = self
            .users
            .create(CreateUser {
                oidc_issuer: "https://test.example".to_owned(),
                oidc_subject: subject.to_owned(),
                email: None,
                display_name: subject.to_owned(),
                avatar_url: None,
                is_admin: false,
            })
            .await
            .unwrap();
        let session = SessionData {
            user_id: user.id.to_string(),
            name: "Firefox on Linux".to_owned(),
            ..SessionData::default()
        };
        let token = self
            .sessions
            .create(&session, SESSION_SECS, SESSION_SECS)
            .await
            .unwrap();
        (user.id, token)
    }

    fn service(&self) -> Service<AppState> {
        Router::new()
            .nest(
                "/v1",
                Router::new().mount(kynos::routes![stream_file, download_file, grant_file]),
            )
            .build(self.state.clone())
            .expect("the delivery router describes itself")
    }

    async fn fetch(&self, target: &str, session: Option<&str>) -> Fetch {
        let mut request = Request::new(Body::empty());
        *request.uri_mut() = target.parse().expect("a request target");
        if let Some(token) = session {
            let cookie = format!("beam_session={token}").parse().unwrap();
            request.headers_mut().insert(header::COOKIE, cookie);
        }
        let response = self.service().call(request).await;
        Fetch {
            status: response.status(),
            body: response.into_body(),
            received: 0,
        }
    }

    /// Starts fetching the file through `endpoint`, and takes the first of it.
    async fn start(&self, endpoint: &str, token: &str) -> Fetch {
        let target = format!("/v1/files/{}/{endpoint}", self.file_id);
        let mut fetch = self.fetch(&target, Some(token)).await;
        assert_eq!(fetch.status, StatusCode::OK);
        assert!(fetch.next().await, "the film starts");
        fetch
    }
}

/// A response being read.
struct Fetch {
    status: StatusCode,
    body: Body,
    received: usize,
}

impl Fetch {
    /// Takes one more frame. `false` when there is none, for either reason.
    async fn next(&mut self) -> bool {
        let frame = std::future::poll_fn(|context| Pin::new(&mut self.body).poll_frame(context));
        match frame.await {
            Some(Ok(frame)) => {
                self.received += frame.into_data().map_or(0, |data| data.len());
                true
            }
            Some(Err(_)) | None => false,
        }
    }

    /// Reads until there is no more, and answers whether the whole file came.
    async fn finish(mut self) -> bool {
        while self.next().await {}
        self.received == LENGTH
    }

    /// Asserts that not one more byte is sent.
    async fn assert_cut_off(mut self, why: &str) {
        assert!(!self.next().await, "{why}: the stream went on");
        assert!(self.received < LENGTH, "{why}");
    }
}

/// Every way access ends, on both endpoints. The other user's stream of the
/// same file is read to its end each time.
#[tokio::test]
async fn a_running_stream_stops_when_access_ends() {
    enum Cause {
        Revoked,
        Expired,
        Disabled,
        TitleHidden,
    }
    for endpoint in ["stream", "download"] {
        for (cause, why) in [
            (Cause::Revoked, "session revoked"),
            (Cause::Expired, "session expired"),
            (Cause::Disabled, "user disabled"),
            (Cause::TitleHidden, "title hidden"),
        ] {
            let fixture = Fixture::new().await;
            let (user_id, token) = fixture.sign_in("watching").await;
            let stream = fixture.start(endpoint, &token).await;
            match cause {
                Cause::Revoked => fixture.sessions.delete(&token).await.unwrap(),
                Cause::Expired => fixture.clock.advance(Duration::from_secs(SESSION_SECS)),
                Cause::Disabled => {
                    fixture.users.set_disabled(user_id, true).await.unwrap();
                }
                Cause::TitleHidden => {
                    let nothing = AccessPolicy {
                        libraries: LibraryAccess::Only(Default::default()),
                        ..AccessPolicy::unrestricted()
                    };
                    let access = &fixture.state.services.access;
                    access.replace(user_id, &nothing).await.unwrap();
                }
            }
            let (_, other) = fixture.sign_in("somebody-else").await;
            let unaffected = fixture.start(endpoint, &other).await;

            fixture.clock.advance(RECHECK_INTERVAL);
            stream.assert_cut_off(&format!("{endpoint}, {why}")).await;
            assert!(unaffected.finish().await, "{endpoint}, {why}");
        }
    }
}

/// A stream nobody ended is read to its end however long it takes.
#[tokio::test]
async fn a_stream_that_is_still_allowed_runs_to_its_end() {
    let fixture = Fixture::new().await;
    let (_, token) = fixture.sign_in("watching").await;
    let mut stream = fixture.start("stream", &token).await;
    fixture.clock.advance(RECHECK_INTERVAL);
    assert!(stream.next().await);
    fixture.clock.advance(RECHECK_INTERVAL);
    assert!(stream.finish().await);
}

/// A media grant is no way round it: what a receiver fetches with one stops
/// with the session that asked for it.
#[tokio::test]
async fn a_stream_fetched_by_a_grant_stops_with_its_session() {
    let fixture = Fixture::new().await;
    let (_, token) = fixture.sign_in("casting").await;
    let grant: super::MediaGrantUrls = kynos::test::TestClient::new(fixture.service())
        .with_session(&token)
        .post(&format!("/v1/files/{}/grant", fixture.file_id))
        .send()
        .await
        .json();
    let mut stream = fixture.fetch(&grant.stream_url, None).await;
    assert_eq!(stream.status, StatusCode::OK);
    assert!(stream.next().await);

    fixture.sessions.delete(&token).await.unwrap();
    fixture.clock.advance(RECHECK_INTERVAL);

    stream.assert_cut_off("grant").await;
}

/// A database that is briefly away does not cut a film off; one that stays
/// away does not keep a stream running unchecked.
#[tokio::test]
async fn a_stream_that_cannot_be_checked_runs_on_for_a_minute() {
    let clock = Arc::new(TestClock::starting_at(chrono::Utc::now()));
    let store = FailingSessionStore::new(
        InMemorySessionStore::new(clock.clone()),
        SessionStoreOperation::GetById,
    );
    let fixture = Fixture::over(clock, Arc::new(store)).await;
    let (_, token) = fixture.sign_in("watching").await;
    let mut stream = fixture.start("stream", &token).await;

    fixture
        .clock
        .advance(UNCONFIRMED_LIMIT - Duration::from_secs(1));
    assert!(stream.next().await, "within the allowance");

    fixture.clock.advance(RECHECK_INTERVAL);
    stream.assert_cut_off("unchecked for too long").await;
}

/// An administrator's stop breaks the response off at once, and the player
/// that asks again is told why. The same person may still play on another
/// session, and somebody else the same file.
#[tokio::test]
async fn a_stopped_stream_ends_and_is_refused_a_restart() {
    let fixture = Fixture::new().await;
    let (user_id, token) = fixture.sign_in("watching").await;
    let (_, other) = fixture.sign_in("somebody-else").await;
    let stream = fixture.start("stream", &token).await;
    let unaffected = fixture.start("stream", &other).await;

    let streams = &fixture.state.live.streams;
    let running = streams
        .list()
        .into_iter()
        .find(|stream| stream.viewer.user_id == user_id)
        .expect("the stream is listed");
    assert_eq!(running.viewer.device, "Firefox on Linux");
    streams.stop(running.id).expect("it was running");

    stream.assert_cut_off("stopped").await;
    assert!(unaffected.finish().await);
    let player = kynos::test::TestClient::new(fixture.service()).with_session(&token);
    let file = format!("/v1/files/{}", fixture.file_id);
    for again in [
        player.get(&format!("{file}/stream")),
        player.get(&format!("{file}/download")),
        player.post(&format!("{file}/grant")),
    ] {
        again.send().await.assert_problem(
            StatusCode::CONFLICT,
            "https://beam.justinchung.net/reference/errors/#stream-stopped",
        );
    }
}
