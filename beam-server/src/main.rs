use std::num::NonZeroUsize;
use std::time::Duration;

use eyre::{Result, eyre};
use kynos::server::{Server, error::ServerError, shutdown::Shutdown};
use tracing::info;

use beam_server::bootstrap::AllowedOrigins;
use beam_server::config::ServerConfig;
use beam_server::routes::create_router;

#[tokio::main]
async fn main() -> Result<()> {
    color_eyre::install()?;
    // Before anything is read: whoever makes the key has yet to configure the
    // server with it.
    if std::env::args().nth(1).as_deref() == Some("generate-link-key") {
        print!("{}", beam_server::services::stacks_link::new_link_key()?);
        return Ok(());
    }
    // Load environment variables from .env file if present
    dotenvy::dotenv().ok();

    // Initialize JSON logging
    beam_server::logging::init_tracing();

    info!("Starting beam-server...");

    // Load configuration
    let config = ServerConfig::load_and_validate().map_err(|e| eyre!(e))?;

    info!("Configuration loaded: {:?}", config);
    for warning in
        beam_server::bootstrap::retired_env_warnings(|name| std::env::var_os(name).is_some())
    {
        tracing::warn!("{warning}");
    }

    match beam_server::bootstrap::check_cookie_security(&config) {
        Ok(beam_server::bootstrap::StartupGate::Proceed) => {}
        Ok(beam_server::bootstrap::StartupGate::ProceedWithWarning(warning)) => {
            tracing::warn!("{warning}");
        }
        Err(message) => return Err(eyre!(message)),
    }

    // Ensure the data directory exists (video_dir is validated by config)
    tokio::fs::create_dir_all(&config.data_dir)
        .await
        .map_err(|e| eyre!("Failed to create data directory: {e}"))?;

    // Initialize ffmpeg bindings. Only beam-index's background work uses them
    // -- probing at index time, trickplay sheets and skip-marker detection --
    // and never to answer a request: beam-server itself never
    // transcodes/remuxes and has no direct ffmpeg dependency.
    beam_index::probe::init().map_err(|e| eyre!("Failed to initialize ffmpeg: {e}"))?;

    // Connect to Database
    info!(
        "Connecting to database at {}",
        config.redacted_database_url()
    );
    let db = beam_server::db::connect(&config)
        .await
        .map_err(|e| eyre!("Failed to connect to database after retries: {}", e))?;
    info!("Connected to database");

    // Apply pending migrations. `apply_pending` holds a Postgres advisory lock
    // for the whole batch -- ledger read, ledger install and every migration --
    // so a second process migrating the same database (an overlapping restart,
    // a replaced Kubernetes pod, the `beam-migration` CLI) waits and then finds
    // nothing pending instead of racing this one. All-or-nothing: a failure
    // anywhere in the batch leaves the database at the version the previous
    // image expects.
    if config.auto_migrate {
        let applied = beam_migration::apply_pending::<beam_migration::Migrator>(&db)
            .await
            .map_err(|e| eyre!("Failed to apply database migrations: {e}"))?;
        info!("Database migrations up to date ({applied} applied at startup)");
    } else {
        info!(
            "BEAM_AUTO_MIGRATE=false -- migrations are operator-managed via the beam-migration CLI"
        );
    }

    // One pool behind one `Arc`, shared by the health probe and by every
    // repository and store inside `AppServices`. sea-orm's
    // `DatabaseConnection` is only `Clone` while its `mock` feature is off, and
    // the hermetic SQL-shape tests need that feature -- so the sharing is
    // explicit rather than a `.clone()` per consumer.
    let db = std::sync::Arc::new(db);
    // The pool behind it, for the metrics sampler below. A handle, not a
    // second pool: SQLx's pool is reference-counted.
    let pool = db.get_postgres_connection_pool().clone();

    // Deep-health probe over the same pool.
    let probe: std::sync::Arc<dyn beam_server::services::health::DependencyProbe> =
        std::sync::Arc::new(beam_server::services::health::DbProbe::new(db.clone()));

    // One clock for the whole process: the services and the state read time
    // through the same seam.
    let clock: std::sync::Arc<dyn beam_domain::services::Clock> =
        std::sync::Arc::new(beam_domain::services::RealClock);

    // Initialize App Services and State
    let beam_server::state::BuiltServices {
        services,
        index_service,
        enrichment_service,
        library_watches,
    } = beam_server::state::AppServices::build(&config, db, clock.clone())
        .await
        .map_err(|e| eyre!("Failed to initialize services: {e}"))?;

    // Libraries the deployment declares (BEAM_LIBRARIES) are created before
    // the indexer starts, so its startup pass watches and scans them with
    // every other library.
    beam_server::bootstrap::declare_libraries(services.library.as_ref(), &config.libraries).await;

    // Start in-process indexing (startup scan, filesystem watcher, periodic
    // rescan backstop). There is no separate indexer process.
    beam_index::runtime::spawn_background_indexing(
        index_service,
        services.library_repo.clone(),
        beam_index::runtime::BackgroundIndexingConfig {
            scan_interval_secs: config.scan_interval_secs,
            watch_debounce_ms: config.watch_debounce_ms,
            watch_poll_interval_secs: config.watch_poll_interval_secs,
        },
        &library_watches,
    );

    // Start the metadata-enrichment sweep loop. `AppServices::build` wires this
    // to the cameo-backed provider when TMDB/AniList are configured, falling
    // back to a no-op (fast, harmless skip) otherwise.
    beam_index::runtime::spawn_enrichment_worker(
        enrichment_service,
        std::time::Duration::from_secs(config.enrich_interval_secs),
    );

    // The anonymous library report runs only when the operator opted in by
    // naming a collector (issue #93, ADR-0019). Unset, nothing is scheduled
    // and nothing is ever sent; the admin preview still works.
    if services.telemetry.destination_configured() {
        let telemetry = services.telemetry.clone();
        tokio::spawn(async move { telemetry.run().await });
        info!("Anonymous library report enabled -- first report in one hour, then weekly");
    }

    // Playback telemetry retention runs whether or not collection is enabled
    // (issue #143): turning collection off stops new counts, and the counts
    // already kept still age out on schedule.
    {
        let playback_telemetry = services.playback_telemetry.clone();
        tokio::spawn(async move { playback_telemetry.run_retention().await });
    }
    // Looks for a newer release once a day, only where the operator allowed it
    // (BEAM_RELEASE_CHECK_ENABLED). Off, the task ends at once.
    {
        let release_check = services.release_check.clone();
        tokio::spawn(async move { release_check.run().await });
    }
    // Checks the connected Stacks server once a minute, beside the server: one
    // that is down delays nothing (ADR-0030). Nor does telling it which links
    // between accounts have ended, and what their users watched.
    if let Some(stacks_link) = services.stacks_link.clone() {
        let accounts = stacks_link.accounts().clone();
        let sync = stacks_link.sync().clone();
        tokio::spawn(async move { sync.run().await });
        tokio::spawn(async move { accounts.run().await });
        tokio::spawn(async move { stacks_link.run().await });
    }
    // Trickplay sheets are made in the background for every file that needs
    // them, one file at a time (issue #265).
    {
        let trickplay = services.trickplay.clone();
        tokio::spawn(async move { trickplay.run().await });
    }
    // Skip markers are detected in the background for every episode file
    // not yet heard in its current version, one file at a time (issue #332).
    // With BEAM_MARKERS_ENABLED off, the task ends at once (issue #650).
    {
        let markers = services.markers.clone();
        tokio::spawn(async move { markers.run().await });
    }
    if config.playback_telemetry_enabled {
        info!(
            "Playback telemetry enabled -- counts kept {} days, read at /v1/admin/telemetry/playback",
            config.playback_telemetry_retention_days
        );
    }

    // Install the global Prometheus recorder when metrics are enabled. Done
    // once at startup: every `metrics::counter!`/`histogram!` call anywhere in
    // the process (the HTTP observer, beam-index domain counters) records into
    // it, and `GET /metrics` renders it from the handle carried on the state.
    // When disabled, no recorder exists, every facade call is a no-op, and
    // `/metrics` answers 503 rather than disappearing -- the router's shape,
    // and therefore the exported description, must not depend on configuration.
    let metrics_handle = if config.enable_metrics {
        // `install` also gives every `*_seconds` histogram real buckets,
        // registers each metric's HELP text and records `beam_build_info`.
        let handle = beam_server::metrics::install()
            .map_err(|e| eyre!("Failed to install Prometheus metrics recorder: {e}"))?;
        // The recorder drains histogram samples only on render or upkeep, so
        // without this task an unscraped histogram grows without bound.
        beam_server::metrics::spawn_upkeep(handle.clone());
        // The pool's connections and acquire wait, which no request reports.
        beam_server::db::spawn_pool_sampler(pool, clock.clone());
        info!("Metrics enabled -- Prometheus exposition at /metrics");
        Some(handle)
    } else {
        None
    };

    let state =
        beam_server::state::AppState::start(config.clone(), services, probe, clock, metrics_handle)
            .await
            .map_err(|e| eyre!("Failed to read the upload limits: {e}"))?;

    // `build` is where Kynos checks that every operation can be described and
    // that no two interceptors contribute the same header or status. A router
    // that cannot describe itself never reaches a listener.
    // The browser origins that may read and write `/v1` with the session
    // cookie. Passed in rather than read off the state because Kynos answers a
    // preflight from the CORS policy itself; the document does not carry it.
    let service = create_router(&AllowedOrigins::from_config(&config))
        // Which hops may say who the client is. This is a dispatch-time policy
        // rather than part of the description, so it is the one thing set here
        // instead of in `create_router` -- the exported document is unaffected.
        //
        // Without it `ByClientAddress` and every session's recorded address
        // read the socket peer, so every client behind a proxy shares one
        // bucket: a per-IP limit that is silently a global one. With more hops
        // trusted than really exist, a client picks its own bucket and its own
        // session address by writing its own `X-Forwarded-For`. The mapping
        // from configuration is `ServerConfig::trusted_proxy_policy`, already
        // checked when the configuration loaded, so a test can drive it.
        .trusted_proxies(config.trusted_proxy_policy()?)
        .build(state)
        .map_err(|e| eyre!("The router does not describe itself: {e}"))?;

    // `prepare` binds before it serves, so "address already in use" fails here
    // rather than after the process has claimed to be up -- and it is the only
    // way to learn which port was chosen when the configured one is zero.
    let bound = Server::new(service)
        .bind(config.bind_address.clone())
        .graceful_shutdown(Shutdown::signals())
        .shutdown_timeout(Duration::from_secs(config.shutdown_timeout_secs))
        .max_connections(NonZeroUsize::new(10_000).expect("10000 is not zero"))
        .prepare()
        .await?;

    for address in bound.local_addrs() {
        info!("Server listening on http://{address}");
        info!("API documentation available at http://{address}/openapi");
    }

    match bound.serve().await {
        Ok(()) => info!("Server stopped"),
        // A drain that ran out of time, or one a second signal cut short, is an
        // operational fact rather than a startup failure. The process stops
        // either way; exiting non-zero would make a normal rollout look like a
        // crash to whatever is watching the exit code.
        Err(kynos::Error::Server(ServerError::ShutdownTimeout { timeout })) => {
            tracing::warn!(
                ?timeout,
                "Graceful shutdown hit its deadline -- remaining connections were cut"
            );
        }
        Err(kynos::Error::Server(ServerError::ShutdownForced)) => {
            tracing::warn!("Shutdown forced by a second termination signal");
        }
        Err(error) => return Err(eyre!("Server failed: {error}")),
    }

    Ok(())
}
