//! An installed app meets a newer server (ADR-0021): a value `/v1` did not
//! list when this build was made decodes, and what the viewer came for still
//! works.

use super::*;
use crate::api::types as wire;
use crate::catalog::{
    CountRange, EnrichmentStatus, FileSizeRange, LogLevel, MediaKind, PinSource, ScanJobState,
    TotalSizeRange,
};
use std::collections::BTreeSet;

/// A value no enum of the contract lists, now or -- by its shape -- later.
const LATER: &str = "added-by-a-later-server";

/// Decode [`LATER`] as `$name` for each enum listed, and answer their names.
macro_rules! decode_a_later_value {
    ($($name:ident),* $(,)?) => {
        BTreeSet::from([$({
            let decoded: wire::$name = serde_json::from_value(LATER.into())
                .unwrap_or_else(|error| panic!("{} is closed: {error}", stringify!($name)));
            assert_eq!(decoded.as_str(), LATER, "{} keeps the value", stringify!($name));
            assert!(!wire::$name::ALL.contains(&decoded));
            stringify!($name)
        }),*])
    };
}

/// Every string enum the contract declares takes a value it does not list.
/// The set checked is held against the document's own, so an enum added to
/// the contract without being listed here fails this test.
#[test]
fn every_enum_in_the_contract_decodes_a_value_it_does_not_list() {
    let checked = decode_a_later_value![
        AdminEventCategory,
        AdminLogCategory,
        AdminProblemCode,
        AdminProblemSeverity,
        AdminStreamKind,
        ArtworkKind,
        ArtworkSize,
        ArtworkVariant,
        CheckStatus,
        ContentRatingBand,
        ContinueWatchingReason,
        DeviceLoginWait,
        DiscStructure,
        EnrichmentProviderState,
        EnrichmentStatus,
        FileContentType,
        FileIndexStatus,
        HealthState,
        LibraryCountBucket,
        LibraryFileSizeBucket,
        LibraryPollReason,
        LibraryTotalSizeBucket,
        LibraryWatchMode,
        LogLevel,
        MediaSortField,
        MetadataField,
        PinSource,
        PlaybackBitrateClass,
        PlaybackClientKind,
        PlaybackFailureReason,
        PlaybackFailureStage,
        PlaybackHeightClass,
        PlaybackMarkerKind,
        PlaybackMarkerOrigin,
        PlaybackRebufferBucket,
        PlaybackSwitchTrigger,
        ScanPhase,
        ScanState,
        ScanTrigger,
        SortOrder,
        StacksServerState,
        SubtitleMode,
        SubtitleOrigin,
        TitleKind,
        TitleReportReason,
        WatchControls,
        WatchStallPolicy,
    ];

    let document: serde_json::Value =
        serde_json::from_str(include_str!("../../../api/openapi.json")).expect("the document");
    let declared: BTreeSet<&str> = document["components"]["schemas"]
        .as_object()
        .expect("the document has schemas")
        .iter()
        .filter(|(_, schema)| schema.get("enum").is_some())
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(checked, declared);
}

/// One source, every enum in it holding a value this build does not know: the
/// disc structure, each marker's kind, and both subtitle tracks' origins.
const SOURCES: &str = r#"{"items":[
    {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","is_primary":true,
     "disc_structure":"laserdisc",
     "parts":[
        {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","part_number":1,
         "size_bytes":3000,"duration_secs":3000.0,
         "markers":[{"kind":"sponsor","start_ms":0,"end_ms":1000}],
         "subtitle_tracks":[
            {"origin":"burned","index":2,"codec":"subrip","is_default":false,
             "is_forced":false,"is_hearing_impaired":false,"is_text":true},
            {"origin":"downloaded","sidecar_id":"5d5d5d5d-0000-4000-8000-000000000002",
             "codec":"subrip","is_default":false,"is_forced":false,
             "is_hearing_impaired":false,"is_text":true,"url":"/v1/subtitles/2"}],
         "default_subtitle_track_index":1,
         "stream_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream",
         "download_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/download"}],
     "size_bytes":3000,"container_format":"mp4","duration_secs":3000.0,
     "video_tracks":[{"index":0,"codec":"h264","width":1920,"height":1080}],
     "audio_tracks":[],"subtitle_tracks":[],
     "markers":[{"kind":"sponsor","start_ms":0,"end_ms":1000}],
     "stream_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream",
     "download_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/download"}],
    "page_info":{"has_next_page":false,"has_previous_page":false}}"#;

/// The file still plays, starting on the subtitle track the server named: the
/// one with an identity and a URL, though neither origin is one this build
/// knows.
#[tokio::test]
async fn a_source_full_of_later_values_plays() {
    let (client, _) = one_answer(200, SOURCES).await;

    let plan = client
        .playback_plan(
            Some(MEDIA_ID.to_owned()),
            "c1c1c1c1-0000-4000-8000-000000000001".to_owned(),
        )
        .await
        .expect("the source plays");

    assert_eq!(plan.parts.len(), 1);
    let part = &plan.parts[0];
    assert_eq!(
        part.url,
        "https://beam.test/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream"
    );
    assert_eq!(part.sidecar_subtitles.len(), 1, "the one with a URL");
    assert_eq!(
        part.start_tracks
            .as_ref()
            .and_then(|start| start.subtitle.clone()),
        Some(crate::capability::StartSubtitle::Sidecar {
            sidecar_id: "5d5d5d5d-0000-4000-8000-000000000002".to_owned()
        })
    );
}

/// A kind of title this build cannot open is left out of a list, and the
/// titles beside it are still there.
#[tokio::test]
async fn a_title_of_a_later_kind_is_left_out_of_every_list() {
    const PAGE: &str = r#"{"items":[
        {"media_type":"concert","id":"00000000-0000-0000-0000-000000000001"},
        {"media_type":"show","id":"00000000-0000-0000-0000-000000000002",
         "title":{"original":"Dark"},"genres":[],"season_count":3,"episode_count":26,
         "seasons":[]}],
        "page_info":{"has_next_page":true,"has_previous_page":false,"end_cursor":"c2"}}"#;
    const ROWS: &str = r#"{"items":[
        {"reason":"resume","media_type":"concert","title":"Live",
         "media_id":"00000000-0000-0000-0000-000000000001",
         "file_id":"00000000-0000-0000-0000-0000000000f1",
         "position_secs":1.0,"played":false,"play_count":0,
         "last_played_at":"2026-01-01T00:00:00Z"},
        {"reason":"recommended","media_type":"movie","title":"Heat",
         "media_id":"00000000-0000-0000-0000-000000000002",
         "file_id":"00000000-0000-0000-0000-0000000000f2",
         "position_secs":1.0,"played":false,"play_count":0,
         "last_played_at":"2026-01-01T00:00:00Z"}],
        "page_info":{"has_next_page":false,"has_previous_page":false},"total":2}"#;
    let (client, _) = client_answering_in_turn(vec![
        (200, "application/json", PAGE),
        (200, "application/json", ROWS),
        (200, "application/json", ROWS),
    ])
    .await;

    let page = client
        .browse_media(BrowseQuery::default())
        .await
        .expect("the page decodes");
    let titles: Vec<&str> = page.items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Dark"]);
    assert_eq!(page.end_cursor.as_deref(), Some("c2"), "paging continues");

    let continuing = client.continue_watching(None).await.expect("decodes");
    assert_eq!(continuing.len(), 1);
    assert_eq!(continuing[0].kind, MediaKind::Movie);
    assert!(!continuing[0].is_next_up, "an unknown reason resumes");

    let history = client.history(None, None).await.expect("decodes");
    assert_eq!(history.items.len(), 1);
    assert_eq!(history.items[0].kind, MediaKind::Movie);
}

/// Opening one directly -- from a link -- says what is wrong, and that asking
/// again will not help.
#[tokio::test]
async fn opening_a_title_of_a_later_kind_says_the_app_is_too_old() {
    let (client, _) = one_answer(
        200,
        r#"{"media_type":"concert","id":"00000000-0000-0000-0000-000000000001"}"#,
    )
    .await;

    let refused = client
        .media_detail(MEDIA_ID.to_owned())
        .await
        .expect_err("nothing can present it");

    let BeamError::Protocol { detail } = &refused else {
        panic!("{refused:?}");
    };
    assert!(detail.contains("concert"), "{detail}");
    assert!(!refused.is_retryable());
}

/// A scan in a state this build does not know is read from what the job says
/// beside it, so a screen polling it stops exactly when it has ended.
#[tokio::test]
async fn a_scan_in_a_later_state_still_ends() {
    let job = |extra: &str| {
        let json = format!(
            r#"{{"id":"00000000-0000-0000-0000-0000000000a1","library_id":"{LIBRARY_ID}",
                "trigger":"webhook","state":"verifying","queued_at":"2026-01-01T00:00:00Z",
                "progress":{{"processed_count":1,"added_count":0,"changed_count":0,
                    "unchanged_count":1,"deferred_count":0,"failed_count":0,
                    "marked_missing_count":0,"restored_count":0,"relinked_count":0,
                    "purged_count":0}}{extra}}}"#
        );
        let job: wire::ScanJob = serde_json::from_str(&json).expect("the job decodes");
        crate::catalog::ScanJob::from_generated(job).state
    };

    assert_eq!(job(""), ScanJobState::Running);
    assert_eq!(
        job(r#","finished_at":"2026-01-01T00:01:00Z""#),
        ScanJobState::Succeeded
    );
    assert_eq!(
        job(r#","finished_at":"2026-01-01T00:01:00Z","failure":"disk""#),
        ScanJobState::Failed
    );
}

/// The operator's screens keep every row and say "unknown" where a value is
/// one they cannot name.
#[tokio::test]
async fn the_admin_screens_name_a_later_value_as_unknown() {
    const LOG: &str = r#"{"items":[{"id":"00000000-0000-0000-0000-000000000001",
        "level":"critical","category":"backup","message":"m",
        "created_at":"2026-01-01T00:00:00Z"}],
        "page_info":{"has_next_page":false,"has_previous_page":false},"total":1}"#;
    const ENRICHMENT: &str = r#"{"media_id":"00000000-0000-0000-0000-000000000007",
        "kind":"movie","title":"T","status":"postponed","attempt_count":0,
        "pinned_ref":"tmdb:1","pin_source":"plugin","locked_fields":["tagline","year"]}"#;
    let (client, _) = client_answering_in_turn(vec![
        (200, "application/json", LOG),
        (200, "application/json", ENRICHMENT),
    ])
    .await;

    let log = client.admin_logs(None, None).await.expect("decodes");
    assert_eq!(log.items[0].level, LogLevel::Unknown);
    assert_eq!(log.items[0].category, "backup", "as the server spells it");

    let row = client
        .media_enrichment(MEDIA_ID.to_owned())
        .await
        .expect("decodes");
    assert_eq!(row.status, EnrichmentStatus::Unknown);
    assert_eq!(row.pin_source, Some(PinSource::Unknown));
}

/// A library report whose ranges a newer server redrew is still shown, and
/// the payload the operator is asked to approve is untouched.
#[tokio::test]
async fn a_library_report_with_later_ranges_is_shown() {
    let mut json: serde_json::Value =
        serde_json::from_str(crate::catalog::PREVIEW_JSON).expect("the fixture");
    json["report"]["libraries"] = LATER.into();
    json["report"]["total_size"] = LATER.into();
    json["report"]["file_sizes"][0]["bucket"] = LATER.into();
    let preview = crate::catalog::LibraryTelemetryPreview::from_generated(
        serde_json::from_value(json).expect("the preview decodes"),
    );

    assert_eq!(preview.report.libraries, CountRange::Unknown);
    assert_eq!(preview.report.total_size, TotalSizeRange::Unknown);
    assert_eq!(preview.report.file_sizes[0].range, FileSizeRange::Unknown);
    assert_eq!(preview.payload, r#"{"resourceMetrics":[]}"#);
}
