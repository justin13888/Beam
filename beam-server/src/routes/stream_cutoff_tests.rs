//! What changes for a response already being sent: it stops when its caller's
//! access ends (issue #692), and it is held to the upload limits (issue #691).
//! The delivery routes' real bodies, read a frame at a time so that either can
//! change between two of them.

use std::future::Future as _;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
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
use kynos::http::forwarded::{ProxyHeader, TrustedProxies};
use kynos::http::{Request, StatusCode, header};
use kynos::prelude::*;
use kynos::router::service::Service;
use tempfile::TempDir;
use uuid::Uuid;

use super::{download_file, grant_file, stream_file};
use crate::routes::test_support::{WithSession, access_over, idle_services};
use crate::services::bandwidth::UploadConfig;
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
        Self::configured(clock, sessions, UploadConfig::default()).await
    }

    async fn configured(
        clock: Arc<TestClock>,
        sessions: Arc<dyn SessionStore>,
        upload: UploadConfig,
    ) -> Self {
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
                upload,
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
            .trusted_proxies(TrustedProxies::hops(ProxyHeader::XForwarded, 1))
            .build(self.state.clone())
            .expect("the delivery router describes itself")
    }

    async fn fetch(&self, target: &str, session: Option<&str>) -> Fetch {
        self.fetch_with(target, session, &[]).await
    }

    async fn fetch_with(
        &self,
        target: &str,
        session: Option<&str>,
        headers: &[(&'static str, &str)],
    ) -> Fetch {
        let mut request = Request::new(Body::empty());
        *request.uri_mut() = target.parse().expect("a request target");
        if let Some(token) = session {
            let cookie = format!("beam_session={token}").parse().unwrap();
            request.headers_mut().insert(header::COOKIE, cookie);
        }
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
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

    /// Takes one more frame, unless the upload limits hold it back: then
    /// something sleeps on `clock` until it may go, and the answer is `false`.
    async fn next_unless_held(&mut self, clock: &TestClock) -> bool {
        loop {
            let mut next = std::pin::pin!(self.next());
            let polled = std::future::poll_fn(|context| Poll::Ready(next.as_mut().poll(context)));
            if let Poll::Ready(is_frame) = polled.await {
                assert!(is_frame, "the response ended");
                return true;
            }
            if clock.waiter_count() > 0 {
                return false;
            }
            // The file is being read, on another thread.
            tokio::task::yield_now().await;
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

/// The slowest limit there is: a 64 KiB piece a little more than each second.
fn slowest() -> UploadConfig {
    UploadConfig {
        limit_kbps: Some(500),
        exempt_networks: vec!["192.168.1.0/24".to_owned()],
        ..UploadConfig::default()
    }
}

async fn limited() -> Fixture {
    let clock = Arc::new(TestClock::starting_at(chrono::Utc::now()));
    let sessions = Arc::new(InMemorySessionStore::new(clock.clone()));
    Fixture::configured(clock, sessions, slowest()).await
}

/// On both endpoints, and counted by the metrics that say how long.
#[tokio::test]
async fn a_running_stream_is_held_to_a_limit_set_since() {
    let recorder = metrics_util::debugging::DebuggingRecorder::new();
    let snapshotter = recorder.snapshotter();
    let _recording = metrics::set_default_local_recorder(&recorder);
    for endpoint in ["stream", "download"] {
        let fixture = Fixture::new().await;
        let (_, token) = fixture.sign_in("watching").await;
        let mut stream = fixture.start(endpoint, &token).await;
        assert!(stream.next().await);

        let limits = slowest().limits().unwrap();
        let store = fixture.state.services.upload_limits.as_ref();
        let uploads = &fixture.state.live.uploads;
        uploads.change(store, Some(limits)).await.unwrap();

        let clock = &fixture.clock;
        assert!(stream.next_unless_held(clock).await, "a rested limit");
        let received = stream.received;
        assert!(!stream.next_unless_held(clock).await, "{endpoint}");
        clock.advance(Duration::from_secs(2));
        assert!(stream.next_unless_held(clock).await, "{endpoint}");

        let recorded = crate::routes::test_support::Recorded::of(&snapshotter);
        let labels = [("endpoint", endpoint)];
        let bytes = recorded.counter("beam_upload_limited_bytes_total", &labels);
        assert_eq!(bytes, Some(2 * (stream.received - received) as u64));
        let waits = recorded.histogram("beam_upload_wait_seconds", &labels);
        assert_eq!(waits, Some(vec![0.0, 2.0]));
        let limit = recorded.gauge("beam_upload_limit_bytes_per_second", &[("scope", "server")]);
        assert_eq!(limit, Some(62_500.0));
    }
}

/// Access that ends while a stream waits for its turn ends the stream.
#[tokio::test]
async fn a_stream_waiting_for_its_turn_is_checked_again_after_it() {
    let fixture = limited().await;
    let (_, token) = fixture.sign_in("watching").await;
    let mut stream = fixture.start("stream", &token).await;
    assert!(!stream.next_unless_held(&fixture.clock).await);

    fixture.sessions.delete(&token).await.unwrap();
    fixture.clock.advance(RECHECK_INTERVAL);

    stream.assert_cut_off("session revoked while waiting").await;
}

/// A device at home is not held back, and nothing that came through a tunnel
/// is taken for one: the tunnel's near end has a home address.
#[tokio::test]
async fn only_a_device_at_home_is_exempt_from_the_limit() {
    let home = ("x-forwarded-for", "192.168.1.20");
    for (headers, is_exempt) in [
        (vec![home], true),
        (vec![("x-forwarded-for", "203.0.113.9")], false),
        (
            vec![("x-forwarded-for", "203.0.113.9, 192.168.1.20")],
            false,
        ),
        (vec![home, ("cf-connecting-ip", "203.0.113.9")], false),
        (vec![home, ("tailscale-funnel-request", "?1")], false),
        (vec![home, ("forwarded", "for=203.0.113.9")], false),
        (vec![home, ("x-real-ip", "203.0.113.9")], false),
        (vec![], false),
    ] {
        let fixture = limited().await;
        let (_, token) = fixture.sign_in("watching").await;
        let target = format!("/v1/files/{}/stream", fixture.file_id);
        let mut stream = fixture.fetch_with(&target, Some(&token), &headers).await;
        assert!(stream.next().await);
        let is_sent = stream.next_unless_held(&fixture.clock).await;
        assert_eq!(is_sent, is_exempt, "{headers:?}");
    }
}
