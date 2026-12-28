//! Subcutaneous tests for `/v1/files/{file_id}/stream` and
//! `/v1/files/{file_id}/download`.
//!
//! Both endpoints are driven through Kynos's in-process `TestClient` over a
//! real router: real handlers, real `Served`/`ByteSource` range engine, real
//! files in a `TempDir`, and fakes only below the trait line. No Postgres, no
//! Docker, no listener.
//!
//! There is deliberately no test of a range *parser* here. Beam no longer has
//! one -- `stream.rs` serves ranges through Kynos's `Served<S, M>` over
//! [`FileByteSource`](crate::routes::stream::FileByteSource) -- and a suite
//! that re-derived RFC 9110's parsing rules would be testing a dependency
//! rather than Beam. What Beam owns is the byte source: that the octets a 206
//! encloses are the octets of the file it named. So the range cases below are
//! end-to-end, and `assert_part` checks the status, the `Content-Range` and the
//! body length together -- either half alone passes while the response is
//! wrong.

use std::path::PathBuf;
use std::sync::Arc;

use beam_auth::utils::{
    models::CreateUser,
    repository::{UserRepository, in_memory::InMemoryUserRepository},
    session_store::{SessionData, SessionStore, in_memory::InMemorySessionStore},
};
use kynos::http::StatusCode;
use kynos::prelude::*;
use kynos::test::TestClient;
use tempfile::TempDir;

use crate::routes::stream::{
    MediaGrantUrls, download_file, grant_file, head_download_file, head_stream_file, stream_file,
};
use crate::routes::test_support::WithSession;
use crate::services::library::{LibraryError, LibraryService, LocatedFile};
use crate::state::{AppServices, AppState};

// ─── Constants ────────────────────────────────────────────────────────────

const TEST_FILE_ID: &str = "11111111-1111-1111-1111-111111111111";

// ─── Stub service implementations ─────────────────────────────────────────

/// Stub library service backed by a fixed list of files.
///
/// Only `get_file_by_id` is exercised by the stream routes; all other methods
/// are left `unimplemented!`.
#[derive(Debug, Clone)]
struct StubLibraryService {
    files: Vec<LocatedFile>,
    /// Every lookup fails as an unreachable database would (NFR-205).
    outage: bool,
}

impl StubLibraryService {
    fn new(files: Vec<LocatedFile>) -> Self {
        Self {
            files,
            outage: false,
        }
    }
}

#[async_trait::async_trait]
impl LibraryService for StubLibraryService {
    async fn get_libraries(&self) -> Result<Vec<crate::models::Library>, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn get_library_by_id(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<Option<crate::models::Library>, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn get_library_files(
        &self,
        _library_id: uuid::Uuid,
        _after: Option<(String, uuid::Uuid)>,
        _first: std::num::NonZeroU32,
    ) -> Result<crate::services::library::LibraryFilePage, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn create_library(
        &self,
        _name: String,
        _root_path: String,
    ) -> Result<crate::models::Library, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn declare_library(
        &self,
        _name: String,
        _root_path: String,
    ) -> Result<crate::services::library::LibraryDeclared, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn start_scan(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<crate::models::ScanJob, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn get_scan(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<Option<crate::models::ScanJob>, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn delete_library(&self, _library_id: uuid::Uuid) -> Result<bool, LibraryError> {
        unimplemented!("not called in stream route tests")
    }
    async fn get_file_by_id(
        &self,
        file_id: uuid::Uuid,
    ) -> Result<Option<LocatedFile>, LibraryError> {
        if self.outage {
            return Err(LibraryError::Db(crate::routes::test_support::outage()));
        }
        Ok(self.files.iter().find(|f| f.id == file_id).cloned())
    }
}

// ─── Test fixture ─────────────────────────────────────────────────────────

struct TestFixture {
    state: AppState,
    session_store: Arc<InMemorySessionStore>,
    user_repo: Arc<InMemoryUserRepository>,
}

fn make_test_state(files: Vec<LocatedFile>) -> TestFixture {
    make_test_state_over(StubLibraryService::new(files))
}

fn make_test_state_over(library: StubLibraryService) -> TestFixture {
    make_test_state_on(library, Arc::new(beam_domain::services::RealClock))
}

/// [`make_test_state_over`] on `clock`, which every grant's expiry is read
/// against.
fn make_test_state_on(
    library: StubLibraryService,
    clock: Arc<dyn beam_domain::services::Clock>,
) -> TestFixture {
    let session_store = Arc::new(InMemorySessionStore::default());
    let user_repo = Arc::new(InMemoryUserRepository::default());
    let state = make_state(library, clock, user_repo.clone(), session_store.clone());

    TestFixture {
        state,
        session_store,
        user_repo,
    }
}

/// The state every fixture serves: `library`'s files, read on `clock`, for
/// the users `user_repo` holds.
fn make_state(
    library: StubLibraryService,
    clock: Arc<dyn beam_domain::services::Clock>,
    user_repo: Arc<dyn UserRepository>,
    session_store: Arc<dyn SessionStore>,
) -> AppState {
    let services = AppServices {
        library: Arc::new(library),
        user_repo,
        session_store,
        ..crate::routes::test_support::idle_services()
    };

    let config = crate::config::ServerConfig {
        video_dir: PathBuf::from("/tmp"),
        data_dir: PathBuf::from("/tmp"),
        database_url: "postgres://unused:unused@localhost/unused".to_string(),
        watch_enabled: false,
        anilist_enabled: false,
        cookie_secure: Some(false),
        ..Default::default()
    };

    AppState::with_clock(
        config,
        services,
        Arc::new(crate::services::health::InMemoryDependencyProbe::healthy()),
        clock,
        None,
    )
}

/// Seeds a user + session directly (bypassing the OIDC login flow, which
/// isn't under test here) and returns the `beam_session` cookie value.
async fn seed_session_token(fixture: &TestFixture) -> String {
    let user = fixture
        .user_repo
        .create(CreateUser {
            oidc_issuer: "https://test.example".to_string(),
            oidc_subject: "subj-1".to_string(),
            email: Some("test@example.com".to_string()),
            display_name: "Test User".to_string(),
            avatar_url: None,
            is_admin: false,
        })
        .await
        .expect("seed user should succeed");

    fixture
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
        .expect("seed session should succeed")
}

/// [`build_client`], presenting a session [`seed_session_token`] seeds.
async fn signed_in_client(fixture: &TestFixture) -> TestClient<AppState> {
    let token = seed_session_token(fixture).await;
    build_client(fixture).with_session(&token)
}

/// The four delivery operations and the grant that opens them, alone, so
/// nothing else can answer.
fn build_client(fixture: &TestFixture) -> TestClient<AppState> {
    build_client_over(&fixture.state)
}

/// [`build_client`] over a state no [`TestFixture`] holds.
fn build_client_over(state: &AppState) -> TestClient<AppState> {
    let service = Router::new()
        .nest(
            "/v1",
            Router::new().mount(kynos::routes![
                stream_file,
                head_stream_file,
                download_file,
                head_download_file,
                grant_file,
            ]),
        )
        .build(state.clone())
        .expect("the delivery router describes itself");

    TestClient::new(service)
}

/// Constructs a minimal `LocatedFile` fixture for a given `(id, path)` pair,
/// in a library rooted at the folder the file is in.
fn make_located_file(id: &str, path: &str) -> LocatedFile {
    let path = PathBuf::from(path);
    let root = path
        .parent()
        .expect("fixture paths have a folder")
        .to_owned();
    make_located_file_in(id, root, path)
}

/// A `LocatedFile` fixture at `path` in the library rooted at `root`.
fn make_located_file_in(id: &str, root: PathBuf, path: PathBuf) -> LocatedFile {
    LocatedFile {
        id: uuid::Uuid::parse_str(id).expect("fixture ids are UUIDs"),
        path,
        library_root: root,
        mime_type: Some("video/mp4".to_string()),
    }
}

/// A fixture over one temp file of `contents`, ready to serve.
///
/// The directory is held rather than named: it is what keeps the file the
/// handler reads on disk for the life of the test.
struct ServedFile {
    _dir: TempDir,
    /// Signed in: every request presents the fixture's session.
    client: TestClient<AppState>,
}

async fn serve(name: &str, contents: &[u8]) -> ServedFile {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, contents).unwrap();

    let fixture = make_test_state(vec![make_located_file(
        TEST_FILE_ID,
        path.to_str().unwrap(),
    )]);
    let client = signed_in_client(&fixture).await;

    ServedFile { _dir: dir, client }
}

const STREAM: &str = "/v1/files/11111111-1111-1111-1111-111111111111/stream";
const DOWNLOAD: &str = "/v1/files/11111111-1111-1111-1111-111111111111/download";

// ─── GET /v1/files/{file_id}/stream ────────────────────────────────────────

/// The handler must serve the source file's bytes directly -- no transcoding,
/// no remuxing, no cache copy -- and must reflect the file's actual mime type
/// in the response, not a hardcoded "video/mp4".
#[tokio::test]
async fn stream_file_serves_the_source_bytes_as_indexed() {
    let source_bytes = b"REAL SOURCE FILE BYTES, SERVED AS-IS";

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("video.mkv");
    std::fs::write(&path, source_bytes).unwrap();

    let mut file = make_located_file(TEST_FILE_ID, path.to_str().unwrap());
    file.mime_type = Some("video/x-matroska".to_string());
    let fixture = make_test_state(vec![file]);
    let client = signed_in_client(&fixture).await;

    let response = client.get(STREAM).send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.header("content-type"),
        Some("video/x-matroska"),
        "Content-Type must reflect the file's actual mime type, not an assumed video/mp4"
    );
    assert!(
        response.header("content-disposition").is_none(),
        "stream endpoint must not set Content-Disposition (renders inline)"
    );
    assert_eq!(
        response.bytes().as_ref(),
        &source_bytes[..],
        "response body must be the untouched source file bytes"
    );
}

/// When the file has no known mime type, fall back to a generic binary
/// content type rather than assuming a container format.
#[tokio::test]
async fn stream_file_falls_back_to_octet_stream_without_a_mime_type() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("video.unknown");
    std::fs::write(&path, b"DATA").unwrap();

    let mut file = make_located_file(TEST_FILE_ID, path.to_str().unwrap());
    file.mime_type = None;
    let fixture = make_test_state(vec![file]);
    let client = signed_in_client(&fixture).await;

    let response = client.get(STREAM).send().await;

    assert_eq!(
        response.header("content-type"),
        Some("application/octet-stream")
    );
}

/// When the file is in the library but the source path does not exist on disk,
/// the handler must return 404.
#[tokio::test]
async fn stream_file_missing_from_disk_is_404() {
    let fixture = make_test_state(vec![make_located_file(
        TEST_FILE_ID,
        "/tmp/__nonexistent_source_video_xyz_beam_test__.mkv",
    )]);
    let client = signed_in_client(&fixture).await;

    client
        .get(STREAM)
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

/// A video replaced by a symbolic link since it was indexed is not followed
/// (FR-212): the link's target -- any file the server can read -- is never
/// served, whatever it holds.
#[cfg(unix)]
#[tokio::test]
async fn a_video_replaced_by_a_link_is_not_followed() {
    let dir = TempDir::new().unwrap();
    let outside = dir.path().join("secrets.env");
    std::fs::write(&outside, b"DATABASE_URL=postgres://secret").unwrap();
    let path = dir.path().join("video.mkv");
    std::os::unix::fs::symlink(&outside, &path).unwrap();

    let fixture = make_test_state(vec![make_located_file(
        TEST_FILE_ID,
        path.to_str().unwrap(),
    )]);
    let client = signed_in_client(&fixture).await;

    for url in [STREAM, DOWNLOAD] {
        client.get(url).send().await.assert_problem(
            StatusCode::NOT_FOUND,
            "https://beam.justinchung.net/reference/errors/#source-file-missing",
        );
    }
}

/// A folder above the video swapped for a link to a folder outside the
/// library, holding a file of the video's name, is not followed either
/// (FR-212): no link beneath the library root is, at any level.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_above_a_video_replaced_by_a_link_is_not_followed() {
    let outside = TempDir::new().unwrap();
    std::fs::write(outside.path().join("video.mkv"), b"OUTSIDE SECRET").unwrap();
    let root = TempDir::new().unwrap();
    std::fs::create_dir(root.path().join("Film")).unwrap();
    let path = root.path().join("Film/video.mkv");
    std::fs::write(&path, b"indexed video").unwrap();

    let fixture = make_test_state(vec![make_located_file_in(
        TEST_FILE_ID,
        root.path().to_owned(),
        path,
    )]);
    let client = signed_in_client(&fixture).await;
    // Served while the folder is a folder: the file is reached through it.
    let response = client.get(STREAM).send().await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.bytes().as_ref(), b"indexed video");

    std::fs::remove_dir_all(root.path().join("Film")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("Film")).unwrap();

    for url in [STREAM, DOWNLOAD] {
        client.get(url).send().await.assert_problem(
            StatusCode::NOT_FOUND,
            "https://beam.justinchung.net/reference/errors/#source-file-missing",
        );
    }
}

/// When the file ID is not present in the library service, return 404.
#[tokio::test]
async fn stream_file_unknown_to_the_library_is_404() {
    let fixture = make_test_state(vec![]); // empty library
    let client = signed_in_client(&fixture).await;

    client
        .get(STREAM)
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

/// A `{file_id}` that is not a UUID is the caller's mistake, so it must be a
/// 400 rather than the 500 the delivery path used to answer with.
///
/// `locate_file` caught every `LibraryError` from the lookup as an internal
/// fault, so a typo in a URL was reported as a server failure -- retryable to
/// a client that reads the status, and noise in the logs to an operator
/// (issue #123). It also has to stay distinct from the 404 the two tests
/// above cover: "you asked for something malformed" and "no such file" lead a
/// client somewhere different.
#[tokio::test]
async fn stream_file_with_a_malformed_id_is_400_not_500() {
    let fixture = make_test_state(vec![]);
    let client = signed_in_client(&fixture).await;

    client
        .get("/v1/files/not-a-uuid/stream")
        .send()
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}

/// The same for the download route, which shares `locate_file`.
#[tokio::test]
async fn download_file_with_a_malformed_id_is_400_not_500() {
    let fixture = make_test_state(vec![]);
    let client = signed_in_client(&fixture).await;

    client
        .get("/v1/files/not-a-uuid/download")
        .send()
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}

/// No session cookie at all must return 401.
#[tokio::test]
async fn stream_file_without_a_session_cookie_is_401() {
    let fixture = make_test_state(vec![]);
    let client = build_client(&fixture);

    assert_eq!(
        client.get(STREAM).send().await.status(),
        StatusCode::UNAUTHORIZED
    );
}

/// A cookie value that doesn't match any known session must return 401.
#[tokio::test]
async fn stream_file_with_an_unknown_session_cookie_is_401() {
    let fixture = make_test_state(vec![]);
    let client = build_client(&fixture);

    let response = client
        .get(STREAM)
        .cookie("beam_session", "not-a-real-session")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

// ─── POST /v1/files/{file_id}/grant (ADR-0022) ────────────────────────────

const GRANT: &str = "/v1/files/11111111-1111-1111-1111-111111111111/grant";
const OTHER_FILE_ID: &str = "22222222-2222-2222-2222-222222222222";

/// Two files on disk in one temp folder, served on `clock`: the one
/// [`TEST_FILE_ID`] names and another, so a grant can be presented for the
/// wrong one.
struct GrantFixture {
    _dir: TempDir,
    fixture: TestFixture,
    /// Presents no credential: what a grant's holder fetches through.
    client: TestClient<AppState>,
    /// Presents the fixture's session.
    session: TestClient<AppState>,
}

const GRANTED_BYTES: &[u8] = b"THE GRANTED FILE'S BYTES";

async fn grant_fixture(clock: Arc<dyn beam_domain::services::Clock>) -> GrantFixture {
    let dir = TempDir::new().unwrap();
    let granted = dir.path().join("granted.mkv");
    let other = dir.path().join("other.mkv");
    std::fs::write(&granted, GRANTED_BYTES).unwrap();
    std::fs::write(&other, b"ANOTHER FILE").unwrap();

    let fixture = make_test_state_on(
        StubLibraryService::new(vec![
            make_located_file(TEST_FILE_ID, granted.to_str().unwrap()),
            make_located_file(OTHER_FILE_ID, other.to_str().unwrap()),
        ]),
        clock,
    );
    let client = build_client(&fixture);
    let session = signed_in_client(&fixture).await;
    GrantFixture {
        _dir: dir,
        fixture,
        client,
        session,
    }
}

impl GrantFixture {
    /// A grant of `path`'s file, issued to the signed-in session.
    async fn grant(&self, path: &str) -> MediaGrantUrls {
        let response = self.session.post(path).send().await;
        assert_eq!(response.status(), StatusCode::OK, "{}", response.text());
        response.json()
    }
}

/// The outcome of the whole design: a client holding no cookie fetches the
/// file through either URL, ranged as a player asks, and the stream is the
/// file's bytes while the download is its attachment.
#[tokio::test]
async fn a_grant_fetches_its_file_with_no_cookie() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;

    assert!(grant.stream_url.starts_with(STREAM), "{}", grant.stream_url);
    let streamed = granted.client.get(&grant.stream_url).send().await;
    assert_eq!(streamed.status(), StatusCode::OK);
    assert_eq!(streamed.bytes().as_ref(), GRANTED_BYTES);

    let ranged = granted
        .client
        .get(&grant.stream_url)
        .header("range", "bytes=4-10")
        .send()
        .await;
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(ranged.bytes().as_ref(), &GRANTED_BYTES[4..=10]);

    assert!(
        grant.download_url.starts_with(DOWNLOAD),
        "{}",
        grant.download_url
    );
    let downloaded = granted.client.get(&grant.download_url).send().await;
    assert_eq!(downloaded.status(), StatusCode::OK);
    assert!(
        downloaded
            .header("content-disposition")
            .is_some_and(|disposition| disposition.contains("granted.mkv")),
        "{:?}",
        downloaded.header("content-disposition")
    );
    assert_eq!(
        granted
            .client
            .head(&grant.stream_url)
            .send()
            .await
            .header("content-length"),
        Some(GRANTED_BYTES.len().to_string().as_str())
    );
}

/// A grant is honoured until the instant it names and refused from then on,
/// read on the injected clock, so a player still fetching at the expiry is
/// refused its next range.
#[tokio::test]
async fn a_grant_is_refused_from_its_expiry() {
    let clock = Arc::new(beam_domain::services::TestClock::starting_at(
        chrono::DateTime::parse_from_rfc3339("2026-03-01T20:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc),
    ));
    let granted = grant_fixture(clock.clone()).await;
    let grant = granted.grant(GRANT).await;
    let now = crate::models::time::timestamp(beam_domain::services::Clock::now(clock.as_ref()));
    let lifetime = std::time::Duration::try_from(grant.expires_at.duration_since(now))
        .expect("a grant expires in the future");
    assert!(
        lifetime >= std::time::Duration::from_secs(60 * 60),
        "a grant outlives a film: {lifetime:?}"
    );

    clock.advance(lifetime - std::time::Duration::from_secs(1));
    granted
        .client
        .get(&grant.stream_url)
        .send()
        .await
        .assert_status(StatusCode::OK);

    clock.advance(std::time::Duration::from_secs(1));
    for url in [&grant.stream_url, &grant.download_url] {
        granted
            .client
            .get(url)
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
}

/// A grant whose signature does not cover what it says -- one character
/// changed anywhere in it -- is refused as no credential at all.
#[tokio::test]
async fn a_tampered_grant_is_401() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let (path, token) = grant
        .stream_url
        .split_once("?grant=")
        .expect("the grant travels in the query");

    for at in [0, token.len() / 2, token.len() - 1] {
        let mut tampered = token.as_bytes().to_vec();
        tampered[at] = if tampered[at] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        granted
            .client
            .get(&format!("{path}?grant={tampered}"))
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
}

/// A grant names one file. For any other it is the 404 of a file its user
/// may not see, so it reveals nothing about the ids it does not name.
#[tokio::test]
async fn a_grant_for_one_file_is_not_found_for_another() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let (_, token) = grant.stream_url.split_once("?grant=").unwrap();

    for endpoint in ["stream", "download"] {
        granted
            .client
            .get(&format!(
                "/v1/files/{OTHER_FILE_ID}/{endpoint}?grant={token}"
            ))
            .send()
            .await
            .assert_status(StatusCode::NOT_FOUND);
    }
}

/// Only a session may issue a grant: a grant cannot mint another, and a
/// request with neither is refused.
#[tokio::test]
async fn issuing_a_grant_needs_a_session() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let (_, token) = grant.stream_url.split_once("?grant=").unwrap();

    for path in [GRANT.to_owned(), format!("{GRANT}?grant={token}")] {
        granted
            .client
            .post(&path)
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
}

/// A file the index does not have is refused at issue, while the client can
/// still say so, rather than on every use of a grant that could never work.
#[tokio::test]
async fn a_grant_of_a_file_the_index_does_not_have_is_404() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;

    granted
        .session
        .post("/v1/files/33333333-3333-3333-3333-333333333333/grant")
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

/// A grant opens the delivery operations and nothing else: presented to the
/// served router's other operations -- one keyed by the same file among
/// them -- it is no credential.
#[tokio::test]
async fn a_grant_opens_no_other_operation() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let (_, token) = grant.stream_url.split_once("?grant=").unwrap();
    let served = crate::routes::test_support::served_client(granted.fixture.state.clone());

    for path in [
        format!("/v1/me/language-preferences?grant={token}"),
        format!("/v1/files/{TEST_FILE_ID}/trickplay/0?grant={token}"),
        format!("/v1/files/{TEST_FILE_ID}/subtitles/{OTHER_FILE_ID}?grant={token}"),
    ] {
        served
            .get(&path)
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
    served
        .get(&grant.stream_url)
        .send()
        .await
        .assert_status(StatusCode::OK);
}

/// A grant lives as long as the session that asked for it: signing out ends
/// it, whichever URL it is used through.
#[tokio::test]
async fn a_grant_ends_with_its_session() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let user = granted
        .fixture
        .user_repo
        .find_by_oidc_identity("https://test.example", "subj-1")
        .await
        .unwrap()
        .expect("the seeded user exists");
    granted
        .fixture
        .session_store
        .delete_all_for_user(&user.id.to_string())
        .await
        .unwrap();

    for url in [&grant.stream_url, &grant.download_url] {
        granted
            .client
            .get(url)
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
}

/// A grant whose user or session cannot be read is neither honoured nor
/// called invalid: the 503 `MediaGrant` declares, so a receiver retries rather
/// than giving up on a grant that may be fine.
#[tokio::test]
async fn a_grant_that_cannot_be_checked_is_503() {
    use beam_auth::utils::repository::in_memory::{FailingUserRepository, UserRepositoryOperation};
    use beam_auth::utils::session_store::in_memory::{FailingSessionStore, SessionStoreOperation};

    let user_id = uuid::Uuid::from_u128(1);
    let users_down = || -> Arc<dyn UserRepository> {
        Arc::new(FailingUserRepository::new(
            InMemoryUserRepository::default(),
            UserRepositoryOperation::FindById,
        ))
    };
    let sessions_down = || -> Arc<dyn SessionStore> {
        Arc::new(FailingSessionStore::new(
            InMemorySessionStore::default(),
            SessionStoreOperation::GetById,
        ))
    };
    for (users, sessions) in [
        (
            users_down(),
            Arc::new(InMemorySessionStore::default()) as Arc<dyn SessionStore>,
        ),
        (Arc::new(InMemoryUserRepository::default()), sessions_down()),
    ] {
        let token = sessions
            .create(
                &SessionData {
                    user_id: user_id.to_string(),
                    ..SessionData::default()
                },
                86400,
                86400,
            )
            .await
            .unwrap();
        let session_id = sessions.get(&token).await.unwrap().unwrap().id;
        let state = make_state(
            StubLibraryService::new(vec![]),
            Arc::new(beam_domain::services::RealClock),
            users,
            sessions,
        );
        let token = state
            .media_grants()
            .issue(
                TEST_FILE_ID.parse().unwrap(),
                user_id,
                session_id,
                chrono::Utc::now(),
            )
            .token;

        build_client_over(&state)
            .get(&format!("{STREAM}?grant={token}"))
            .send()
            .await
            .assert_status(StatusCode::SERVICE_UNAVAILABLE);
    }
}

/// A request carrying both the session cookie and a grant is the session's:
/// the cookie is tried first. The grant names one file and the request asks
/// for another, which the grant alone would answer 404; the session may
/// fetch any file its policy shows, so it is the other file's bytes.
#[tokio::test]
async fn a_request_with_both_a_cookie_and_a_grant_is_the_sessions() {
    let granted = grant_fixture(Arc::new(beam_domain::services::RealClock)).await;
    let grant = granted.grant(GRANT).await;
    let (_, token) = grant.stream_url.split_once("?grant=").unwrap();
    let other = format!("/v1/files/{OTHER_FILE_ID}/stream?grant={token}");

    granted
        .client
        .get(&other)
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
    let both = granted.session.get(&other).send().await;
    assert_eq!(both.status(), StatusCode::OK);
    assert_eq!(both.bytes().as_ref(), b"ANOTHER FILE");
}

/// A request without a Range header must return 200 and advertise that ranges
/// are available, which is how a player discovers it can seek.
#[tokio::test]
async fn stream_file_without_a_range_returns_the_whole_representation() {
    let contents = b"FAKE SOURCE DATA FOR RANGE TEST";
    let served = serve("video.mkv", contents).await;

    let response = served.client.get(STREAM).send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.header("accept-ranges"),
        Some("bytes"),
        "a seekable representation must say so"
    );
    assert_eq!(response.bytes().as_ref(), &contents[..]);
}

/// A `Range: bytes=0-99` against a 200-byte source must enclose exactly those
/// hundred octets.
#[tokio::test]
async fn stream_file_serves_the_requested_span() {
    let served = serve("video.mkv", &[7u8; 200]).await;

    served
        .client
        .get(STREAM)
        .header("Range", "bytes=0-99")
        .send()
        .await
        .assert_part(0, 99, 200)
        .assert_header("content-length", "100");
}

/// A span longer than one read is served read by read from the one handle,
/// each read at its own offset: every octet of a file whose bytes differ by
/// position arrives where it belongs, across read boundaries that fall at
/// unaligned offsets of the range.
#[tokio::test]
async fn a_range_spanning_several_reads_encloses_each_octet_at_its_offset() {
    // Four-byte little-endian counters: no two aligned words are equal, so a
    // read from the wrong offset cannot go unnoticed. Several times Kynos's
    // 64 KiB read.
    let contents: Vec<u8> = (0u32..65_000).flat_map(u32::to_le_bytes).collect();
    let length = contents.len() as u64;
    let served = serve("video.mkv", &contents).await;

    for (first, last) in [(0, length - 1), (65_530, 196_620), (3, length - 7)] {
        let response = served
            .client
            .get(STREAM)
            .header("Range", &format!("bytes={first}-{last}"))
            .send()
            .await;
        response.assert_part(first, last, length);
        let (first, last) = (first as usize, last as usize);
        assert!(
            response.bytes().as_ref() == &contents[first..=last],
            "bytes {first}-{last} differ from the file's"
        );
    }
}

/// A suffix range serves the last N octets of the file. The old hand-rolled
/// parser had a property test for this; the guarantee that matters is that the
/// octets sent are the *last* ones, which only an end-to-end read can show.
#[tokio::test]
async fn stream_file_serves_a_suffix_range_from_the_end() {
    let mut contents = vec![0u8; 200];
    contents[150..].fill(9);
    let served = serve("video.mkv", &contents).await;

    let response = served
        .client
        .get(STREAM)
        .header("Range", "bytes=-50")
        .send()
        .await;

    response.assert_part(150, 199, 200);
    assert!(
        response.bytes().iter().all(|byte| *byte == 9),
        "a suffix range must carry the octets at the end of the file"
    );
}

/// An end bound past the file is clamped rather than rejected -- that is what
/// a browser asking for "the next megabyte" sends.
#[tokio::test]
async fn stream_file_clamps_an_end_bound_past_the_file() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    served
        .client
        .get(STREAM)
        .header("Range", "bytes=100-99999")
        .send()
        .await
        .assert_part(100, 199, 200);
}

/// A start bound past the file is not clamped: RFC 9110 requires a 416, and
/// clamping would silently serve the wrong bytes to a resuming client.
#[tokio::test]
async fn stream_file_rejects_a_start_bound_past_the_file() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    served
        .client
        .get(STREAM)
        .header("Range", "bytes=500-")
        .send()
        .await
        .assert_status(StatusCode::RANGE_NOT_SATISFIABLE)
        .assert_header("content-range", "bytes */200")
        // The body is a problem document, and it must say so. `MediaDelivery`
        // used to stamp the file's own content type onto every response that
        // was not a 304, so this JSON went out labelled `video/mkv` -- a body
        // announced as video that a strict client is entitled to reject.
        .assert_header("content-type", "application/problem+json");
}

/// A `Range` header the server cannot use is ignored, as RFC 9110 section 14.2
/// requires, and the whole representation is sent: never a `400`, which would
/// leave a player with nothing to play for a header it need not have sent.
#[tokio::test]
async fn an_unusable_range_is_ignored_and_the_whole_representation_sent() {
    let contents: Vec<u8> = (0u8..200).collect();
    let served = serve("video.mkv", &contents).await;
    // Nine specs: one more than the server will consider.
    let too_many = (0..9)
        .map(|index| format!("{}-{}", index * 10, index * 10 + 4))
        .collect::<Vec<_>>()
        .join(",");

    for range in [
        "bytes=abc".to_owned(),
        "bytes=9-3".to_owned(),
        "items=0-9".to_owned(),
        format!("bytes={too_many}"),
    ] {
        let response = served
            .client
            .get(STREAM)
            .header("Range", &range)
            .send()
            .await;

        assert_eq!(
            response.status(),
            StatusCode::OK,
            "`Range: {range}` must be ignored, not rejected"
        );
        assert!(
            response.header("content-range").is_none(),
            "`Range: {range}` produced a part"
        );
        assert!(
            response.bytes().as_ref() == &contents[..],
            "`Range: {range}` must send the whole file"
        );
    }
}

/// A range set is answered with its first satisfiable spec as one `206` --
/// never a `multipart/byteranges` body, which no player Beam serves reads.
#[tokio::test]
async fn a_range_set_is_answered_with_its_first_satisfiable_spec() {
    let contents: Vec<u8> = (0u8..200).collect();
    let served = serve("video.mkv", &contents).await;

    for (range, first, last) in [
        ("bytes=10-19,50-59", 10, 19),
        ("bytes=500-600,30-39", 30, 39),
    ] {
        let response = served
            .client
            .get(STREAM)
            .header("Range", range)
            .send()
            .await;

        response.assert_part(first, last, 200);
        let (first, last) = (first as usize, last as usize);
        assert!(
            response.bytes().as_ref() == &contents[first..=last],
            "`Range: {range}` must carry bytes {first}-{last}"
        );
        assert!(
            !response
                .header("content-type")
                .is_some_and(|value| value.starts_with("multipart/")),
            "`Range: {range}` must not be answered as multipart"
        );
    }
}

// ─── Conditional requests ──────────────────────────────────────────────────

/// A client that only wants the representation it already validated is refused
/// with `412` once the file has changed, rather than sent different bytes.
#[tokio::test]
async fn a_failing_if_match_is_answered_412() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let response = served
        .client
        .get(STREAM)
        .header("If-Match", "\"a-validator-from-another-file\"")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
    assert!(
        response.header("content-range").is_none(),
        "a refused precondition sends no part of the file"
    );
}

/// The date form of the same precondition: a file modified after the date the
/// client names is refused with `412`.
#[tokio::test]
async fn a_failing_if_unmodified_since_is_answered_412() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let response = served
        .client
        .get(STREAM)
        .header("If-Unmodified-Since", "Thu, 01 Jan 1998 00:00:00 GMT")
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
}

/// The matching validator passes the precondition, so the `412` above is the
/// validator's doing and not a refusal of every `If-Match`.
#[tokio::test]
async fn a_matching_if_match_is_served() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let etag = served
        .client
        .get(STREAM)
        .send()
        .await
        .header("etag")
        .expect("a delivery carries a validator")
        .to_owned();

    let response = served
        .client
        .get(STREAM)
        .header("If-Match", &etag)
        .send()
        .await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.bytes().len(), 200);
}

/// A client that already holds the representation is told so rather than being
/// sent the bytes again. None of this existed before the Kynos migration, so a
/// seek re-sent bytes the client already had.
#[tokio::test]
async fn a_matching_if_none_match_is_answered_304_without_a_body() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let first = served.client.get(STREAM).send().await;
    let etag = first
        .header("etag")
        .expect("a delivery carries a validator")
        .to_owned();

    let second = served
        .client
        .get(STREAM)
        .header("If-None-Match", &etag)
        .send()
        .await;

    assert_eq!(second.status(), StatusCode::NOT_MODIFIED);
    assert!(second.bytes().is_empty(), "a 304 carries no representation");
    assert_eq!(
        second.header("content-type"),
        None,
        "a 304 carries no representation, so no content type either"
    );
}

/// The weaker validator, honoured for the client that only kept a date.
#[tokio::test]
async fn a_current_if_modified_since_is_answered_304() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let first = served.client.get(STREAM).send().await;
    let modified = first
        .header("last-modified")
        .expect("a delivery states when it last changed")
        .to_owned();

    let second = served
        .client
        .get(STREAM)
        .header("If-Modified-Since", &modified)
        .send()
        .await;

    assert_eq!(second.status(), StatusCode::NOT_MODIFIED);
    assert!(second.bytes().is_empty());
}

/// A resume whose validator no longer matches gets the whole representation
/// rather than a part -- which is the guarantee `If-Range` exists to provide,
/// and the reason the ETag is no longer `"{file_size}"`: that collided for any
/// two files of the same size, so a resume could splice bytes from another.
#[tokio::test]
async fn a_stale_if_range_is_answered_with_the_whole_representation() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let response = served
        .client
        .get(STREAM)
        .header("If-Range", "\"a-validator-from-another-file\"")
        .header("Range", "bytes=100-199")
        .send()
        .await;

    assert_eq!(
        response.status(),
        StatusCode::OK,
        "a stale If-Range must not produce a 206 the client would splice"
    );
    assert_eq!(response.bytes().len(), 200);
    assert!(response.header("content-range").is_none());
}

// ─── HEAD ──────────────────────────────────────────────────────────────────

/// `HEAD` is a real operation rather than a `GET` with the body dropped, and it
/// is what a player uses to size a stream before starting it.
#[tokio::test]
async fn head_stream_reports_the_length_without_the_body() {
    let served = serve("video.mkv", &[0u8; 200]).await;

    let response = served.client.head(STREAM).send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.header("content-length"), Some("200"));
    assert_eq!(response.header("accept-ranges"), Some("bytes"));
    assert!(response.bytes().is_empty(), "a HEAD sends no content");
}

/// The same for a download, so a client can see the filename and the size
/// before committing to the transfer.
#[tokio::test]
async fn head_download_reports_the_attachment_without_the_body() {
    let served = serve("My Movie (2024).mkv", &[0u8; 200]).await;

    let response = served.client.head(DOWNLOAD).send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.header("content-length"), Some("200"));
    assert_eq!(
        response.header("content-disposition"),
        Some("attachment; filename=\"My Movie (2024).mkv\"")
    );
    assert!(response.bytes().is_empty(), "a HEAD sends no content");
}

// ─── GET /v1/files/{file_id}/download ──────────────────────────────────────

/// The download endpoint must serve the same untouched source bytes as stream,
/// but with a `Content-Disposition: attachment` header carrying the file's
/// original on-disk name so browsers save it instead of trying to play it
/// inline.
#[tokio::test]
async fn download_file_sets_an_attachment_disposition_with_the_filename() {
    let source_bytes = b"REAL SOURCE FILE BYTES";
    let served = serve("My Movie (2024).mkv", source_bytes).await;

    let response = served.client.get(DOWNLOAD).send().await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.header("content-disposition"),
        Some("attachment; filename=\"My Movie (2024).mkv\"")
    );
    assert_eq!(response.bytes().as_ref(), &source_bytes[..]);
}

/// Download supports Range requests too, so an interrupted download can resume
/// rather than restarting from byte zero.
#[tokio::test]
async fn download_file_supports_range_requests() {
    let mut contents = vec![0u8; 200];
    contents[100..].fill(3);
    let served = serve("video.mkv", &contents).await;

    let response = served
        .client
        .get(DOWNLOAD)
        .header("Range", "bytes=100-199")
        .send()
        .await;

    response.assert_part(100, 199, 200);
    assert!(
        response.bytes().iter().all(|byte| *byte == 3),
        "a resumed download must continue from the offset it asked for"
    );
}

/// No session cookie must return 401 for downloads too.
#[tokio::test]
async fn download_file_without_a_session_cookie_is_401() {
    let fixture = make_test_state(vec![]);
    let client = build_client(&fixture);

    assert_eq!(
        client.get(DOWNLOAD).send().await.status(),
        StatusCode::UNAUTHORIZED
    );
}

// ─── Store failures (NFR-205) ──────────────────────────────────────────────

/// A file index that cannot be read is a 500 on every delivery route, never
/// the file-not-found that tells a player the file was removed.
#[tokio::test]
async fn a_file_index_failure_is_a_500_never_file_not_found() {
    let fixture = make_test_state_over(StubLibraryService {
        files: vec![],
        outage: true,
    });
    let client = signed_in_client(&fixture).await;

    for (method, path) in [
        ("GET", STREAM),
        ("HEAD", STREAM),
        ("GET", DOWNLOAD),
        ("HEAD", DOWNLOAD),
    ] {
        let request = match method {
            "GET" => client.get(path),
            _ => client.head(path),
        };
        let response = request.send().await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{method} {path}"
        );
    }
}

// ─── Ranged requests, generated ────────────────────────────────────────────

/// A current-thread runtime for one generated case: proptest's runner is
/// synchronous, and each case drives the router to completion.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
}

/// `bytes={first}-{last}` against a file of `file_size` octets, each octet
/// its own offset modulo 251 so a misplaced byte is visible.
fn ranged_case() -> impl proptest::strategy::Strategy<Value = (usize, u64, u64)> {
    use proptest::prelude::*;

    (1usize..=600).prop_flat_map(|file_size| {
        let bound = 2 * file_size as u64 + 2;
        (Just(file_size), 0..bound)
            .prop_flat_map(move |(file_size, first)| (Just(file_size), Just(first), first..bound))
    })
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]

    /// Whatever range is asked for, the answer never reaches outside the
    /// file: a range starting inside it is a 206 whose `Content-Range` and
    /// body are the clamped span's octets, and one starting at or past the
    /// end is a 416 naming the file's length.
    #[test]
    fn a_ranged_stream_never_answers_outside_the_file(
        (file_size, first, last) in ranged_case()
    ) {
        let contents: Vec<u8> = (0..file_size).map(|i| (i % 251) as u8).collect();
        runtime().block_on(async {
            let served = serve("video.mkv", &contents).await;
            let response = served
                .client
                .get(STREAM)
                        .header("Range", &format!("bytes={first}-{last}"))
                .send()
                .await;

            let size = file_size as u64;
            if first < size {
                let end = last.min(size - 1);
                response.assert_part(first, end, size);
                assert_eq!(
                    response.bytes().as_ref(),
                    &contents[first as usize..=end as usize],
                    "the octets of bytes={first}-{last} of {size}"
                );
            } else {
                response
                    .assert_status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .assert_header("content-range", &format!("bytes */{size}"));
            }
        });
    }

    /// A `Range` field a client wrote to hurt -- any visible text, or a
    /// range set of hostile specs: numbers past `u64`, suffixes longer than
    /// the file, reversed and empty specs, other units, stray separators --
    /// is answered without a server error, and never with an octet that is
    /// not the file's: the whole file, one in-bounds part of it, or a 416.
    #[test]
    fn a_hostile_range_field_is_answered_from_inside_the_file(
        file_size in 1usize..=300,
        range in hostile_range(),
    ) {
        let contents: Vec<u8> = (0..file_size).map(|i| (i % 251) as u8).collect();
        runtime().block_on(async {
            let served = serve("video.mkv", &contents).await;
            let response = served.client.get(STREAM).header("Range", &range).send().await;
            assert_answered_from_inside(&response, &contents, &range);
        });
    }
}

/// A `Range` field value as a hostile client might write one: any visible
/// text, or a range set built from the specs most likely to trip a parser.
fn hostile_range() -> impl proptest::strategy::Strategy<Value = String> {
    use proptest::prelude::*;

    let number = prop_oneof![
        (0u64..400).prop_map(|n| n.to_string()),
        Just(u64::MAX.to_string()),
        Just("18446744073709551616".to_string()),
        Just("0000000000000000000000000000001".to_string()),
        Just(String::new()),
        Just("+1".to_string()),
        Just("0x10".to_string()),
    ];
    let spec = prop_oneof![
        (number.clone(), number.clone()).prop_map(|(a, b)| format!("{a}-{b}")),
        number.clone().prop_map(|n| format!("-{n}")),
        number.clone().prop_map(|n| format!("{n}-")),
        (number.clone(), number.clone(), number).prop_map(|(a, b, c)| format!("{a}-{b}-{c}")),
        "[ -~]{0,6}",
    ];
    let unit = prop::sample::select(vec!["bytes=", "BYTES=", "bytes =", "items=", "=", ""]);
    let separator = prop::sample::select(vec![",", ", ", " , ", ",,", ";"]);
    let set = (unit, prop::collection::vec(spec, 0..6), separator)
        .prop_map(|(unit, specs, separator)| format!("{unit}{}", specs.join(separator)));
    prop_oneof![set, "[ -~]{0,48}"]
}

/// `response` encloses only octets of `contents`, as RFC 9110 allows a
/// `Range` request to be answered: the whole of it, one part named by a
/// `Content-Range` inside it, or a 416 naming its length.
fn assert_answered_from_inside(response: &kynos::test::TestResponse, contents: &[u8], range: &str) {
    let size = contents.len() as u64;
    match response.status() {
        StatusCode::OK => {
            assert!(response.header("content-range").is_none(), "{range:?}");
            assert_eq!(response.bytes().as_ref(), contents, "{range:?}");
        }
        StatusCode::PARTIAL_CONTENT => {
            let content_range = response.header("content-range").expect("a part is named");
            let (span, length) = content_range
                .strip_prefix("bytes ")
                .and_then(|rest| rest.split_once('/'))
                .unwrap_or_else(|| panic!("{range:?}: `{content_range}` is one byte range"));
            assert_eq!(length.parse::<u64>().ok(), Some(size), "{range:?}");
            let (first, last) = span
                .split_once('-')
                .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
                .unwrap_or_else(|| panic!("{range:?}: `{content_range}` names its octets"));
            assert!(first <= last && last < size, "{range:?}: `{content_range}`");
            assert_eq!(
                response.bytes().as_ref(),
                &contents[first as usize..=last as usize],
                "{range:?}"
            );
        }
        StatusCode::RANGE_NOT_SATISFIABLE => {
            assert_eq!(
                response.header("content-range"),
                Some(format!("bytes */{size}").as_str()),
                "{range:?}"
            );
        }
        other => panic!("{range:?} was answered {other}"),
    }
}

// ─── streaming metrics (#458) ─────────────────────────────────────────────

mod metered {
    use std::sync::Arc;

    use kynos::http::body::Body;
    use kynos::http::{Request, StatusCode, header};
    use kynos::prelude::*;
    use kynos::response::range::source::ByteSource;
    use kynos::router::service::Service;
    use metrics_util::debugging::DebuggingRecorder;
    use tempfile::TempDir;

    use super::{
        DOWNLOAD, STREAM, TEST_FILE_ID, TestFixture, make_located_file, make_test_state,
        seed_session_token, serve,
    };
    use crate::routes::metrics_mw::HttpMetrics;
    use crate::routes::stream::{
        DeliveryEndpoint, FileByteSource, MeteredSource, download_file, head_download_file,
        head_stream_file, stream_file,
    };
    use crate::routes::test_support::Recorded;
    use crate::routes::test_support::WithSession;
    use crate::state::AppState;

    const BYTES: &str = "beam_stream_bytes_total";
    const ACTIVE: &str = "beam_streams_active";
    const ABORTED: &str = "beam_stream_aborted_total";

    /// The delivery operations under the HTTP observer, which is what counts a
    /// body dropped before its end.
    fn observed_service(fixture: &TestFixture) -> Service<AppState> {
        Router::new()
            .nest(
                "/v1",
                Router::new().mount(kynos::routes![
                    stream_file,
                    head_stream_file,
                    download_file,
                    head_download_file,
                ]),
            )
            .observe(HttpMetrics)
            .build(fixture.state.clone())
            .expect("the delivery router describes itself")
    }

    /// The issue's own case: a ranged request is counted for exactly the
    /// octets its `206` encloses -- not the file, not the span read rounded up.
    #[tokio::test]
    async fn a_ranged_stream_counts_exactly_the_bytes_it_served() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);

        let served = serve("video.mkv", &[7u8; 200]).await;
        served
            .client
            .get(STREAM)
            .header("Range", "bytes=10-109")
            .send()
            .await
            .assert_part(10, 109, 200);

        let recorded = Recorded::of(&snapshotter);
        let stream = [("endpoint", "stream")];
        assert_eq!(recorded.counter(BYTES, &stream), Some(100));
        assert_eq!(
            recorded.counter(BYTES, &[("endpoint", "download")]),
            None,
            "a stream is not counted as a download"
        );
        assert_eq!(
            recorded.gauge(ACTIVE, &stream),
            Some(0.0),
            "the body was active while read, and is not once delivered"
        );
    }

    #[tokio::test]
    async fn a_download_is_counted_under_its_own_endpoint() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);

        let served = serve("video.mkv", &[3u8; 300]).await;
        let response = served.client.get(DOWNLOAD).send().await;
        assert_eq!(response.status(), StatusCode::OK);

        let recorded = Recorded::of(&snapshotter);
        assert_eq!(
            recorded.counter(BYTES, &[("endpoint", "download")]),
            Some(300)
        );
        assert_eq!(recorded.counter(BYTES, &[("endpoint", "stream")]), None);
    }

    /// A `HEAD` and a `304` send no content, so nothing is read, and no
    /// stream is ever active for them.
    #[tokio::test]
    async fn a_bodiless_answer_serves_no_bytes_and_is_never_active() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);

        let served = serve("video.mkv", &[1u8; 64]).await;
        let head = served.client.head(STREAM).send().await;
        assert_eq!(head.status(), StatusCode::OK);
        let etag = head
            .header("etag")
            .expect("a delivery is tagged")
            .to_owned();
        served
            .client
            .get(STREAM)
            .header("If-None-Match", &etag)
            .send()
            .await
            .assert_status(StatusCode::NOT_MODIFIED);

        let recorded = Recorded::of(&snapshotter);
        assert_eq!(recorded.counter(BYTES, &[("endpoint", "stream")]), None);
        assert_eq!(recorded.gauge(ACTIVE, &[("endpoint", "stream")]), None);
    }

    /// A player that seeks drops the body it was reading. That body is an
    /// abort; one read to its end is not.
    #[tokio::test]
    async fn a_body_dropped_before_its_end_is_counted_as_aborted() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("video.mkv");
        std::fs::write(&path, [9u8; 500]).unwrap();
        let fixture = make_test_state(vec![make_located_file(
            TEST_FILE_ID,
            path.to_str().unwrap(),
        )]);
        let token = seed_session_token(&fixture).await;

        let delivered = kynos::test::TestClient::new(observed_service(&fixture))
            .with_session(&token)
            .get(STREAM)
            .send()
            .await;
        assert_eq!(delivered.bytes().len(), 500);

        // Each endpoint's body, abandoned unread: the body's `Drop` is what
        // reports, and nothing polls it.
        let request_for = |target: &str| {
            let mut request = Request::new(Body::empty());
            *request.uri_mut() = target.parse().expect("a request target");
            request.headers_mut().insert(
                header::COOKIE,
                format!("beam_session={token}")
                    .parse()
                    .expect("a cookie field"),
            );
            request
        };
        let service = observed_service(&fixture);

        let abandoned = service.call(request_for(STREAM)).await;
        assert_eq!(abandoned.status(), StatusCode::OK);
        drop(abandoned);

        let recorded = Recorded::of(&snapshotter);
        assert_eq!(
            recorded.counter(ABORTED, &[("endpoint", "stream")]),
            Some(1),
            "only the abandoned body is an abort"
        );
        assert_eq!(recorded.counter(ABORTED, &[("endpoint", "download")]), None);

        let abandoned = service.call(request_for(DOWNLOAD)).await;
        assert_eq!(abandoned.status(), StatusCode::OK);
        drop(abandoned);

        let recorded = Recorded::of(&snapshotter);
        assert_eq!(
            recorded.counter(ABORTED, &[("endpoint", "download")]),
            Some(1),
            "an abandoned download is counted under its own endpoint"
        );
        assert_eq!(
            recorded
                .counter(ABORTED, &[("endpoint", "stream")])
                .unwrap_or(0),
            0,
            "the stream counter did not move since the last read"
        );
    }

    /// Active from the first span read until the body lets the source go,
    /// however many spans it reads between.
    #[tokio::test]
    async fn a_source_is_active_from_its_first_read_until_dropped() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("video.mkv");
        std::fs::write(&path, [5u8; 50]).unwrap();
        let (file, _, _) = FileByteSource::open(dir.path().to_owned(), path)
            .await
            .expect("the file opens");
        let source = Arc::new(MeteredSource::new(file, DeliveryEndpoint::Download));
        let download = [("endpoint", "download")];

        assert_eq!(
            Recorded::of(&snapshotter).gauge(ACTIVE, &download),
            None,
            "opening is not delivering"
        );

        source.read_span(0, 9).await.expect("a span");
        source.read_span(10, 29).await.expect("a span");
        let mid = Recorded::of(&snapshotter);
        assert_eq!(
            mid.gauge(ACTIVE, &download),
            Some(1.0),
            "one body, two reads"
        );
        assert_eq!(mid.counter(BYTES, &download), Some(30));

        // A `Recorded` reads a gauge's change since the last one: the one
        // body that was active is no longer.
        drop(source);
        assert_eq!(
            Recorded::of(&snapshotter).gauge(ACTIVE, &download),
            Some(-1.0)
        );
    }
}
