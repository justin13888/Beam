use sea_orm::{DatabaseConnection, DbErr};
use std::ops::Deref;
use std::sync::Arc;
use std::time::{Duration, Instant};

use beam_auth::utils::oidc_config::OidcRuntimeConfig;
use beam_auth::utils::{
    app_login_store::{AppLoginStore, SqlAppLoginStore},
    device_auth_store::{DeviceAuthStore, SqlDeviceAuthStore},
    oidc::{NotConfiguredOidcClient, OidcClient, OidcSettings, RefreshingOidcClient},
    pending_auth_store::{PendingAuthStore, SqlPendingAuthStore},
    repository::{SqlUserRepository, UserRepository},
    session_store::{PgSessionStore, SessionStore},
};
use beam_domain::providers::artwork::ArtworkFetcher;
use beam_domain::providers::enrichment::{EnrichmentProvider, NoopEnrichmentProvider};
use beam_domain::repositories::{
    AdminLogRepository, LanguagePreferenceRepository, TitleReportRepository, UploadLimitsRepository,
};
use beam_domain::services::Clock;
use beam_index::providers::artwork::{ArtworkFetchLimits, ReqwestArtworkFetcher};
use beam_index::providers::cameo::{CameoEnrichmentProvider, CameoWiringConfig};
use beam_index::providers::composite::CompositeEnrichmentProvider;
use beam_index::providers::telemetry::ReqwestTelemetrySink;
use beam_index::providers::tvdb::{TvdbEnrichmentProvider, TvdbWiringConfig};
use beam_index::runtime::LibraryWatches;
use beam_index::services::enrichment::control::{EnrichmentControl, EnrichmentControlDeps};
use beam_index::services::enrichment::{EnrichmentPolicy, MetadataEnrichmentService};
use beam_index::services::hash::{HashConfig, LocalHashService};
use beam_index::services::index::{IndexService, LocalIndexService};
use beam_index::services::media_info::LocalMediaInfoService;
use beam_index::services::notification::{LocalNotificationService, NotificationService};
use beam_index::services::watch_status::WatchStatus;
use metrics_exporter_prometheus::PrometheusHandle;

use crate::{
    config::ServerConfig,
    services::{
        access::{AccessRepositories, AccessService},
        admin_users::{AdminUserDependencies, AdminUserService},
        artwork::{ArtworkCache, ArtworkCacheConfig},
        bandwidth::UploadBudget,
        collections::CollectionService,
        health::DependencyProbe,
        library::{
            LibraryService, LibraryServiceDependencies, LocalLibraryService, OsPathValidator,
            audit_existing_roots,
        },
        live::LiveState,
        markers::{MarkerDependencies, MarkerService},
        media_grant::MediaGrantSigner,
        metadata::{DbMetadataService, MetadataRepositories, MetadataService},
        people::PeopleService,
        playback::{DbPlaybackService, PlaybackRepositories, PlaybackService},
        playback_telemetry::PlaybackTelemetryService,
        release_check::ReleaseCheck,
        sources::{SourceCatalog, SourceRepositories},
        stacks_link::StacksLink,
        stream_cache::BoundedStreamGrantCache,
        subtitle::{DbSubtitleService, SubtitleService},
        telemetry::LibraryReportService,
        trickplay::{OsFreeSpace, TrickplayDependencies, TrickplayService},
        watch_together::WatchTogether,
    },
};

#[derive(Clone, Debug)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

#[derive(Debug)]
pub struct AppStateInner {
    pub config: ServerConfig,
    pub services: AppServices,
    /// Deep-health dependency probe backing `GET /v1/health`.
    pub probe: Arc<dyn DependencyProbe>,
    /// Monotonic process-start instant, captured when the state is built.
    /// Surfaced as `uptime_secs` by the health endpoint and by the admin
    /// status endpoint.
    pub start_instant: Instant,
    /// The clock `uptime_secs` measures against. Injected so a test can move
    /// time: with `Instant::now()` read directly, uptime is always ~0 and no
    /// assertion about it can fail.
    clock: Arc<dyn Clock>,
    /// The Prometheus handle `GET /metrics` renders, present only when
    /// `BEAM_ENABLE_METRICS=true` installed a recorder at startup. Carried on
    /// the state rather than passed to `create_router` so the router's shape --
    /// and therefore the exported description -- does not depend on
    /// configuration.
    metrics: Option<PrometheusHandle>,
    /// What a restart forgets: the media-grant key, the running streams, the
    /// logout tokens used.
    pub live: LiveState,
    /// The rooms people watch together in, which a restart forgets too.
    pub watch_together: Arc<WatchTogether>,
}

impl AppState {
    /// The state the server runs on: an administrator's stored upload limits
    /// replace the configured ones. The only constructor outside this crate, so
    /// a server cannot start without them.
    ///
    /// # Errors
    ///
    /// The stored limits cannot be read.
    pub async fn start(
        config: ServerConfig,
        services: AppServices,
        probe: Arc<dyn DependencyProbe>,
        clock: Arc<dyn Clock>,
        metrics: Option<PrometheusHandle>,
    ) -> Result<Self, DbErr> {
        let state = Self::with_clock(config, services, probe, clock, metrics);
        let stored = state.services.upload_limits.as_ref();
        state.live.uploads.restore(stored).await?;
        Ok(state)
    }

    #[cfg(test)]
    pub(crate) fn new(
        config: ServerConfig,
        services: AppServices,
        probe: Arc<dyn DependencyProbe>,
        metrics: Option<PrometheusHandle>,
    ) -> Self {
        let clock = Arc::new(beam_domain::services::RealClock);
        Self::with_clock(config, services, probe, clock, metrics)
    }

    pub(crate) fn with_clock(
        config: ServerConfig,
        services: AppServices,
        probe: Arc<dyn DependencyProbe>,
        clock: Arc<dyn Clock>,
        metrics: Option<PrometheusHandle>,
    ) -> Self {
        let uploads = UploadBudget::configured_by(&config, clock.clone());
        Self {
            inner: Arc::new(AppStateInner {
                config,
                services,
                probe,
                start_instant: clock.monotonic(),
                live: LiveState::new(clock.clone(), uploads),
                watch_together: Arc::new(WatchTogether::new(clock.clone())),
                clock,
                metrics,
            }),
        }
    }

    /// The clock every time-dependent policy reads.
    ///
    /// Exposed because the rate limiter is now a Kynos `RateLimitPolicy`, which
    /// receives `&AppState` at check time rather than owning a clock handed to
    /// its constructor. The seam is unchanged; only where it is read from moved.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.inner.clock
    }

    /// The signer of this process's media grants (ADR-0022).
    pub fn media_grants(&self) -> &MediaGrantSigner {
        &self.inner.live.media_grants
    }

    /// The Prometheus handle, or `None` when no recorder was installed.
    pub fn metrics(&self) -> Option<&PrometheusHandle> {
        self.inner.metrics.as_ref()
    }

    /// Whole seconds elapsed since the process built its state.
    pub fn uptime_secs(&self) -> u64 {
        self.inner
            .clock
            .monotonic()
            .saturating_duration_since(self.inner.start_instant)
            .as_secs()
    }
}

impl Deref for AppState {
    type Target = AppStateInner;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

// ── Dependency injection ─────────────────────────────────────────────────────

/// The auth dependencies the OIDC handlers reach for individually, and the
/// admin log they record sign-in outcomes in.
///
/// Written out rather than derived: `AppState` keeps its fields behind
/// `AppStateInner`, and `#[derive(Provider)]` needs public fields on the
/// context itself. Each one mirrors an `affix_state::inject` hoop the Salvo
/// router used to mount, with the difference that asking for something absent
/// is now a compile error rather than a 500.
macro_rules! provides_service {
    ($($ty:ty => $field:ident),+ $(,)?) => {
        $(
            impl kynos::di::Provides<$ty> for AppState {
                fn provide(&self) -> $ty {
                    self.services.$field.clone()
                }
            }
        )+
    };
}

provides_service! {
    Arc<dyn UserRepository> => user_repo,
    Arc<dyn SessionStore> => session_store,
    Arc<dyn OidcClient> => oidc_client,
    Arc<dyn PendingAuthStore> => pending_auth_store,
    Arc<dyn DeviceAuthStore> => device_auth_store,
    Arc<dyn AppLoginStore> => app_login_store,
    Arc<dyn AdminLogRepository> => admin_log,
}

impl kynos::di::Provides<OidcRuntimeConfig> for AppState {
    fn provide(&self) -> OidcRuntimeConfig {
        self.services.oidc_config.clone()
    }
}

/// Every field is shared (`Arc`) or plain configuration, so a clone is a
/// second handle onto the same services -- which is what lets a test fixture
/// swap a few of them and keep the rest (`AppServices { x, ..base.clone() }`).
#[derive(Debug, Clone)]
pub struct AppServices {
    /// Which libraries and content ratings each user may see (issue #263),
    /// applied by every route that reads or delivers a title. Built with a
    /// short-lived cache of file-delivery grants (issue #462); see
    /// [`crate::services::stream_cache`].
    pub access: Arc<AccessService>,
    pub library: Arc<dyn LibraryService>,
    pub metadata: Arc<dyn MetadataService>,
    /// Sidecar subtitle delivery, as stored and as WebVTT (issue #189).
    pub subtitles: Arc<dyn SubtitleService>,
    pub notification: Arc<dyn NotificationService>,
    pub admin_log: Arc<dyn AdminLogRepository>,
    pub user_repo: Arc<dyn UserRepository>,
    /// Each user's audio and subtitle languages (issue #264), read by the
    /// sources route to name each source's default tracks.
    pub language_preferences: Arc<dyn LanguagePreferenceRepository>,
    /// The upload limits an administrator set (issue #691).
    pub upload_limits: Arc<dyn UploadLimitsRepository>,
    /// What viewers reported wrong with titles (issue #753).
    pub title_reports: Arc<dyn TitleReportRepository>,
    pub playback: Arc<dyn PlaybackService>,
    /// Distinct genre catalog, backing `GET /v1/genres`. Shared with the
    /// enrichment service, which populates it as titles are enriched.
    pub genre_repo: Arc<dyn beam_domain::repositories::GenreRepository>,
    /// Raw repositories the admin status endpoint (`GET /v1/admin/status`)
    /// reads its counts from directly, following the `genre_repo` precedent
    /// (issue #85). Shared with the library/index/enrichment services.
    pub library_repo: Arc<dyn beam_domain::repositories::LibraryRepository>,
    pub file_repo: Arc<dyn beam_domain::repositories::FileRepository>,
    pub enrichment_repo: Arc<dyn beam_domain::repositories::EnrichmentStateRepository>,
    /// An administrator's control of enrichment (issue #185): the list by
    /// status, candidates, fix-match, field locks, and refreshes.
    pub enrichment_control: Arc<EnrichmentControl>,
    /// Read directly by the artwork endpoint, which resolves a title id to the
    /// provider URL enrichment stored on it. Same precedent as the repositories
    /// above; shared with the metadata and playback services.
    pub movie_repo: Arc<dyn beam_domain::repositories::MovieRepository>,
    pub show_repo: Arc<dyn beam_domain::repositories::ShowRepository>,
    /// People search and filmographies (issue #261), and the portrait URL
    /// the artwork endpoint fetches a person's portrait from.
    pub people: Arc<PeopleService>,
    /// Provider collections (issue #262), and the art URL the artwork
    /// endpoint fetches a collection's art from.
    pub collections: Arc<CollectionService>,
    /// Poster and backdrop art, served by Beam rather than by a provider CDN
    /// (ADR-0015). Concrete rather than a trait object: its two boundaries --
    /// the network and the database -- already have seams, and the repository
    /// tests filesystem code against a real `TempDir` rather than a fake.
    pub artwork: Arc<ArtworkCache>,
    /// Backs the session cookie -- the only credential the server
    /// issues (see ADR-0003/ADR-0005).
    pub session_store: Arc<dyn SessionStore>,
    pub oidc_client: Arc<dyn OidcClient>,
    pub pending_auth_store: Arc<dyn PendingAuthStore>,
    /// In-flight device logins for clients with no browser (ADR-0017).
    pub device_auth_store: Arc<dyn DeviceAuthStore>,
    /// Apps' sign-ins the identity provider vouched for and the app has yet to
    /// collect (ADR-0024).
    pub app_login_store: Arc<dyn AppLoginStore>,
    pub oidc_config: OidcRuntimeConfig,
    /// How the filesystem watcher observes each library. Written by the
    /// background indexing runtime (`main` hands it this instance), read by
    /// the admin status endpoint.
    pub watch_status: Arc<WatchStatus>,
    /// The opt-in anonymous library report (issue #93): previewed by
    /// `GET /v1/admin/telemetry/library`, and run on its weekly schedule by
    /// `main` only when `BEAM_TELEMETRY_URL` is set.
    pub telemetry: Arc<LibraryReportService>,
    /// Operator-local playback telemetry (issue #143): counted by
    /// `POST /v1/telemetry/playback` when `BEAM_PLAYBACK_TELEMETRY_ENABLED`
    /// is on, read by `GET /v1/admin/telemetry/playback`, and pruned daily by
    /// the retention loop `main` always runs.
    pub playback_telemetry: Arc<PlaybackTelemetryService>,
    /// Scrub-preview sheets (issue #265): made in the background by the
    /// pass loop `main` always runs, located by
    /// `GET /v1/files/{file_id}/trickplay/{sheet}`.
    pub trickplay: Arc<TrickplayService>,
    /// Whether a newer release is out, where the operator allowed asking.
    pub release_check: Arc<ReleaseCheck>,
    /// Skip markers Beam keeps for each file (issue #332): set and cleared
    /// by `/v1/admin/files/{file_id}/markers`, and detected in the
    /// background by the pass loop `main` always runs.
    pub markers: Arc<MarkerService>,
    /// The Stacks server the operator connected (ADR-0030), if any, and the
    /// links between accounts here and there (issue #725).
    pub stacks_link: Option<Arc<StacksLink>>,
}

/// What [`AppServices::build`] builds: the services, and what the process
/// entry point needs besides to spawn beam-index's background tasks.
#[derive(Debug)]
pub struct BuiltServices {
    pub services: AppServices,
    /// The concrete indexer, for `beam_index::runtime`: the background tasks
    /// need methods beyond the narrow `IndexService` on `services.library`.
    pub index_service: Arc<LocalIndexService>,
    /// Likewise the concrete enrichment service, for its sweep loop.
    pub enrichment_service: Arc<MetadataEnrichmentService>,
    /// The filesystem watcher, shared by the background tasks and by the
    /// library service, which tells it about created and deleted libraries
    /// (issue #180).
    pub library_watches: Arc<LibraryWatches>,
}

impl AppServices {
    /// An administrator's operations on accounts, over this instance's user,
    /// session, access and library stores.
    ///
    /// Built per call rather than kept as a field: it owns nothing but those
    /// four handles, and deriving it means a fixture that swaps one of them
    /// cannot leave the service reading a stale copy.
    pub fn admin_users(&self) -> AdminUserService {
        AdminUserService::new(AdminUserDependencies {
            users: self.user_repo.clone(),
            sessions: self.session_store.clone(),
            access: self.access.clone(),
            libraries: self.library_repo.clone(),
        })
    }

    /// Build the application's services, and beside them what the process
    /// entry point needs to spawn beam-index's background scan, watch and
    /// enrichment tasks (see [`BuiltServices`]). Test fixtures that only
    /// need an `AppServices` (not a real indexer) are unaffected by these.
    ///
    /// `clock` is the one the caller also hands [`AppState::with_clock`], so
    /// every time-dependent service in the process -- the indexer's scan
    /// stamps and missing-file grace, enrichment, the artwork cache -- reads
    /// the same injected seam.
    pub async fn build(
        config: &ServerConfig,
        db: Arc<DatabaseConnection>,
        clock: Arc<dyn Clock>,
    ) -> eyre::Result<BuiltServices> {
        let hash_config = HashConfig::default();

        // Create repository implementations
        let library_repo = Arc::new(beam_index::repositories::SqlLibraryRepository::new(
            db.clone(),
        ));
        let file_repo: Arc<dyn beam_domain::repositories::FileRepository> =
            Arc::new(beam_index::repositories::SqlFileRepository::new(db.clone()));

        // Canonical, because library roots are compared against it component
        // by component. `main` has already created it, so failing to resolve
        // it is fatal rather than a check silently skipped.
        let data_dir = config.data_dir.canonicalize().map_err(|e| {
            eyre::eyre!(
                "failed to resolve BEAM_DATA_DIR {}: {e}",
                config.data_dir.display()
            )
        })?;
        // Before anything writes under the data directory (the artwork cache
        // below): a data directory inside a library is refused here, because
        // registration can only refuse the library side of that overlap.
        audit_existing_roots(library_repo.as_ref(), &data_dir).await?;
        let movie_repo: Arc<dyn beam_domain::repositories::MovieRepository> = Arc::new(
            beam_index::repositories::SqlMovieRepository::new(db.clone()),
        );
        let show_repo: Arc<dyn beam_domain::repositories::ShowRepository> =
            Arc::new(beam_index::repositories::SqlShowRepository::new(db.clone()));
        let stream_repo: Arc<dyn beam_domain::repositories::MediaStreamRepository> = Arc::new(
            beam_index::repositories::SqlMediaStreamRepository::new(db.clone()),
        );
        let user_repo: Arc<dyn UserRepository> = Arc::new(SqlUserRepository::new(db.clone()));
        let admin_log_repo: Arc<dyn AdminLogRepository> = Arc::new(
            beam_index::repositories::SqlAdminLogRepository::new(db.clone()),
        );
        let enrichment_repo: Arc<dyn beam_domain::repositories::EnrichmentStateRepository> =
            Arc::new(
                beam_index::repositories::SqlEnrichmentStateRepository::with_seams(
                    db.clone(),
                    clock.clone(),
                    Arc::new(beam_domain::services::UuidGenerator),
                ),
            );
        let genre_repo: Arc<dyn beam_domain::repositories::GenreRepository> = Arc::new(
            beam_index::repositories::SqlGenreRepository::new(db.clone()),
        );
        let person_repo: Arc<dyn beam_domain::repositories::PersonRepository> = Arc::new(
            beam_index::repositories::SqlPersonRepository::new(db.clone()),
        );
        let collection_repo: Arc<dyn beam_domain::repositories::CollectionRepository> = Arc::new(
            beam_index::repositories::SqlCollectionRepository::new(db.clone()),
        );
        let watch_state_repo: Arc<dyn beam_domain::repositories::WatchStateRepository> = Arc::new(
            beam_index::repositories::SqlWatchStateRepository::with_clock(
                db.clone(),
                clock.clone(),
            ),
        );
        let playback_telemetry_repo: Arc<
            dyn beam_domain::repositories::PlaybackTelemetryRepository,
        > = Arc::new(beam_index::repositories::SqlPlaybackTelemetryRepository::new(db.clone()));
        let library_shape_repo: Arc<dyn beam_domain::repositories::LibraryShapeRepository> =
            Arc::new(beam_index::repositories::SqlLibraryShapeRepository::new(
                db.clone(),
            ));

        let notification_service = Arc::new(LocalNotificationService::with_seams(
            clock.clone(),
            Arc::new(beam_domain::services::UuidGenerator),
        ));
        let hash_service = Arc::new(LocalHashService::new(hash_config));
        let media_info_service = Arc::new(LocalMediaInfoService::default());

        let session_store: Arc<dyn SessionStore> = Arc::new(PgSessionStore::new(db.clone()));

        let pending_auth_store: Arc<dyn PendingAuthStore> =
            Arc::new(SqlPendingAuthStore::new(db.clone()));

        let device_auth_store: Arc<dyn DeviceAuthStore> =
            Arc::new(SqlDeviceAuthStore::with_clock(db.clone(), clock.clone()));

        let app_login_store: Arc<dyn AppLoginStore> =
            Arc::new(SqlAppLoginStore::with_clock(db.clone(), clock.clone()));

        let oidc_client = connect_oidc(config, clock.clone()).await?;

        let oidc_config = OidcRuntimeConfig {
            web_url: config.web_url.clone(),
            cookie_secure: config.resolved_cookie_secure(),
            admin_claim: config.oidc_admin_claim.clone(),
            admin_value: config.oidc_admin_value.clone(),
            session_idle_days: config.session_idle_days,
            session_max_days: config.session_max_days,
        };

        // Written by the indexer, read by the sources and subtitle routes.
        let sidecar_repo: Arc<dyn beam_domain::repositories::SidecarSubtitleRepository> = Arc::new(
            beam_index::repositories::SqlSidecarSubtitleRepository::new(db.clone()),
        );
        // Written by the indexer at each probe, read by the sources route.
        let chapter_repo: Arc<dyn beam_domain::repositories::ChapterRepository> = Arc::new(
            beam_index::repositories::SqlChapterRepository::new(db.clone()),
        );
        // Written by the trickplay worker, read by the sources and trickplay
        // routes.
        let trickplay_repo: Arc<dyn beam_domain::repositories::TrickplayRepository> = Arc::new(
            beam_index::repositories::SqlTrickplayRepository::new(db.clone()),
        );
        // Written by an administrator and the marker worker, read by the
        // sources route.
        let marker_repo: Arc<dyn beam_domain::repositories::MarkerRepository> = Arc::new(
            beam_index::repositories::SqlMarkerRepository::new(db.clone()),
        );

        let enrichment_provider = build_enrichment_provider(config, clock.clone())?;

        // Built before the indexer, which wakes it when it queues a title.
        let enrichment_service = Arc::new(
            MetadataEnrichmentService::new(
                enrichment_repo.clone(),
                movie_repo.clone(),
                show_repo.clone(),
                genre_repo.clone(),
                person_repo.clone(),
                collection_repo.clone(),
                enrichment_provider.clone(),
                admin_log_repo.clone(),
                notification_service.clone(),
                clock.clone(),
            )
            .with_policy(EnrichmentPolicy {
                batch_size: config.enrich_batch_size,
                min_confidence: config.enrich_min_confidence,
                ..EnrichmentPolicy::default()
            }),
        );

        let index_service = Arc::new(wake_enrichment_from_indexer(
            LocalIndexService::new(
                library_repo.clone(),
                file_repo.clone(),
                movie_repo.clone(),
                show_repo.clone(),
                stream_repo.clone(),
                hash_service.clone(),
                media_info_service.clone(),
                notification_service.clone(),
                admin_log_repo.clone(),
                watch_state_repo.clone(),
            )
            .with_clock(clock.clone())
            .with_path_policy(config.scan_path_policy()?)
            .with_missing_file_grace(config.missing_file_grace())
            .with_settle_window(Duration::from_secs(config.scan_settle_secs))
            .with_enrichment_repo(enrichment_repo.clone())
            .with_sidecar_repo(sidecar_repo.clone())
            .with_chapter_repo(chapter_repo.clone())
            .with_applied_nfo_repo(Arc::new(
                beam_index::repositories::SqlAppliedNfoRepository::new(db.clone()),
            )),
            &enrichment_service,
        ));
        let enrichment_control = Arc::new(EnrichmentControl::new(EnrichmentControlDeps {
            movies: movie_repo.clone(),
            shows: show_repo.clone(),
            states: enrichment_repo.clone(),
            files: file_repo.clone(),
            libraries: library_repo.clone(),
            provider: enrichment_provider,
            admin_log: admin_log_repo.clone(),
            nfo_pins: index_service.clone(),
            worker: enrichment_service.notify_handle(),
        }));

        // One catalogue of a title's ranked files, so the detail's primary
        // source and the source continue-watching falls back to are one.
        let sources = Arc::new(SourceCatalog::new(SourceRepositories {
            movies: movie_repo.clone(),
            files: file_repo.clone(),
            streams: stream_repo.clone(),
            sidecars: sidecar_repo.clone(),
            chapters: chapter_repo.clone(),
            trickplay: trickplay_repo.clone(),
            markers: marker_repo.clone(),
        }));
        let playback_service = Arc::new(DbPlaybackService::new(PlaybackRepositories {
            watch_state: watch_state_repo,
            files: file_repo.clone(),
            movies: movie_repo.clone(),
            shows: show_repo.clone(),
            sources: sources.clone(),
        }));
        let metadata: Arc<dyn MetadataService> =
            Arc::new(DbMetadataService::new(MetadataRepositories {
                movies: movie_repo.clone(),
                shows: show_repo.clone(),
                sources,
                catalog: Arc::new(beam_index::repositories::SqlCatalogRepository::new(
                    db.clone(),
                )),
                genres: genre_repo.clone(),
                people: person_repo.clone(),
                collections: collection_repo.clone(),
            }));
        let collections = Arc::new(CollectionService::new(
            collection_repo,
            metadata.clone(),
            playback_service.clone(),
        ));

        // Artwork is served by Beam, not by a provider CDN (ADR-0015). The
        // cache lives beside the rest of the server's state and is restored
        // from disk here, so a restart after a deploy does not re-fetch a
        // whole library's art. A directory that cannot be read is fatal: the
        // alternative is a server that silently re-fetches every poster on
        // every request.
        let artwork_fetcher: Arc<dyn ArtworkFetcher> =
            Arc::new(ReqwestArtworkFetcher::new(ArtworkFetchLimits {
                timeout: Duration::from_secs(config.artwork_fetch_timeout_secs),
                max_bytes: config.artwork_max_image_bytes,
            })?);
        let artwork = Arc::new(
            ArtworkCache::open(
                ArtworkCacheConfig {
                    root: config.data_dir.join("artwork"),
                    max_bytes: config.artwork_cache_max_bytes,
                    negative_ttl: Duration::from_secs(config.artwork_negative_ttl_secs),
                },
                artwork_fetcher,
                clock.clone(),
            )
            .await?,
        );

        // Beside the artwork cache, under the data directory the audit above
        // proved is inside no library (FR-202).
        let trickplay = Arc::new(
            TrickplayService::new(
                config.data_dir.join("trickplay"),
                TrickplayDependencies {
                    libraries: library_repo.clone(),
                    files: file_repo.clone(),
                    records: trickplay_repo,
                    generator: Arc::new(beam_index::services::LocalTrickplayGenerator),
                    clock: clock.clone(),
                },
            )
            .with_config(config.trickplay, Arc::new(OsFreeSpace)),
        );
        // Writes only to the database: a file's audio is read through its
        // open handle, and nothing is kept on disk (FR-202).
        let markers = MarkerService::new(MarkerDependencies {
            libraries: library_repo.clone(),
            files: file_repo.clone(),
            shows: show_repo.clone(),
            chapters: chapter_repo,
            markers: marker_repo,
            fingerprinter: Arc::new(beam_index::services::LocalAudioFingerprinter),
            clock: clock.clone(),
        })
        .with_config(config.markers);

        let release_source = if config.release_check.enabled {
            let source = beam_index::providers::GitHubReleaseSource::new()?;
            Some(Arc::new(source) as Arc<dyn beam_domain::providers::ReleaseSource>)
        } else {
            None
        };
        let release_check = Arc::new(ReleaseCheck::new(
            release_source,
            clock.clone(),
            ReleaseCheck::running_version(),
        ));
        let telemetry = Arc::new(LibraryReportService::new(
            config.library_report_config(),
            library_shape_repo,
            Arc::new(ReqwestTelemetrySink::new()?),
            clock.clone(),
        ));

        let playback_telemetry = Arc::new(PlaybackTelemetryService::new(
            config.playback_telemetry_config(),
            playback_telemetry_repo,
            file_repo.clone(),
            stream_repo.clone(),
            clock.clone(),
        ));

        // The watcher is built here, not by the background runtime, so the
        // library service can tell it about libraries as they are created
        // and deleted.
        let watch_status = Arc::new(WatchStatus::new());
        let library_watches = Arc::new(LibraryWatches::from_config(
            config.watch_enabled,
            watch_status.clone(),
        ));

        let access = Arc::new(
            AccessService::new(AccessRepositories {
                policies: Arc::new(
                    beam_index::repositories::SqlAccessPolicyRepository::with_clock(
                        db.clone(),
                        clock.clone(),
                    ),
                ),
                movies: movie_repo.clone(),
                shows: show_repo.clone(),
                files: file_repo.clone(),
            })
            .with_stream_grants(Arc::new(BoundedStreamGrantCache::new(clock.clone()))),
        );

        let stacks_link = StacksLink::from_config(
            &config.stacks,
            Arc::new(beam_index::repositories::SqlLinkNonceRepository::new(
                db.clone(),
            )),
            Arc::new(beam_index::repositories::SqlStacksLinkRepository::new(
                db.clone(),
            )),
            user_repo.clone(),
            clock.clone(),
        )?;

        let services = Self {
            access,
            library: Arc::new(LocalLibraryService::new(LibraryServiceDependencies {
                library_repo: library_repo.clone(),
                file_repo: file_repo.clone(),
                video_dir: config.video_dir.clone(),
                data_dir,
                notification_service: notification_service.clone(),
                index_service: index_service.clone() as Arc<dyn IndexService>,
                path_validator: Arc::new(OsPathValidator),
                watch_hook: library_watches.clone(),
            })),
            metadata,
            subtitles: Arc::new(DbSubtitleService::new(
                library_repo.clone(),
                file_repo.clone(),
                sidecar_repo,
            )),
            notification: notification_service,
            admin_log: admin_log_repo,
            user_repo,
            language_preferences: Arc::new(
                beam_index::repositories::SqlLanguagePreferenceRepository::with_clock(
                    db.clone(),
                    clock.clone(),
                ),
            ),
            upload_limits: Arc::new(
                beam_index::repositories::SqlUploadLimitsRepository::with_clock(
                    db.clone(),
                    clock.clone(),
                ),
            ),
            title_reports: Arc::new(
                beam_index::repositories::SqlTitleReportRepository::with_clock(
                    db.clone(),
                    clock.clone(),
                ),
            ),
            playback: playback_service,
            genre_repo,
            library_repo,
            file_repo,
            enrichment_repo,
            enrichment_control,
            people: Arc::new(PeopleService::new(
                person_repo,
                movie_repo.clone(),
                show_repo.clone(),
            )),
            collections,
            movie_repo,
            show_repo,
            artwork,
            session_store,
            oidc_client,
            pending_auth_store,
            device_auth_store,
            app_login_store,
            oidc_config,
            watch_status,
            telemetry,
            playback_telemetry,
            trickplay,
            release_check,
            markers: Arc::new(markers),
            stacks_link,
        };

        Ok(BuiltServices {
            services,
            index_service,
            enrichment_service,
            library_watches,
        })
    }
}

/// The indexer, waking `enrichment`'s worker at the end of each scan or
/// watcher reconcile that queued a title, so a new title is enriched within
/// seconds rather than at the next `BEAM_ENRICH_INTERVAL_SECS` sweep (issue
/// #449). Its own function so a test can hold `build` to it.
pub(crate) fn wake_enrichment_from_indexer(
    index: LocalIndexService,
    enrichment: &MetadataEnrichmentService,
) -> LocalIndexService {
    index.with_enrichment_wake(enrichment.notify_handle())
}

/// The OIDC client `config` asks for.
///
/// With issuer, client id and a credential all set, a [`RefreshingOidcClient`]
/// and the task that keeps it current: an IdP that is down now, or rotates its
/// keys later, needs no restart. One that cannot take the configured client key
/// is an error. Otherwise a client whose every call names what is missing.
pub(crate) async fn connect_oidc(
    config: &ServerConfig,
    clock: Arc<dyn Clock>,
) -> eyre::Result<Arc<dyn OidcClient>> {
    let (Some(issuer), Some(client_id), Some(credential)) = (
        config.oidc_issuer.clone(),
        config.oidc_client_id.clone(),
        config.oidc_credential()?,
    ) else {
        return Ok(Arc::new(NotConfiguredOidcClient::new(
            "OIDC not configured (set BEAM_OIDC_ISSUER, BEAM_OIDC_CLIENT_ID, and BEAM_OIDC_CLIENT_SECRET or BEAM_OIDC_CLIENT_KEY)",
        )));
    };
    let settings = OidcSettings {
        issuer,
        client_id,
        credential,
        redirect_url: config.oidc_redirect_url(),
        scopes: config
            .oidc_scopes
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    };
    let client = Arc::new(RefreshingOidcClient::connect(settings, clock).await?);
    let refreshing = client.clone();
    tokio::spawn(async move { refreshing.run().await });
    Ok(client)
}

/// Decide which [`EnrichmentProvider`] the configuration asks for.
///
/// Extracted from [`AppServices::build`] so the decision can be tested: inside
/// the constructor it sat behind a live database connection, so the whole
/// tree -- including the deliberate asymmetry between an implicit and an
/// explicit `BEAM_METADATA_LANGUAGE` -- was unreachable from any test.
///
/// A real cameo client is built when at least TMDB or AniList is configured;
/// [`NoopEnrichmentProvider`] (every sweep a fast no-op) otherwise -- e.g. a
/// fresh dev environment with no TMDB token set. A build failure is only
/// tolerated (warn + disable enrichment) when the enrichment knobs were left
/// implicit; an explicitly-set `BEAM_METADATA_LANGUAGE` that fails the build
/// (cameo validates the BCP-47 tag at construction) fails startup instead --
/// an explicit knob must never be silently ignored on a headless server,
/// matching the fail-fast precedent of `validate_values` and the
/// cookie-Secure verdict.
///
/// TheTVDB (issue #267) is an adapter of its own over cameo's TheTVDB client:
/// with `BEAM_TVDB_API_KEY` set it is asked after TMDB and AniList.
///
/// Both store the certification of `BEAM_CONTENT_RATING_COUNTRY`.
pub(crate) fn build_enrichment_provider(
    config: &ServerConfig,
    clock: Arc<dyn Clock>,
) -> eyre::Result<Arc<dyn EnrichmentProvider>> {
    let rating_country = config.rating_country()?;
    let built = beam_index::providers::cameo::build_client(
        CameoWiringConfig {
            tmdb_api_token: config.tmdb_api_token.clone(),
            anilist_enabled: config.anilist_enabled,
            metadata_language: config.metadata_language.clone(),
            rating_country,
        },
        clock.clone(),
    );
    let cameo = provider_from_build(built, config.metadata_language.as_deref())?;
    let tvdb = match beam_index::providers::tvdb::build_client(
        TvdbWiringConfig {
            api_key: config.tvdb_api_key.clone(),
            pin: config.tvdb_pin.clone(),
            rating_country,
        },
        clock,
    ) {
        Ok(tvdb) => tvdb,
        Err(e) => {
            // Reported as unavailable in the admin status; the other
            // providers enrich as they would without it.
            tracing::warn!(error = %e, "failed to build the TheTVDB client; TheTVDB enrichment disabled");
            None
        }
    };
    Ok(combine_providers(cameo, tvdb))
}

/// The cameo-backed provider and TheTVDB's, as one: whichever is
/// configured alone, or both in priority order.
fn combine_providers(
    cameo: Arc<dyn EnrichmentProvider>,
    tvdb: Option<TvdbEnrichmentProvider>,
) -> Arc<dyn EnrichmentProvider> {
    match tvdb {
        None => cameo,
        Some(tvdb) if cameo.available_providers().is_empty() => Arc::new(tvdb),
        Some(tvdb) => Arc::new(CompositeEnrichmentProvider::new(vec![
            cameo,
            Arc::new(tvdb),
        ])),
    }
}

/// The decision [`build_enrichment_provider`] makes about a build outcome,
/// separated from making the client.
///
/// Split out because the interesting branch -- a build failure with the
/// language knob left *implicit* -- cannot be produced through
/// `build_client` today: the language tag is the only input it validates. As
/// one function the two cases were indistinguishable to any test, so nothing
/// could tell the fail-fast path from the warn-and-continue one.
pub(crate) fn provider_from_build(
    built: Result<Option<CameoEnrichmentProvider>, cameo::CameoClientError>,
    metadata_language: Option<&str>,
) -> eyre::Result<Arc<dyn EnrichmentProvider>> {
    match built {
        Ok(Some(provider)) => Ok(Arc::new(provider)),
        Ok(None) => Ok(Arc::new(NoopEnrichmentProvider)),
        Err(e) if metadata_language.is_some() => Err(eyre::eyre!(
            "failed to build cameo client with BEAM_METADATA_LANGUAGE={:?}: {e}",
            metadata_language.unwrap_or_default(),
        )),
        Err(e) => {
            tracing::warn!(error = %e, "failed to build cameo client; metadata enrichment disabled");
            Ok(Arc::new(NoopEnrichmentProvider))
        }
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;
