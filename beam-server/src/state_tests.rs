//! Tests for the wiring decisions `AppServices::build` makes from configuration.

use super::*;
use crate::config::ServerConfig;
use crate::services::provider_status::provider_statuses;

/// The providers the chosen implementation reports as available. Empty means
/// enrichment is effectively off, which is how `NoopEnrichmentProvider`
/// identifies itself.
fn providers_for(config: ServerConfig) -> Vec<String> {
    build_enrichment_provider(&config, test_clock())
        .expect("this configuration must not fail startup")
        .available_providers()
}

fn test_clock() -> Arc<dyn Clock> {
    Arc::new(beam_domain::services::TestClock::new())
}

#[test]
fn a_tvdb_api_key_alone_enables_tvdb_only() {
    let providers = providers_for(ServerConfig {
        tmdb_api_token: None,
        anilist_enabled: false,
        tvdb_api_key: Some("tvdb-key".to_string()),
        ..Default::default()
    });
    assert_eq!(providers, vec!["tvdb".to_string()]);
}

#[test]
fn tvdb_is_asked_after_the_cameo_providers() {
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some("tmdb-token".to_string()),
        anilist_enabled: true,
        tvdb_api_key: Some("tvdb-key".to_string()),
        tvdb_pin: Some("1234".to_string()),
        ..Default::default()
    });
    assert_eq!(providers, ["tmdb", "anilist", "tvdb"]);
}

#[test]
fn an_explicit_metadata_language_that_cannot_be_built_fails_startup_with_tvdb_too() {
    // TheTVDB being configured does not soften the fail-fast on a knob
    // cameo cannot honour.
    let error = build_enrichment_provider(
        &ServerConfig {
            tmdb_api_token: Some("tmdb-token".to_string()),
            tvdb_api_key: Some("tvdb-key".to_string()),
            metadata_language: Some("not a bcp-47 tag".to_string()),
            ..Default::default()
        },
        test_clock(),
    )
    .expect_err("an invalid explicit language tag must fail startup");
    assert!(
        error.to_string().contains("BEAM_METADATA_LANGUAGE"),
        "{error}"
    );
}

#[test]
fn no_credentials_at_all_falls_back_to_a_disabled_provider() {
    let providers = providers_for(ServerConfig {
        tmdb_api_token: None,
        anilist_enabled: false,
        ..Default::default()
    });
    assert!(
        providers.is_empty(),
        "with nothing configured, enrichment must be a fast no-op, not an error"
    );
}

#[test]
fn an_empty_tmdb_token_counts_as_unconfigured() {
    // An unset environment variable and one set to the empty string are the
    // same intent; building a client from an empty token would fail at the
    // first request instead.
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some(String::new()),
        anilist_enabled: false,
        ..Default::default()
    });
    assert!(providers.is_empty());
}

#[test]
fn a_tmdb_token_alone_enables_tmdb_only() {
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some("tmdb-token".to_string()),
        anilist_enabled: false,
        ..Default::default()
    });
    assert_eq!(providers, vec!["tmdb".to_string()]);
}

#[test]
fn anilist_alone_enables_anilist_only() {
    // AniList needs no credential, so it is enabled by the flag alone.
    let providers = providers_for(ServerConfig {
        tmdb_api_token: None,
        anilist_enabled: true,
        ..Default::default()
    });
    assert_eq!(providers, vec!["anilist".to_string()]);
}

#[test]
fn both_configured_enables_both_with_tmdb_first() {
    // Priority order is meaningful: TMDB is the general-purpose source and
    // AniList the specialist, so a title both know about resolves via TMDB.
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some("tmdb-token".to_string()),
        anilist_enabled: true,
        ..Default::default()
    });
    assert_eq!(providers, vec!["tmdb".to_string(), "anilist".to_string()]);
}

#[test]
fn an_explicit_metadata_language_that_cannot_be_built_fails_startup() {
    // The asymmetry that matters: an operator who set BEAM_METADATA_LANGUAGE
    // must not have it silently ignored on a headless server.
    let error = build_enrichment_provider(
        &ServerConfig {
            tmdb_api_token: Some("tmdb-token".to_string()),
            anilist_enabled: false,
            metadata_language: Some("not a bcp-47 tag".to_string()),
            ..Default::default()
        },
        test_clock(),
    )
    .expect_err("an invalid explicit language tag must fail startup");

    assert!(
        error.to_string().contains("BEAM_METADATA_LANGUAGE"),
        "the error must name the knob the operator set: {error}"
    );
}

#[test]
fn a_valid_metadata_language_still_enables_the_provider() {
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some("tmdb-token".to_string()),
        anilist_enabled: false,
        metadata_language: Some("fr-FR".to_string()),
        ..Default::default()
    });
    assert_eq!(providers, vec!["tmdb".to_string()]);
}

#[test]
fn a_blank_metadata_language_is_treated_as_unset() {
    // Whitespace-only is what an operator gets from `BEAM_METADATA_LANGUAGE=`
    // in a compose file; it must not be forwarded to cameo as a tag.
    let providers = providers_for(ServerConfig {
        tmdb_api_token: Some("tmdb-token".to_string()),
        anilist_enabled: false,
        metadata_language: Some("   ".to_string()),
        ..Default::default()
    });
    assert_eq!(providers, vec!["tmdb".to_string()]);
}

mod build_failures {
    use super::*;

    fn failure() -> cameo::CameoClientError {
        cameo::CameoClientError::NotConfigured
    }

    #[test]
    fn a_build_failure_with_the_language_left_implicit_disables_enrichment() {
        // Nothing the operator asked for was ignored, so the server starts and
        // enrichment is simply off -- a warning, not a refusal to boot.
        let provider = provider_from_build(Err(failure()), None)
            .expect("an implicit configuration must not stop the server");
        assert!(provider.available_providers().is_empty());
    }

    #[test]
    fn a_build_failure_with_an_explicit_language_stops_startup() {
        // The other half of the same branch: an explicitly-set knob that
        // cannot be honoured must not be silently dropped on a headless
        // server.
        let error = provider_from_build(Err(failure()), Some("fr-FR"))
            .expect_err("an explicit knob that cannot be honoured must fail startup");
        assert!(
            error.to_string().contains("BEAM_METADATA_LANGUAGE"),
            "the error must name the knob the operator set: {error}"
        );
        assert!(error.to_string().contains("fr-FR"), "{error}");
    }

    #[test]
    fn no_configured_provider_is_not_a_failure() {
        let provider = provider_from_build(Ok(None), None).expect("a valid configuration");
        assert!(provider.available_providers().is_empty());
    }
}

mod uptime {
    use std::sync::Arc;
    use std::time::Duration;

    use beam_domain::services::TestClock;

    use crate::routes::test_support::make_app_state_with_clock;

    #[test]
    fn uptime_is_measured_from_when_the_state_was_built() {
        // `uptime_secs` feeds the health and admin-status endpoints. Read from
        // `Instant::now()` directly it is always ~0 in a test, so no assertion
        // about it could fail -- which is why the clock is injected.
        let clock = Arc::new(TestClock::new());
        let state = make_app_state_with_clock(|_| {}, clock.clone());

        assert_eq!(
            state.uptime_secs(),
            0,
            "a freshly built state has no uptime"
        );

        clock.advance(Duration::from_secs(3_600));
        assert_eq!(state.uptime_secs(), 3_600);

        clock.advance(Duration::from_secs(30));
        assert_eq!(state.uptime_secs(), 3_630, "uptime accumulates");
    }

    #[test]
    fn uptime_reports_whole_seconds_and_never_rounds_up() {
        let clock = Arc::new(TestClock::new());
        let state = make_app_state_with_clock(|_| {}, clock.clone());

        clock.advance(Duration::from_millis(1_999));
        assert_eq!(state.uptime_secs(), 1);
    }
}

/// FR-307: the admin status says, for each provider, whether it is in use,
/// asked for but unavailable, or not asked for -- and what to set.
#[test]
fn each_providers_status_follows_what_is_asked_for_and_what_is_in_use() {
    use crate::models::enrichment::EnrichmentProviderState as State;

    let config = |token: Option<&str>, anilist: bool, tvdb: Option<&str>| ServerConfig {
        tmdb_api_token: token.map(str::to_owned),
        anilist_enabled: anilist,
        tvdb_api_key: tvdb.map(str::to_owned),
        ..Default::default()
    };
    let in_use = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    for (config, available, tmdb, anilist, tvdb) in [
        (
            config(None, false, None),
            in_use(&[]),
            State::NotConfigured,
            State::NotConfigured,
            State::NotConfigured,
        ),
        (
            config(Some(""), true, Some("")),
            in_use(&["anilist"]),
            State::NotConfigured,
            State::Configured,
            State::NotConfigured,
        ),
        (
            config(Some("t"), true, Some("k")),
            in_use(&["tmdb", "anilist", "tvdb"]),
            State::Configured,
            State::Configured,
            State::Configured,
        ),
        // Asked for, but the client could not be built: enrichment is off.
        (
            config(Some("t"), true, Some("k")),
            in_use(&[]),
            State::Unavailable,
            State::Unavailable,
            State::Unavailable,
        ),
        (
            config(Some("t"), false, None),
            in_use(&["tmdb"]),
            State::Configured,
            State::NotConfigured,
            State::NotConfigured,
        ),
        (
            config(None, false, Some("k")),
            in_use(&["tvdb"]),
            State::NotConfigured,
            State::NotConfigured,
            State::Configured,
        ),
    ] {
        let statuses = provider_statuses(&config, &available);
        let states: Vec<(&str, State)> = statuses
            .iter()
            .map(|s| (s.provider.as_str(), s.state))
            .collect();
        assert_eq!(
            states,
            vec![("tmdb", tmdb), ("anilist", anilist), ("tvdb", tvdb)],
            "{available:?}"
        );
        for status in &statuses {
            assert_eq!(
                status.detail.is_some(),
                status.state != State::Configured,
                "only a provider that is not in use says what to do: {status:?}"
            );
        }
    }
    let unset = provider_statuses(&config(None, false, None), &[]);
    let hint = |index: usize| unset[index].detail.clone().unwrap();
    assert!(hint(0).contains("BEAM_TMDB_API_TOKEN"));
    assert!(hint(1).contains("BEAM_ANILIST_ENABLED"));
    assert!(hint(2).contains("BEAM_TVDB_API_KEY"));
}

/// Issue #449: the indexer `build` serves wakes the enrichment worker it
/// builds beside it -- that worker's own handle, not some other -- when a
/// scan queues a title. Its worker is not running here, so the wake stays on
/// the handle as a permit, which is what is read.
#[tokio::test]
async fn a_scan_that_queues_a_title_wakes_the_enrichment_worker_build_wires() {
    use beam_domain::models::CreateLibrary;
    use beam_domain::repositories::LibraryRepository;
    use beam_domain::repositories::admin_log::in_memory::InMemoryAdminLogRepository;
    use beam_domain::repositories::collection::in_memory::InMemoryCollectionRepository;
    use beam_domain::repositories::enrichment::in_memory::InMemoryEnrichmentStateRepository;
    use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
    use beam_domain::repositories::genre::in_memory::InMemoryGenreRepository;
    use beam_domain::repositories::library::in_memory::InMemoryLibraryRepository;
    use beam_domain::repositories::movie::in_memory::InMemoryMovieRepository;
    use beam_domain::repositories::person::in_memory::InMemoryPersonRepository;
    use beam_domain::repositories::show::in_memory::InMemoryShowRepository;
    use beam_domain::repositories::stream::in_memory::InMemoryMediaStreamRepository;
    use beam_domain::repositories::watch_state::in_memory::InMemoryWatchStateRepository;
    use beam_index::probe::metadata::VideoFileMetadata;
    use beam_index::services::hash::MockHashService;
    use beam_index::services::media_info::MockMediaInfoService;
    use beam_index::services::notification::InMemoryNotificationService;

    let dir = tempfile::TempDir::new().unwrap();
    let film = dir.path().join("Alien (1979)").join("Alien (1979).mkv");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(&film, b"alien").unwrap();

    let file_repo = Arc::new(InMemoryFileRepository::default());
    let library_repo = Arc::new(InMemoryLibraryRepository::with_files(file_repo.clone()));
    let movie_repo = Arc::new(InMemoryMovieRepository::with_files(file_repo.clone()));
    let show_repo = Arc::new(InMemoryShowRepository::with_files(file_repo.clone()));
    let enrichment_repo = Arc::new(InMemoryEnrichmentStateRepository::default());
    let admin_log: Arc<dyn AdminLogRepository> = Arc::new(InMemoryAdminLogRepository::default());
    let notifications = Arc::new(InMemoryNotificationService::new());
    let library = library_repo
        .create(CreateLibrary {
            name: "Films".to_string(),
            root_path: dir.path().to_path_buf(),
            description: None,
        })
        .await
        .unwrap();

    let enrichment = MetadataEnrichmentService::new(
        enrichment_repo.clone(),
        movie_repo.clone(),
        show_repo.clone(),
        Arc::new(InMemoryGenreRepository::default()),
        Arc::new(InMemoryPersonRepository::default()),
        Arc::new(InMemoryCollectionRepository::default()),
        Arc::new(NoopEnrichmentProvider),
        admin_log.clone(),
        notifications.clone(),
        test_clock(),
    );

    let mut hasher = MockHashService::new();
    hasher.expect_hash_async().returning(|_| Ok(1));
    let mut prober = MockMediaInfoService::new();
    prober.expect_get_video_metadata().returning(|file| {
        Ok(VideoFileMetadata {
            file_path: file.path().to_path_buf(),
            metadata: Default::default(),
            best_video_stream: None,
            best_audio_stream: None,
            best_subtitle_stream: None,
            duration: 60 * 60 * 1_000_000,
            streams: vec![],
            format_name: "matroska".to_string(),
            format_long_name: "Matroska".to_string(),
            file_size: 5,
            bit_rate: 1000,
            probe_score: 100,
            chapters: Vec::new(),
        })
    });
    let index = wake_enrichment_from_indexer(
        LocalIndexService::new(
            library_repo,
            file_repo,
            movie_repo,
            show_repo,
            Arc::new(InMemoryMediaStreamRepository::default()),
            Arc::new(hasher),
            Arc::new(prober),
            notifications,
            admin_log,
            Arc::new(InMemoryWatchStateRepository::default()),
        )
        .with_enrichment_repo(enrichment_repo),
        &enrichment,
    );

    let handle = enrichment.notify_handle();
    assert!(
        !std::pin::pin!(handle.notified()).enable(),
        "nothing has woken the worker yet"
    );

    index
        .scan_now(library.id, beam_index::services::ScanTrigger::Manual)
        .await
        .unwrap();

    assert!(
        std::pin::pin!(handle.notified()).enable(),
        "the scan queued Alien, so it woke the worker build serves"
    );
}

#[tokio::test]
async fn an_unreachable_idp_is_retried_in_the_background_and_a_missing_one_is_not() {
    let clock = Arc::new(beam_domain::services::TestClock::new());
    let missing = connect_oidc(&ServerConfig::default(), clock.clone())
        .await
        .unwrap();
    assert!(
        missing
            .begin_auth()
            .await
            .unwrap_err()
            .to_string()
            .contains("BEAM_OIDC_ISSUER")
    );
    tokio::task::yield_now().await;
    assert_eq!(clock.waiter_count(), 0, "nothing to retry");

    // A loopback port nothing listens on, so discovery is refused at once.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let unreachable = connect_oidc(
        &ServerConfig {
            oidc_issuer: Some(format!("http://127.0.0.1:{port}")),
            oidc_client_id: Some("beam".to_string()),
            oidc_client_secret: Some("secret".to_string()),
            ..Default::default()
        },
        clock.clone(),
    )
    .await
    .unwrap();
    assert!(unreachable.begin_auth().await.is_err());
    tokio::task::yield_now().await;
    assert_eq!(clock.waiter_count(), 1, "the retry is scheduled");
}

/// Issue #630: a provider that answers and cannot take the client key stops
/// the server, naming what it lacks, where an unreachable one does not.
#[tokio::test]
async fn an_idp_that_cannot_take_the_client_key_stops_startup() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let document = serde_json::json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/keys"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "keys": [],
    })
    .to_string();
    // The discovery document, whatever is asked: read as a key set, it is an
    // empty one.
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.read(&mut [0; 4096]).await;
            let _ = stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{document}",
                        document.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
    });
    // RFC 8037 appendix A's private key, which protects nothing.
    let key = "MC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g";
    let config = ServerConfig {
        oidc_issuer: Some(issuer),
        oidc_client_id: Some("beam".to_string()),
        oidc_client_key: Some(key.to_string().try_into().unwrap()),
        ..Default::default()
    };

    let refused = connect_oidc(&config, Arc::new(beam_domain::services::RealClock)).await;

    let message = refused.unwrap_err().to_string();
    assert!(
        message.contains("EdDSA in token_endpoint_auth_signing_alg_values_supported"),
        "{message}"
    );
}
