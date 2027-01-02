//! Shared test-only builders for routing tests that need a full [`AppState`]
//! but exercise none of the media services: every service is a stub or an
//! in-memory fake, so tests stay zero-dependency (no Postgres, no Docker).

use std::path::PathBuf;
use std::sync::Arc;

use beam_auth::utils::oidc_config::OidcRuntimeConfig;
use beam_auth::utils::{
    oidc::NotConfiguredOidcClient, pending_auth_store::in_memory::InMemoryPendingAuthStore,
    repository::in_memory::InMemoryUserRepository, session_store::in_memory::InMemorySessionStore,
};
use beam_domain::providers::artwork::test_utils::InMemoryArtworkFetcher;
use beam_domain::providers::telemetry::RecordingTelemetrySink;
use beam_domain::repositories::admin_log::in_memory::InMemoryAdminLogRepository;
use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
use beam_domain::repositories::library_shape::in_memory::InMemoryLibraryShapeRepository;
use beam_domain::repositories::movie::in_memory::InMemoryMovieRepository;
use beam_domain::repositories::playback_telemetry::in_memory::InMemoryPlaybackTelemetryRepository;
use beam_domain::repositories::show::in_memory::InMemoryShowRepository;
use beam_domain::repositories::stream::in_memory::InMemoryMediaStreamRepository;
use beam_domain::repositories::watch_state::in_memory::InMemoryWatchStateRepository;

use beam_domain::providers::enrichment::{EnrichmentProvider, NoopEnrichmentProvider};
use beam_domain::repositories::{
    AdminLogRepository, EnrichmentStateRepository, FileRepository, LibraryRepository,
    MovieRepository, ShowRepository,
};
use beam_index::services::enrichment::control::{
    EnrichmentControl, EnrichmentControlDeps, TitleNfoPins,
};

use crate::models::search::{MediaConnection, PageInfo};
use crate::services::artwork::{ArtworkCache, ArtworkCacheConfig};
use crate::services::health::InMemoryDependencyProbe;
use crate::services::library::LibraryError;
use crate::services::metadata::{MetadataError, MetadataService};
use crate::services::playback::{DbPlaybackService, PlaybackRepositories, PlaybackService};
use crate::services::playback_telemetry::{PlaybackTelemetryConfig, PlaybackTelemetryService};
use crate::services::sources::SourceCatalog;
use crate::services::telemetry::{LibraryReportConfig, LibraryReportService};
use crate::state::{AppServices, AppState};
use beam_index::services::notification::InMemoryNotificationService;

#[derive(Debug)]
struct StubLibraryService;

#[async_trait::async_trait]
impl crate::services::library::LibraryService for StubLibraryService {
    async fn get_libraries(&self) -> Result<Vec<crate::models::Library>, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn get_library_by_id(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<Option<crate::models::Library>, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn get_library_files(
        &self,
        _library_id: uuid::Uuid,
        _after: Option<(String, uuid::Uuid)>,
        _first: std::num::NonZeroU32,
    ) -> Result<crate::services::library::LibraryFilePage, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn get_file_by_id(
        &self,
        _file_id: uuid::Uuid,
    ) -> Result<Option<crate::services::library::LocatedFile>, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn create_library(
        &self,
        _name: String,
        _path: String,
    ) -> Result<crate::models::Library, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn declare_library(
        &self,
        _name: String,
        _path: String,
    ) -> Result<crate::services::library::LibraryDeclared, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn start_scan(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<crate::models::ScanJob, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn get_scan(
        &self,
        _library_id: uuid::Uuid,
    ) -> Result<Option<crate::models::ScanJob>, LibraryError> {
        unimplemented!("not called in routing tests")
    }
    async fn delete_library(&self, _library_id: uuid::Uuid) -> Result<bool, LibraryError> {
        unimplemented!("not called in routing tests")
    }
}

#[derive(Debug, Default)]
pub(crate) struct StubMetadataService;

#[async_trait::async_trait]
impl MetadataService for StubMetadataService {
    async fn get_media_metadata(
        &self,
        _media_id: uuid::Uuid,
    ) -> Result<Option<crate::models::MediaMetadata>, MetadataError> {
        Ok(None)
    }
    async fn search_media(
        &self,
        _request: crate::services::metadata::BrowseRequest,
    ) -> Result<MediaConnection, MetadataError> {
        Ok(MediaConnection {
            items: vec![],
            page_info: PageInfo {
                has_next_page: false,
                has_previous_page: false,
                start_cursor: None,
                end_cursor: None,
            },
        })
    }

    async fn languages(
        &self,
        _access: &beam_domain::models::access::AccessPolicy,
    ) -> Result<crate::models::MediaLanguages, MetadataError> {
        unimplemented!("not called in routing tests")
    }

    async fn get_media_sources(
        &self,
        _media_id: uuid::Uuid,
    ) -> Result<Vec<crate::models::MediaSource>, MetadataError> {
        unimplemented!("not called in routing tests")
    }

    async fn get_episode_detail(
        &self,
        _episode_id: uuid::Uuid,
    ) -> Result<Option<crate::models::EpisodeDetail>, MetadataError> {
        Ok(None)
    }

    async fn get_season_detail(
        &self,
        _season_id: uuid::Uuid,
    ) -> Result<Option<crate::models::SeasonDetail>, MetadataError> {
        Ok(None)
    }

    async fn get_titles(
        &self,
        _titles: &[beam_domain::models::watch_state::TitleRef],
    ) -> Result<Vec<crate::models::MediaMetadata>, MetadataError> {
        Ok(vec![])
    }
}

/// A defaults-shaped [`AppState`] over stub services and a healthy in-memory
/// dependency probe, for tests that exercise router wiring rather than any
/// individual service.
/// The real playback service over in-memory stores: what a routing test gets
/// when it exercises no playback route, and the base the playback tests
/// build their own over.
pub(crate) fn in_memory_playback(
    clock: Arc<dyn beam_domain::services::Clock>,
    files: Arc<InMemoryFileRepository>,
    movies: Arc<InMemoryMovieRepository>,
    shows: Arc<InMemoryShowRepository>,
) -> Arc<dyn PlaybackService> {
    let watch_state = Arc::new(InMemoryWatchStateRepository::new(clock));
    playback_over(watch_state, files, movies, shows)
}

/// The sources of `movies` and of episodes, from `files`, with nothing probed.
pub(crate) fn sources_over(
    files: &Arc<InMemoryFileRepository>,
    movies: &Arc<InMemoryMovieRepository>,
) -> Arc<SourceCatalog> {
    Arc::new(SourceCatalog::new(crate::services::sources::SourceRepositories {movies: movies.clone(), files: files.clone(), streams: Arc::new(InMemoryMediaStreamRepository::default()), sidecars: Arc::new(
            beam_domain::repositories::sidecar_subtitle::in_memory::InMemorySidecarSubtitleRepository::default(),
        ), chapters: Arc::new(beam_domain::repositories::chapter::in_memory::InMemoryChapterRepository::default()), trickplay: Arc::new(beam_domain::repositories::trickplay::in_memory::InMemoryTrickplayRepository::default()), markers: Arc::new(beam_domain::repositories::markers::in_memory::InMemoryMarkerRepository::default()),}))
}

/// [`in_memory_playback`] over a watched state the test keeps.
pub(crate) fn playback_over(
    watch_state: Arc<InMemoryWatchStateRepository>,
    files: Arc<InMemoryFileRepository>,
    movies: Arc<InMemoryMovieRepository>,
    shows: Arc<InMemoryShowRepository>,
) -> Arc<dyn PlaybackService> {
    let sources = sources_over(&files, &movies);
    Arc::new(DbPlaybackService::new(PlaybackRepositories {
        watch_state,
        files,
        movies,
        shows,
        sources,
    }))
}

pub(crate) fn make_app_state() -> AppState {
    make_app_state_with(|_| {})
}

/// [`make_app_state`] with the configuration adjusted, on the real clock.
///
/// `adjust` mutates the defaults-shaped config in place so a test names only
/// the fields it cares about.
pub(crate) fn make_app_state_with(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
) -> AppState {
    make_app_state_with_clock(adjust, Arc::new(beam_domain::services::RealClock))
}

/// [`make_app_state_with`] with the clock chosen too.
///
/// `clock` lets a test move time -- `uptime_secs` is otherwise always zero and
/// unassertable.
pub(crate) fn make_app_state_with_clock(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
    clock: Arc<dyn beam_domain::services::Clock>,
) -> AppState {
    make_app_state_full(
        adjust,
        clock,
        Arc::new(InMemoryDependencyProbe::healthy()),
        None,
    )
}

/// [`make_app_state_with`] with the dependency probe and the clock chosen too.
///
/// `/v1/health` reports what the probe says, so a test that wants a degraded
/// answer configures the probe to fail rather than breaking a real dependency
/// (NFR-205); the clock is what its `checked_at` reads.
pub(crate) fn make_app_state_with_probe(
    probe: Arc<dyn crate::services::health::DependencyProbe>,
    clock: Arc<dyn beam_domain::services::Clock>,
) -> AppState {
    make_app_state_full(|_| {}, clock, probe, None)
}

/// An artwork cache that serves nothing, for the fixtures that do not exercise
/// artwork.
///
/// Cold and never written to: the fetcher has no images, so every request is a
/// 404 and the directory is never touched -- which is why naming one that does
/// not exist is safe rather than sloppy.
pub(crate) fn cold_artwork_cache() -> Arc<ArtworkCache> {
    Arc::new(ArtworkCache::new(
        ArtworkCacheConfig {
            root: PathBuf::from("/nonexistent/artwork"),
            max_bytes: 0,
            negative_ttl: std::time::Duration::from_secs(300),
        },
        Arc::new(InMemoryArtworkFetcher::new()),
        Arc::new(beam_domain::services::RealClock),
    ))
}

/// The indexer's release of an administrator's pin, for fixtures with no
/// library on disk: there is no NFO to read, so a cleared title is left
/// unpinned, as one with no NFO is. The release itself is tested with the
/// indexer, over real NFOs (`beam-index`).
#[derive(Debug)]
pub(crate) struct NoNfoPins {
    movies: Arc<dyn MovieRepository>,
    shows: Arc<dyn ShowRepository>,
}

#[async_trait::async_trait]
impl TitleNfoPins for NoNfoPins {
    async fn release_admin_pin(
        &self,
        target: beam_domain::models::enrichment::EnrichmentTargetId,
    ) -> Result<bool, beam_index::services::index::IndexError> {
        use beam_domain::models::enrichment::EnrichmentTargetId;
        Ok(match target {
            EnrichmentTargetId::Movie(id) => self.movies.clear_admin_pin(id).await?,
            EnrichmentTargetId::Show(id) => self.shows.clear_admin_pin(id).await?,
        })
    }
}

/// An enrichment control over the given stores and provider, with a worker
/// wake-up nothing listens to.
pub(crate) fn enrichment_control(
    movies: Arc<dyn MovieRepository>,
    shows: Arc<dyn ShowRepository>,
    states: Arc<dyn EnrichmentStateRepository>,
    files: Arc<dyn FileRepository>,
    libraries: Arc<dyn LibraryRepository>,
    provider: Arc<dyn EnrichmentProvider>,
    admin_log: Arc<dyn AdminLogRepository>,
) -> Arc<EnrichmentControl> {
    let nfo_pins = Arc::new(NoNfoPins {
        movies: movies.clone(),
        shows: shows.clone(),
    });
    Arc::new(EnrichmentControl::new(EnrichmentControlDeps {
        movies,
        shows,
        states,
        files,
        libraries,
        provider,
        admin_log,
        nfo_pins,
        worker: Arc::new(tokio::sync::Notify::new()),
    }))
}

/// A library report with no destination over an empty store: previewable,
/// never scheduled, and -- having no collector -- never sent.
pub(crate) fn idle_library_report() -> Arc<LibraryReportService> {
    Arc::new(LibraryReportService::new(
        LibraryReportConfig {
            destination: None,
            destination_origin: None,
            state_path: PathBuf::from("/nonexistent/telemetry/library-report.json"),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        Arc::new(InMemoryLibraryShapeRepository::default()),
        Arc::new(RecordingTelemetrySink::new()),
        Arc::new(beam_domain::services::RealClock),
    ))
}

/// Playback telemetry that is switched off, over empty in-memory stores:
/// every report is refused with 409, and the admin report reads nothing.
pub(crate) fn idle_playback_telemetry() -> Arc<PlaybackTelemetryService> {
    Arc::new(PlaybackTelemetryService::new(
        PlaybackTelemetryConfig {
            enabled: false,
            retention_days: 365,
        },
        Arc::new(InMemoryPlaybackTelemetryRepository::default()),
        Arc::new(InMemoryFileRepository::default()),
        Arc::new(InMemoryMediaStreamRepository::default()),
        Arc::new(beam_domain::services::RealClock),
    ))
}

/// Trickplay over empty in-memory stores, its sheets under a folder that
/// does not exist: every sheet is a miss, and no pass is ever run.
pub(crate) fn idle_trickplay() -> Arc<crate::services::trickplay::TrickplayService> {
    Arc::new(crate::services::trickplay::TrickplayService::new(
        PathBuf::from("/nonexistent/beam-test/trickplay"),
        crate::services::trickplay::TrickplayDependencies {
            libraries: Arc::new(
                beam_domain::repositories::library::in_memory::InMemoryLibraryRepository::default(),
            ),
            files: Arc::new(InMemoryFileRepository::default()),
            records: Arc::new(
                beam_domain::repositories::trickplay::in_memory::InMemoryTrickplayRepository::default(),
            ),
            generator: Arc::new(beam_index::services::trickplay::MockTrickplayGenerator::new()),
            clock: Arc::new(beam_domain::services::RealClock),
        },
    ))
}

/// Skip markers over empty in-memory stores: every file is unknown, and no
/// detection pass is ever run.
pub(crate) fn idle_markers() -> Arc<crate::services::markers::MarkerService> {
    Arc::new(crate::services::markers::MarkerService::new(
        crate::services::markers::MarkerDependencies {
            libraries: Arc::new(
                beam_domain::repositories::library::in_memory::InMemoryLibraryRepository::default(),
            ),
            files: Arc::new(InMemoryFileRepository::default()),
            shows: Arc::new(InMemoryShowRepository::default()),
            chapters: Arc::new(
                beam_domain::repositories::chapter::in_memory::InMemoryChapterRepository::default(),
            ),
            markers: Arc::new(
                beam_domain::repositories::markers::in_memory::InMemoryMarkerRepository::default(),
            ),
            fingerprinter: Arc::new(beam_index::services::FakeAudioFingerprinter::default()),
            clock: Arc::new(beam_domain::services::RealClock),
        },
    ))
}

/// Every seam at once. The three wrappers above name the one they vary.
pub(crate) fn make_app_state_full(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
    clock: Arc<dyn beam_domain::services::Clock>,
    probe: Arc<dyn crate::services::health::DependencyProbe>,
    metrics: Option<metrics_exporter_prometheus::PrometheusHandle>,
) -> AppState {
    make_app_state_with_telemetry(adjust, clock, probe, metrics, idle_library_report())
}

/// [`make_app_state_with_telemetry`] with the playback telemetry service
/// chosen too.
pub(crate) fn make_app_state_with_playback_telemetry(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
    clock: Arc<dyn beam_domain::services::Clock>,
    playback_telemetry: Arc<PlaybackTelemetryService>,
) -> AppState {
    make_app_state_with_services(
        adjust,
        clock,
        Arc::new(InMemoryDependencyProbe::healthy()),
        None,
        idle_library_report(),
        playback_telemetry,
        Arc::new(NoopEnrichmentProvider),
    )
}

/// [`make_app_state_full`] with the library report chosen too.
pub(crate) fn make_app_state_with_telemetry(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
    clock: Arc<dyn beam_domain::services::Clock>,
    probe: Arc<dyn crate::services::health::DependencyProbe>,
    metrics: Option<metrics_exporter_prometheus::PrometheusHandle>,
    telemetry: Arc<LibraryReportService>,
) -> AppState {
    make_app_state_with_services(
        adjust,
        clock,
        probe,
        metrics,
        telemetry,
        idle_playback_telemetry(),
        Arc::new(NoopEnrichmentProvider),
    )
}

/// [`make_app_state`] over the enrichment provider `provider`: its stores
/// are `state.services`' own, so a test acts through the routes and reads
/// back through the repositories.
pub(crate) fn make_app_state_with_enrichment(provider: Arc<dyn EnrichmentProvider>) -> AppState {
    make_app_state_with_services(
        |_| {},
        Arc::new(beam_domain::services::RealClock),
        Arc::new(InMemoryDependencyProbe::healthy()),
        None,
        idle_library_report(),
        idle_playback_telemetry(),
        provider,
    )
}

/// People search and filmographies over an empty people store, reading the
/// titles a credit names from `movies` and `shows`.
pub(crate) fn idle_people(
    movies: Arc<dyn beam_domain::repositories::MovieRepository>,
    shows: Arc<dyn beam_domain::repositories::ShowRepository>,
) -> Arc<crate::services::people::PeopleService> {
    Arc::new(crate::services::people::PeopleService::new(
        Arc::new(beam_domain::repositories::person::in_memory::InMemoryPersonRepository::default()),
        movies,
        shows,
    ))
}

/// The real playback service over empty in-memory stores, for a test that
/// needs one to build another service over and exercises neither.
fn idle_playback() -> Arc<dyn PlaybackService> {
    let files = Arc::new(InMemoryFileRepository::default());
    let movies = Arc::new(InMemoryMovieRepository::with_files(files.clone()));
    let shows = Arc::new(InMemoryShowRepository::with_files(files.clone()));
    in_memory_playback(
        Arc::new(beam_domain::services::RealClock),
        files,
        movies,
        shows,
    )
}

/// Collections over empty stores, for a test that exercises no collection
/// route.
pub(crate) fn unused_collections() -> Arc<crate::services::collections::CollectionService> {
    idle_collections(Arc::new(StubMetadataService), idle_playback())
}

/// Collections over an empty collection store.
pub(crate) fn idle_collections(
    metadata: Arc<dyn MetadataService>,
    playback: Arc<dyn PlaybackService>,
) -> Arc<crate::services::collections::CollectionService> {
    Arc::new(crate::services::collections::CollectionService::new(
        Arc::new(
            beam_domain::repositories::collection::in_memory::InMemoryCollectionRepository::default(
            ),
        ),
        metadata,
        playback,
    ))
}

/// Access policies over `movies`, `shows` and `files`, nobody restricted
/// until a test replaces a policy through the returned service.
pub(crate) fn access_over(
    movies: Arc<dyn beam_domain::repositories::MovieRepository>,
    shows: Arc<dyn beam_domain::repositories::ShowRepository>,
    files: Arc<dyn beam_domain::repositories::FileRepository>,
) -> Arc<crate::services::access::AccessService> {
    Arc::new(crate::services::access::AccessService::new(
        crate::services::access::AccessRepositories {
            policies: Arc::new(
                beam_domain::repositories::access_policy::in_memory::InMemoryAccessPolicyRepository::default(),
            ),
            movies,
            shows,
            files,
        },
    ))
}

/// Access policies over empty stores, for a test that restricts nobody: an
/// unrestricted policy reads no title.
pub(crate) fn open_access() -> Arc<crate::services::access::AccessService> {
    access_over(
        Arc::new(InMemoryMovieRepository::default()),
        Arc::new(InMemoryShowRepository::default()),
        Arc::new(InMemoryFileRepository::default()),
    )
}

/// No title reported, and a real store to report one in.
pub(crate) fn idle_title_reports() -> Arc<dyn beam_domain::repositories::TitleReportRepository> {
    Arc::new(
        beam_domain::repositories::title_report::in_memory::InMemoryTitleReportRepository::with_clock(
            Arc::new(beam_domain::services::RealClock),
        ),
    )
}

/// Language preferences nobody has set: every user has the defaults until a
/// test replaces theirs.
pub(crate) fn idle_language_preferences()
-> Arc<dyn beam_domain::repositories::LanguagePreferenceRepository> {
    Arc::new(
        beam_domain::repositories::language_preferences::in_memory::InMemoryLanguagePreferenceRepository::default(),
    )
}

/// [`make_app_state`] with `preferences` as its language preference store,
/// every other seam shared.
pub(crate) fn state_with_language_preferences(
    preferences: Arc<dyn beam_domain::repositories::LanguagePreferenceRepository>,
) -> AppState {
    state_with(|services| services.language_preferences = preferences)
}

/// [`make_app_state`] with whichever seams `adjust` replaces -- a store that
/// fails, say, to drive a route's NFR-205 path -- every other one shared.
pub(crate) fn state_with(adjust: impl FnOnce(&mut AppServices)) -> AppState {
    let base = make_app_state();
    let mut services = base.services.clone();
    adjust(&mut services);
    AppState::new(base.config.clone(), services, base.probe.clone(), None)
}

/// A session for a user nobody stored, issued straight into `state`'s session
/// store. Enough for any route that needs only a signed-in caller: such a
/// route reads no user row.
pub(crate) async fn signed_in(state: &AppState) -> String {
    state
        .services
        .session_store
        .create(
            &beam_auth::utils::session_store::SessionData {
                user_id: uuid::Uuid::new_v4().to_string(),
                device_hash: "test-device".to_owned(),
                ip: "127.0.0.1".to_owned(),
                ..beam_auth::utils::session_store::SessionData::default()
            },
            86_400,
            86_400,
        )
        .await
        .expect("the in-memory session store issues a session")
}

/// Presents a session on every request a [`TestClient`](kynos::test::TestClient)
/// sends.
///
/// The cookie travels as the client's default `Cookie` field, so a test names
/// the session once rather than on every request. A request that sets its own
/// cookie with `.cookie(..)` replaces that field whole -- the session is not
/// sent alongside it -- so a test that needs a second identity, or none,
/// builds its own client instead.
///
/// The cookie's name is spelled out rather than read from
/// [`SESSION_COOKIE`](crate::routes::session_auth::SESSION_COOKIE): the name
/// is part of the wire contract, and a test that followed the constant would
/// not notice it change.
pub(crate) trait WithSession: Sized {
    /// This client, presenting `token` as the `__Host-beam_session` cookie:
    /// the name every deployment accepts, whatever `BEAM_COOKIE_SECURE` says
    /// (ADR-0023).
    #[must_use]
    fn with_session(self, token: &str) -> Self;
}

impl<C> WithSession for kynos::test::TestClient<C> {
    fn with_session(self, token: &str) -> Self {
        self.with_default_header("cookie", &format!("__Host-beam_session={token}"))
    }
}

/// The served router over `state`, signed in through [`signed_in`]: the
/// client every route needing only a signed-in caller is driven through.
pub(crate) async fn signed_in_client(state: AppState) -> kynos::test::TestClient<AppState> {
    let token = signed_in(&state).await;
    served_client(state).with_session(&token)
}

/// What a store reports when the database is unreachable.
pub(crate) fn outage() -> sea_orm::DbErr {
    sea_orm::DbErr::Custom("store unavailable".to_owned())
}

/// The served router over `state`.
pub(crate) fn served_client(state: AppState) -> kynos::test::TestClient<AppState> {
    kynos::test::TestClient::new(
        crate::routes::create_router(&crate::bootstrap::AllowedOrigins::none())
            .build(state)
            .expect("the served router describes itself"),
    )
}

/// Subtitle delivery over an empty index: every lookup is a miss.
pub(crate) fn idle_subtitles() -> Arc<dyn crate::services::subtitle::SubtitleService> {
    Arc::new(crate::services::subtitle::DbSubtitleService::new(
        Arc::new(beam_domain::repositories::library::in_memory::InMemoryLibraryRepository::default()),
        Arc::new(InMemoryFileRepository::default()),
        Arc::new(
            beam_domain::repositories::sidecar_subtitle::in_memory::InMemorySidecarSubtitleRepository::default(),
        ),
    ))
}

/// Every seam, both telemetry services included.
fn make_app_state_with_services(
    adjust: impl FnOnce(&mut crate::config::ServerConfig),
    clock: Arc<dyn beam_domain::services::Clock>,
    probe: Arc<dyn crate::services::health::DependencyProbe>,
    metrics: Option<metrics_exporter_prometheus::PrometheusHandle>,
    telemetry: Arc<LibraryReportService>,
    playback_telemetry: Arc<PlaybackTelemetryService>,
    enrichment_provider: Arc<dyn EnrichmentProvider>,
) -> AppState {
    let services = services_over(
        clock.clone(),
        telemetry,
        playback_telemetry,
        enrichment_provider,
    );

    let config = crate::config::ServerConfig {
        video_dir: PathBuf::from("/tmp"),
        data_dir: PathBuf::from("/tmp"),
        database_url: "postgres://unused:unused@localhost/unused".to_string(),
        watch_enabled: false,
        anilist_enabled: false,
        cookie_secure: Some(false),
        ..Default::default()
    };

    let mut config = config;
    adjust(&mut config);

    AppState::with_clock(config, services, probe, clock, metrics)
}

/// The services of [`make_app_state`]: every one a stub or an idle in-memory
/// fake, on the real clock. A fixture that wires a few seams of its own and
/// needs none of the rest writes `AppServices { library, ..idle_services() }`.
pub(crate) fn idle_services() -> AppServices {
    services_over(
        Arc::new(beam_domain::services::RealClock),
        idle_library_report(),
        idle_playback_telemetry(),
        Arc::new(NoopEnrichmentProvider),
    )
}

/// The one place the test suite spells out every [`AppServices`] field.
/// Fixtures vary it with struct-update syntax over [`idle_services`] or over
/// a `make_app_state*` state's `services.clone()`.
fn services_over(
    clock: Arc<dyn beam_domain::services::Clock>,
    telemetry: Arc<LibraryReportService>,
    playback_telemetry: Arc<PlaybackTelemetryService>,
    enrichment_provider: Arc<dyn EnrichmentProvider>,
) -> AppServices {
    let notification = Arc::new(InMemoryNotificationService::new());
    let admin_log: Arc<dyn AdminLogRepository> = Arc::new(InMemoryAdminLogRepository::default());

    let file_repo = Arc::new(InMemoryFileRepository::default());
    let movie_repo = Arc::new(InMemoryMovieRepository::default());
    let show_repo = Arc::new(InMemoryShowRepository::default());
    let playback = in_memory_playback(
        clock.clone(),
        file_repo.clone(),
        movie_repo.clone(),
        show_repo.clone(),
    );
    let artwork = cold_artwork_cache();
    let library_repo = Arc::new(
        beam_domain::repositories::library::in_memory::InMemoryLibraryRepository::default(),
    );
    let enrichment_repo = Arc::new(
        beam_domain::repositories::enrichment::in_memory::InMemoryEnrichmentStateRepository::over_titles(
            movie_repo.clone(),
            show_repo.clone(),
        ),
    );
    let enrichment_control = enrichment_control(
        movie_repo.clone(),
        show_repo.clone(),
        enrichment_repo.clone(),
        file_repo.clone(),
        library_repo.clone(),
        enrichment_provider,
        admin_log.clone(),
    );

    let metadata: Arc<dyn MetadataService> = Arc::new(StubMetadataService);
    let collections = idle_collections(metadata.clone(), playback.clone());
    AppServices {
        access: open_access(),
        library: Arc::new(StubLibraryService),
        metadata,
        subtitles: idle_subtitles(),
        notification,
        admin_log,
        user_repo: Arc::new(InMemoryUserRepository::default()),
        language_preferences: idle_language_preferences(),
        upload_limits: Arc::new(
            beam_domain::repositories::upload_limits::in_memory::InMemoryUploadLimitsRepository::default(),
        ),
        title_reports: idle_title_reports(),
        playback,
        genre_repo: Arc::new(
            beam_domain::repositories::genre::in_memory::InMemoryGenreRepository::default(),
        ),
        library_repo,
        file_repo,
        enrichment_repo,
        enrichment_control,
        people: idle_people(movie_repo.clone(), show_repo.clone()),
        collections,
        movie_repo,
        show_repo,
        artwork,
        session_store: Arc::new(InMemorySessionStore::default()),
        oidc_client: Arc::new(NotConfiguredOidcClient::new("not used in routing tests")),
        pending_auth_store: Arc::new(InMemoryPendingAuthStore::default()),
        device_auth_store: Arc::new(
            beam_auth::utils::device_auth_store::in_memory::InMemoryDeviceAuthStore::default(),
        ),
        app_login_store: Arc::new(
            beam_auth::utils::app_login_store::in_memory::InMemoryAppLoginStore::default(),
        ),
        oidc_config: OidcRuntimeConfig {
            web_url: "http://localhost:5173".to_string(),
            cookie_secure: false,
            admin_claim: None,
            admin_value: None,
            session_idle_days: 14,
            session_max_days: 60,
        },
        watch_status: Arc::new(beam_index::services::watch_status::WatchStatus::new()),
        telemetry,
        playback_telemetry,
        trickplay: idle_trickplay(),
        release_check: Arc::new(crate::services::release_check::ReleaseCheck::new(
            None,
            Arc::new(beam_domain::services::RealClock),
            crate::services::release_check::ReleaseCheck::running_version(),
        )),
        markers: idle_markers(),
        stacks_link: None,
    }
}

/// What a test's local `DebuggingRecorder` holds, read back by name and
/// exact label set.
///
/// Every reader returns `None` for a metric that was never recorded under
/// those labels, so "not counted" and "counted zero times" stay apart.
///
/// Taking one drains the recorder: a counter or a gauge reads as its change
/// since the previous `Recorded` of the same recorder, and a histogram as the
/// samples recorded since. So a test takes one per phase and reads every
/// metric of that phase from it.
pub(crate) struct Recorded(
    Vec<(
        metrics_util::CompositeKey,
        Option<metrics::Unit>,
        Option<metrics::SharedString>,
        metrics_util::debugging::DebugValue,
    )>,
);

impl Recorded {
    /// Everything `snapshotter`'s recorder holds now.
    pub(crate) fn of(snapshotter: &metrics_util::debugging::Snapshotter) -> Self {
        Self(snapshotter.snapshot().into_vec())
    }

    fn find(
        &self,
        name: &str,
        labels: &[(&str, &str)],
    ) -> Option<&metrics_util::debugging::DebugValue> {
        let mut expected = labels.to_vec();
        expected.sort_unstable();
        self.0.iter().find_map(|(key, _, _, value)| {
            let key = key.key();
            let mut actual: Vec<(&str, &str)> =
                key.labels().map(|l| (l.key(), l.value())).collect();
            actual.sort_unstable();
            (key.name() == name && actual == expected).then_some(value)
        })
    }

    /// The counter `name` carrying exactly `labels`.
    pub(crate) fn counter(&self, name: &str, labels: &[(&str, &str)]) -> Option<u64> {
        match self.find(name, labels)? {
            metrics_util::debugging::DebugValue::Counter(count) => Some(*count),
            _ => None,
        }
    }

    /// The gauge `name` carrying exactly `labels`.
    pub(crate) fn gauge(&self, name: &str, labels: &[(&str, &str)]) -> Option<f64> {
        match self.find(name, labels)? {
            metrics_util::debugging::DebugValue::Gauge(value) => Some(value.into_inner()),
            _ => None,
        }
    }

    /// The samples of histogram `name` carrying exactly `labels`.
    pub(crate) fn histogram(&self, name: &str, labels: &[(&str, &str)]) -> Option<Vec<f64>> {
        match self.find(name, labels)? {
            metrics_util::debugging::DebugValue::Histogram(samples) => {
                Some(samples.iter().map(|sample| sample.into_inner()).collect())
            }
            _ => None,
        }
    }
}
