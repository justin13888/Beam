use super::*;
use crate::capability::extras::{MarkerKind, trickplay_tile};
use crate::capability::{QualityPolicy, StartSubtitle, StartTracks};
use crate::clock::TestClock;
use crate::ffi::playback::PLAYBACK_PLAN_LOOKUP_TIMEOUT;

#[tokio::test]
async fn playback_needs_a_session_before_it_will_hand_over_a_url() {
    // Returning a URL with no cookie would produce a request the server
    // answers with 401, surfacing to the viewer as a broken file.
    let (client, _) = client_with_server().await;

    assert!(matches!(
        client.playback_config("f1000000-0000-4000-8000-000000000001".to_owned()),
        Err(BeamError::Unauthenticated)
    ));
    assert!(matches!(
        client.server_http_config(),
        Err(BeamError::Unauthenticated)
    ));
}

/// A download queued from one server keeps fetching from it after the
/// viewer switches to another, so that server's config must be reachable
/// by id and carry its own cookie and pins -- never the active server's.
#[tokio::test]
async fn a_server_config_by_id_carries_that_servers_session_not_the_active_ones() {
    let client = client();
    let home = sign_in_to(&client, "https://home.beam.test", "home-cookie").await;
    client
        .trust_certificate(home.clone(), "AA:BB".to_owned())
        .await
        .expect("home is registered");
    let cabin = sign_in_to(&client, "https://cabin.beam.test", "cabin-cookie").await;
    assert!(
        client
            .list_servers()
            .expect("listed")
            .iter()
            .any(|server| server.id == cabin && server.is_active),
        "cabin, added last, is the active server"
    );

    let config = client
        .server_http_config_for(home)
        .expect("home is signed in");

    assert_eq!(config.base_url, "https://home.beam.test");
    assert_eq!(config.host, "home.beam.test");
    assert_eq!(
        config.headers.get("Cookie").map(String::as_str),
        Some("__Host-beam_session=home-cookie")
    );
    assert_eq!(config.trusted_fingerprints, vec!["AA:BB".to_owned()]);
    assert_eq!(
        client
            .server_http_config()
            .expect("cabin is signed in")
            .headers
            .get("Cookie")
            .map(String::as_str),
        Some("__Host-beam_session=cabin-cookie"),
        "the active server's config is still the active server's"
    );
}

#[tokio::test]
async fn a_server_config_by_id_refuses_an_unknown_or_signed_out_server() {
    let (client, signed_out) = client_with_server().await;
    sign_in_to(&client, "https://cabin.beam.test", "cabin-cookie").await;

    assert!(matches!(
        client.server_http_config_for(signed_out),
        Err(BeamError::Unauthenticated)
    ));
    assert!(matches!(
        client.server_http_config_for("no-such-server".to_owned()),
        Err(BeamError::UnknownServer { server_id }) if server_id == "no-such-server"
    ));
}

#[tokio::test]
async fn a_playback_config_carries_the_cookie_and_the_stream_url() {
    let (_, client, _) = restarted_after_sign_in(ME, "opaque-value").await;

    let config = client
        .playback_config("f1000000-0000-4000-8000-000000000001".to_owned())
        .expect("configured");

    assert_eq!(
        config.url,
        "https://beam.test/v1/files/f1000000-0000-4000-8000-000000000001/stream"
    );
    assert_eq!(
        config.headers.get("Cookie").map(String::as_str),
        Some("__Host-beam_session=opaque-value"),
        "Media3 fetches the bytes itself, so the credential has to travel with it"
    );
    assert_eq!(config.pinned_host, "beam.test");
}

/// A file id is a UUID or nothing: one that is not would be interpolated
/// into the stream URL, and an id holding a path or a query names some other
/// resource on the origin the session cookie travels to.
#[tokio::test]
async fn a_playback_config_for_a_malformed_file_id_is_refused() {
    let (_, client, _) = restarted_after_sign_in(ME, "opaque-value").await;

    for malformed in ["file-1", "../../v1/admin/users", "a?b=1"] {
        assert!(
            matches!(
                client.playback_config(malformed.to_owned()),
                Err(BeamError::BadRequest { .. })
            ),
            "{malformed} became a URL"
        );
        assert!(matches!(
            client.playback_plan(None, malformed.to_owned()).await,
            Err(BeamError::BadRequest { .. })
        ));
    }
}

/// The server's one track model (issue #189) reaches the platform as the
/// view it already knew: the picture from the first video track, every
/// audio track, the codecs as the server named them, the sources in the
/// server's order, and the URLs resolved against the server.
#[tokio::test]
async fn sources_become_views_of_their_first_video_track() {
    const SOURCES: &str = r#"{"items":[
        {"file_id":"f1f1f1f1-0000-4000-8000-000000000001","is_primary":true,
         "edition":null,"episode_span":null,
         "parts":[
            {"file_id":"f1f1f1f1-0000-4000-8000-000000000001","part_number":null,
             "size_bytes":4000,"duration_secs":6300.0,"subtitle_tracks":[],
             "stream_url":"/v1/files/f1f1f1f1-0000-4000-8000-000000000001/stream",
             "download_url":"/v1/files/f1f1f1f1-0000-4000-8000-000000000001/download"}],
         "size_bytes":4000,
         "mime_type":"video/x-matroska","container_format":"matroska",
         "duration_secs":6300.0,
         "video_tracks":[
            {"index":0,"codec":"hevc","width":3840,"height":2160,
             "frame_rate":null,"bit_rate":20000000,"hdr_format":"HDR10"},
            {"index":3,"codec":"mjpeg","width":600,"height":900,
             "frame_rate":null,"bit_rate":null,"hdr_format":null}],
         "audio_tracks":[
            {"index":1,"codec":"truehd","language":"eng","title":null,
             "channels":8,"channel_layout":"7.1","sample_rate":48000,
             "bit_rate":null,"is_default":true,"is_forced":false},
            {"index":2,"codec":"eac3","language":"fre","title":null,
             "channels":6,"channel_layout":null,"sample_rate":null,
             "bit_rate":null,"is_default":false,"is_forced":false}],
         "subtitle_tracks":[
            {"origin":"sidecar","index":null,
             "sidecar_id":"5c5c5c5c-0000-4000-8000-000000000001",
             "codec":"subrip","language":"eng","title":null,
             "is_default":false,"is_forced":false,"is_hearing_impaired":true,
             "is_text":true,
             "url":"/v1/files/f1f1f1f1-0000-4000-8000-000000000001/subtitles/5c5c5c5c-0000-4000-8000-000000000001",
             "webvtt_url":null}],
         "default_audio_track_index":1,"default_subtitle_track_index":0,
         "stream_url":"/v1/files/f1f1f1f1-0000-4000-8000-000000000001/stream",
         "download_url":"/v1/files/f1f1f1f1-0000-4000-8000-000000000001/download"},
        {"file_id":"f2f2f2f2-0000-4000-8000-000000000002","is_primary":false,
         "edition":"Director's Cut","episode_span":null,
         "parts":[
            {"file_id":"f2f2f2f2-0000-4000-8000-000000000002","part_number":null,
             "size_bytes":1000,"duration_secs":null,"subtitle_tracks":[],
             "stream_url":"/v1/files/f2f2f2f2-0000-4000-8000-000000000002/stream",
             "download_url":"/v1/files/f2f2f2f2-0000-4000-8000-000000000002/download"}],
         "size_bytes":1000,
         "mime_type":null,"container_format":null,"duration_secs":null,
         "video_tracks":[],"audio_tracks":[],"subtitle_tracks":[],
         "stream_url":"/v1/files/f2f2f2f2-0000-4000-8000-000000000002/stream",
         "download_url":"/v1/files/f2f2f2f2-0000-4000-8000-000000000002/download"}
    ],
    "page_info":{"has_next_page":false,"has_previous_page":false,
                 "start_cursor":null,"end_cursor":null}}"#;
    let (client, id, _) = signed_in_client().await;
    let backend = Arc::new(CannedBackend::answering(200, "application/json", SOURCES));
    client
        .use_transport(
            &id,
            Arc::clone(&backend) as Arc<dyn crate::api::HttpBackend>,
        )
        .expect("the server is registered");

    let views = client
        .media_sources(MEDIA_ID.to_owned())
        .await
        .expect("the sources decode");

    assert_eq!(views.len(), 2);
    let primary = &views[0];
    assert_eq!(primary.file_id, "f1f1f1f1-0000-4000-8000-000000000001");
    assert_eq!(primary.video_codec.as_deref(), Some("hevc"));
    assert_eq!((primary.width, primary.height), (Some(3840), Some(2160)));
    assert_eq!(primary.bit_rate, Some(20_000_000));
    assert_eq!(primary.hdr_format.as_deref(), Some("HDR10"));
    let audio: Vec<(&str, u16, bool)> = primary
        .audio_tracks
        .iter()
        .map(|a| (a.codec.as_str(), a.channels, a.is_default))
        .collect();
    assert_eq!(audio, vec![("truehd", 8, true), ("eac3", 6, false)]);
    assert_eq!(
        primary.stream_url,
        "https://beam.test/v1/files/f1f1f1f1-0000-4000-8000-000000000001/stream"
    );

    let other = &views[1];
    assert_eq!(other.file_id, "f2f2f2f2-0000-4000-8000-000000000002");
    assert_eq!(other.video_codec, None, "no video track, no picture");
    assert_eq!((other.width, other.height), (None, None));

    // The tracks the server names for this viewer (issue #329): the French
    // audio and the sidecar, on the primary; nothing on a source that has
    // no track to name.
    assert_eq!(
        (
            primary.default_audio_track_index,
            primary.default_subtitle_track_index
        ),
        (Some(1), Some(0))
    );
    assert_eq!(
        (
            other.default_audio_track_index,
            other.default_subtitle_track_index
        ),
        (None, None)
    );
}

/// A Blu-ray rip of one film across two clips, the second with a forced
/// Spanish sidecar, and an embedded image subtitle in the first.
const MULTI_PART_SOURCES: &str = r#"{"items":[
        {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","is_primary":true,
         "edition":null,"episode_span":null,"disc_structure":"blu_ray",
         "parts":[
            {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","part_number":1,
             "size_bytes":3000,"duration_secs":3000.0,"subtitle_tracks":[],
             "stream_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream",
             "download_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/download"},
            {"file_id":"c2c2c2c2-0000-4000-8000-000000000002","part_number":2,
             "size_bytes":2000,"duration_secs":2800.0,
             "subtitle_tracks":[
                {"origin":"sidecar","index":null,
                 "sidecar_id":"5d5d5d5d-0000-4000-8000-000000000002",
                 "codec":"subrip","language":"spa","title":"Forced",
                 "is_default":false,"is_forced":true,"is_hearing_impaired":false,
                 "is_text":true,
                 "url":"/v1/files/c2c2c2c2-0000-4000-8000-000000000002/subtitles/5d5d5d5d-0000-4000-8000-000000000002",
                 "webvtt_url":"/v1/files/c2c2c2c2-0000-4000-8000-000000000002/subtitles/5d5d5d5d-0000-4000-8000-000000000002/webvtt"}],
             "default_subtitle_track_index":0,
             "stream_url":"/v1/files/c2c2c2c2-0000-4000-8000-000000000002/stream",
             "download_url":"/v1/files/c2c2c2c2-0000-4000-8000-000000000002/download"}],
         "size_bytes":5000,
         "mime_type":null,"container_format":"mpegts","duration_secs":5800.0,
         "video_tracks":[{"index":0,"codec":"h264","width":1920,"height":1080,
                          "frame_rate":null,"bit_rate":null,"hdr_format":null}],
         "audio_tracks":[],
         "subtitle_tracks":[
            {"origin":"embedded","index":3,"sidecar_id":null,
             "codec":"hdmv_pgs_subtitle","language":"eng","title":null,
             "is_default":true,"is_forced":false,"is_hearing_impaired":false,
             "is_text":false,"url":null,"webvtt_url":null}],
         "stream_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream",
         "download_url":"/v1/files/c1c1c1c1-0000-4000-8000-000000000001/download"}
    ],
    "page_info":{"has_next_page":false,"has_previous_page":false,
                 "start_cursor":null,"end_cursor":null}}"#;

/// A multi-part source (issue #233) carries every part in the server's
/// order with its own absolute stream URL and its own sidecars, a disc rip
/// (issue #234) its structure, and a sidecar subtitle (issue #189) the
/// URLs the player fetches it from -- resolved, so the player needs no
/// base URL of its own.
#[tokio::test]
async fn a_multi_part_disc_source_carries_its_parts_structure_and_sidecars() {
    let client = client_answering_sources(MULTI_PART_SOURCES).await;

    let views = client
        .media_sources(MEDIA_ID.to_owned())
        .await
        .expect("the sources decode");
    let source = &views[0];

    assert_eq!(
        source.disc_structure,
        Some(crate::capability::select::DiscStructure::BluRay)
    );
    let parts: Vec<(&str, Option<u32>, Option<f64>, &str)> = source
        .parts
        .iter()
        .map(|part| {
            (
                part.file_id.as_str(),
                part.part_number,
                part.duration_secs,
                part.stream_url.as_str(),
            )
        })
        .collect();
    assert_eq!(
        parts,
        vec![
            (
                "c1c1c1c1-0000-4000-8000-000000000001",
                Some(1),
                Some(3000.0),
                "https://beam.test/v1/files/c1c1c1c1-0000-4000-8000-000000000001/stream"
            ),
            (
                "c2c2c2c2-0000-4000-8000-000000000002",
                Some(2),
                Some(2800.0),
                "https://beam.test/v1/files/c2c2c2c2-0000-4000-8000-000000000002/stream"
            ),
        ]
    );
    assert!(source.contains_file("c2c2c2c2-0000-4000-8000-000000000002"));

    let embedded = &source.subtitle_tracks[0];
    assert_eq!(
        embedded.origin,
        crate::capability::select::SubtitleOrigin::Embedded
    );
    assert_eq!(embedded.index, Some(3));
    assert!(!embedded.is_text);
    assert_eq!(
        (embedded.url.as_deref(), embedded.webvtt_url.as_deref()),
        (None, None)
    );

    let sidecar = &source.parts[1].subtitle_tracks[0];
    assert_eq!(
        sidecar.origin,
        crate::capability::select::SubtitleOrigin::Sidecar
    );
    assert_eq!(
        sidecar.sidecar_id.as_deref(),
        Some("5d5d5d5d-0000-4000-8000-000000000002")
    );
    assert_eq!(sidecar.language.as_deref(), Some("spa"));
    assert!(sidecar.is_forced);
    assert_eq!(
        sidecar.webvtt_url.as_deref(),
        Some(
            "https://beam.test/v1/files/c2c2c2c2-0000-4000-8000-000000000002/subtitles/5d5d5d5d-0000-4000-8000-000000000002/webvtt"
        )
    );
    assert_eq!(
        sidecar.url.as_deref(),
        Some(
            "https://beam.test/v1/files/c2c2c2c2-0000-4000-8000-000000000002/subtitles/5d5d5d5d-0000-4000-8000-000000000002"
        )
    );
}

/// Resuming a multi-part movie in its second part queues every part and
/// starts in the second, each part with only its own subtitle files.
#[tokio::test]
async fn a_plan_queues_every_part_and_starts_in_the_one_named() {
    let client = client_answering_sources(MULTI_PART_SOURCES).await;

    let plan = client
        .playback_plan(
            Some(MEDIA_ID.to_owned()),
            "c2c2c2c2-0000-4000-8000-000000000002".to_owned(),
        )
        .await
        .expect("signed in, with a source to plan from");

    let files: Vec<&str> = plan.parts.iter().map(|p| p.file_id.as_str()).collect();
    assert_eq!(
        files,
        vec![
            "c1c1c1c1-0000-4000-8000-000000000001",
            "c2c2c2c2-0000-4000-8000-000000000002"
        ]
    );
    assert_eq!(plan.start_part_index, 1);
    assert_eq!(
        plan.parts[1].url,
        "https://beam.test/v1/files/c2c2c2c2-0000-4000-8000-000000000002/stream"
    );
    assert_eq!(plan.parts[0].duration_secs, Some(3000.0));
    assert!(plan.parts[0].sidecar_subtitles.is_empty());
    assert_eq!(
        plan.parts[1].sidecar_subtitles[0].language.as_deref(),
        Some("spa")
    );
    // Each part starts on the subtitle the server names for that part: none
    // for the first, the forced Spanish file beside the second (issue #329).
    // The source has no audio track, so no audio is named.
    assert_eq!(
        plan.parts[0].start_tracks,
        Some(StartTracks {
            audio_index: None,
            subtitle: None
        })
    );
    assert_eq!(
        plan.parts[1].start_tracks,
        Some(StartTracks {
            audio_index: None,
            subtitle: Some(StartSubtitle::Sidecar {
                sidecar_id: "5d5d5d5d-0000-4000-8000-000000000002".to_owned()
            }),
        })
    );
    assert_eq!(
        plan.headers.get("Cookie").map(String::as_str),
        Some("__Host-beam_session=opaque-value")
    );
    assert_eq!(plan.pinned_host, "beam.test");
    // The origin the player scopes the session to, and every part is on it.
    assert_eq!(plan.base_url, "https://beam.test");
    assert!(
        plan.parts
            .iter()
            .all(|part| part.url.starts_with("https://beam.test/"))
    );
}

/// A downloaded file played with no connection cannot list its source,
/// and still plays: alone, from the URL the player would have used.
#[tokio::test]
async fn a_plan_whose_source_cannot_be_listed_is_the_file_alone() {
    let (client, _) = client_answering(
        500,
        r#"{"type":"https://beam.justinchung.net/reference/errors/#internal","status":500}"#,
    )
    .await;

    let plan = client
        .playback_plan(
            Some(MEDIA_ID.to_owned()),
            "f1000000-0000-4000-8000-000000000001".to_owned(),
        )
        .await
        .expect("a failed lookup is not a failed plan");

    assert_eq!(plan.parts.len(), 1);
    assert_eq!(
        plan.parts[0].file_id,
        "f1000000-0000-4000-8000-000000000001"
    );
    assert_eq!(
        plan.parts[0].url,
        "https://beam.test/v1/files/f1000000-0000-4000-8000-000000000001/stream"
    );
    assert_eq!(plan.start_part_index, 0);
    assert_eq!(
        plan.parts[0].start_tracks, None,
        "with no source list the server named no tracks, so the player keeps its own choice"
    );
}

/// Without a title there is no source to look up: the plan is the file
/// alone, and nothing is asked of the server.
#[tokio::test]
async fn a_plan_without_a_title_is_the_file_alone_and_asks_nothing() {
    let (client, backend) = one_answer(500, r#"{"type":"about:blank","status":500}"#).await;

    let plan = client
        .playback_plan(None, "f1000000-0000-4000-8000-000000000001".to_owned())
        .await
        .expect("a plan of one file");

    assert_eq!(plan.parts.len(), 1);
    assert_eq!(
        plan.parts[0].url,
        "https://beam.test/v1/files/f1000000-0000-4000-8000-000000000001/stream"
    );
    assert_eq!(plan.start_part_index, 0);
    assert!(backend.recorded().is_empty(), "no title, so no lookup");
}

/// A server that never answers holds a start for the bounded lookup
/// only, then the file plays alone -- a download is not held for as long
/// as the OS takes to give up on a connection that drops every packet.
///
/// Tokio's paused clock advances only once the runtime is idle, so the
/// elapsed virtual time is exactly how long the plan waited.
#[tokio::test(start_paused = true)]
async fn a_plan_whose_source_lookup_never_answers_is_the_file_alone_once_bounded() {
    let (client, id, _) = signed_in_client().await;
    client
        .use_transport(
            &id,
            Arc::new(crate::transport::SilentBackend) as Arc<dyn crate::api::HttpBackend>,
        )
        .expect("the server is registered");
    let started = tokio::time::Instant::now();

    let plan = client
        .playback_plan(
            Some(MEDIA_ID.to_owned()),
            "f1000000-0000-4000-8000-000000000001".to_owned(),
        )
        .await
        .expect("a lookup that never answers is not a failed plan");

    assert_eq!(started.elapsed(), PLAYBACK_PLAN_LOOKUP_TIMEOUT);
    assert_eq!(plan.parts.len(), 1);
    assert_eq!(
        plan.parts[0].file_id,
        "f1000000-0000-4000-8000-000000000001"
    );
    assert_eq!(
        plan.parts[0].url,
        "https://beam.test/v1/files/f1000000-0000-4000-8000-000000000001/stream"
    );
    assert_eq!(plan.start_part_index, 0);
}

/// Two H.264 versions of one title: a 1080p file at 8 Mbps and a 720p
/// file at 3 Mbps.
const TWO_H264_SOURCES: &str = r#"{"items":[
    {"file_id":"a1a1a1a1-0000-4000-8000-000000000001","is_primary":true,
     "edition":null,"episode_span":null,"parts":[],
     "size_bytes":4000000000,"mime_type":"video/mp4","container_format":"mp4",
     "duration_secs":6300.0,
     "video_tracks":[{"index":0,"codec":"h264","width":1920,"height":1080,
                      "frame_rate":null,"bit_rate":8000000,"hdr_format":null}],
     "audio_tracks":[{"index":1,"codec":"aac","language":"eng","title":null,
                      "channels":2,"channel_layout":null,"sample_rate":null,
                      "bit_rate":null,"is_default":true,"is_forced":false}],
     "subtitle_tracks":[],
     "stream_url":"/v1/files/a1a1a1a1-0000-4000-8000-000000000001/stream",
     "download_url":"/v1/files/a1a1a1a1-0000-4000-8000-000000000001/download"},
    {"file_id":"b2b2b2b2-0000-4000-8000-000000000002","is_primary":false,
     "edition":null,"episode_span":null,"parts":[],
     "size_bytes":1500000000,"mime_type":"video/mp4","container_format":"mp4",
     "duration_secs":6300.0,
     "video_tracks":[{"index":0,"codec":"h264","width":1280,"height":720,
                      "frame_rate":null,"bit_rate":3000000,"hdr_format":null}],
     "audio_tracks":[{"index":1,"codec":"aac","language":"eng","title":null,
                      "channels":2,"channel_layout":null,"sample_rate":null,
                      "bit_rate":null,"is_default":true,"is_forced":false}],
     "subtitle_tracks":[],
     "stream_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/stream",
     "download_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/download"}
],
"page_info":{"has_next_page":false,"has_previous_page":false,
             "start_cursor":null,"end_cursor":null}}"#;

async fn client_answering_sources(body: &'static str) -> Arc<BeamClient> {
    let (client, id, _) = signed_in_client().await;
    let backend = Arc::new(CannedBackend::answering(200, "application/json", body));
    client
        .use_transport(&id, backend as Arc<dyn crate::api::HttpBackend>)
        .expect("the server is registered");
    client
}

#[tokio::test]
async fn a_downgrade_falls_back_from_the_server_sources_to_the_lighter_file() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );

    let downgrade = client
        .select_downgrade_source(
            MEDIA_ID.to_owned(),
            "a1a1a1a1-0000-4000-8000-000000000001".to_owned(),
        )
        .await
        .expect("the sources decode")
        .expect("the 720p file is lighter and plays");

    assert_eq!(
        downgrade.source.file_id,
        "b2b2b2b2-0000-4000-8000-000000000002"
    );
    assert_eq!(
        downgrade.reason,
        crate::SelectionReason::Downgraded { height: Some(720) }
    );
}

#[tokio::test]
async fn the_lightest_file_has_no_downgrade_and_that_is_not_an_error() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );

    let downgrade = client
        .select_downgrade_source(
            MEDIA_ID.to_owned(),
            "b2b2b2b2-0000-4000-8000-000000000002".to_owned(),
        )
        .await
        .expect("nothing lighter is an answer, not a failure");

    assert_eq!(downgrade, None);
}

#[tokio::test]
async fn a_downgrade_is_refused_before_the_device_profile_is_known() {
    // Without the profile there is no way to know which smaller file
    // plays, and guessing is how a stall becomes a decoder failure.
    let client = client_answering_sources(TWO_H264_SOURCES).await;

    let refused = client
        .select_downgrade_source(
            MEDIA_ID.to_owned(),
            "a1a1a1a1-0000-4000-8000-000000000001".to_owned(),
        )
        .await;

    assert!(
        matches!(refused, Err(BeamError::BadRequest { .. })),
        "{refused:?}"
    );
}

#[test]
fn the_rebuffer_monitor_carries_the_detectors_verdict_across_calls() {
    // The platform holds one monitor per player and calls it from the
    // player's event callbacks; the verdict must accumulate across those
    // calls, and `reset` must clear it for the next file.
    let monitor = RebufferMonitor::new();
    assert!(!monitor.stall_started(0));
    assert!(!monitor.stall_ended(1_000));
    assert!(!monitor.stall_started(10_000));
    assert!(!monitor.stall_ended(11_000));
    assert!(monitor.stall_started(20_000), "the third stall in a minute");
    assert!(monitor.poll(20_500));
    assert!(
        monitor.stall_ended(21_000),
        "the verdict stands once the stall ends"
    );

    monitor.reset();
    assert!(!monitor.poll(21_000));
}

// -- characterization: choosing a source ------------------------------

/// Two files nothing on a phone decodes.
const UNPLAYABLE_SOURCES: &str = r#"{"items":[
    {"file_id":"a1a1a1a1-0000-4000-8000-000000000001","is_primary":true,
     "edition":null,"episode_span":null,"parts":[],
     "size_bytes":4000,"mime_type":"video/mp4","container_format":"mp4",
     "duration_secs":60.0,
     "video_tracks":[{"index":0,"codec":"vp6","width":640,"height":480,
                      "frame_rate":null,"bit_rate":null,"hdr_format":null}],
     "audio_tracks":[],"subtitle_tracks":[],
     "stream_url":"/v1/files/a1a1a1a1-0000-4000-8000-000000000001/stream",
     "download_url":"/v1/files/a1a1a1a1-0000-4000-8000-000000000001/download"},
    {"file_id":"b2b2b2b2-0000-4000-8000-000000000002","is_primary":false,
     "edition":null,"episode_span":null,"parts":[],
     "size_bytes":2000,"mime_type":"video/mp4","container_format":"mp4",
     "duration_secs":60.0,
     "video_tracks":[{"index":0,"codec":"theora","width":640,"height":480,
                      "frame_rate":null,"bit_rate":null,"hdr_format":null}],
     "audio_tracks":[],"subtitle_tracks":[],
     "stream_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/stream",
     "download_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/download"}
],
"page_info":{"has_next_page":false,"has_previous_page":false,
             "start_cursor":null,"end_cursor":null}}"#;

#[tokio::test]
async fn a_title_nothing_here_can_play_is_not_found_with_the_first_reason() {
    let client = client_answering_sources(UNPLAYABLE_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );

    let refused = client
        .select_playback_source(MEDIA_ID.to_owned(), QualityPolicy::Highest, None)
        .await;

    assert_eq!(
        refused,
        Err(BeamError::NotFound {
            detail: "No VP6 decoder on this device".to_owned(),
            code: ABOUT_BLANK.to_owned(),
        })
    );
}

#[tokio::test]
async fn the_highest_playable_source_is_selected() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );

    let selection = client
        .select_playback_source(MEDIA_ID.to_owned(), QualityPolicy::Highest, None)
        .await
        .expect("both files play");

    assert_eq!(
        selection.source.file_id,
        "a1a1a1a1-0000-4000-8000-000000000001"
    );
}

const GRANTED_FILE: &str = "b2b2b2b2-0000-4000-8000-000000000002";

/// A grant is asked for of the file it names, as the signed-in session, and
/// both URLs come back absolute on the server's origin: an AirPlay receiver
/// or an external player is handed them with nothing else attached.
#[tokio::test]
async fn a_media_grant_is_asked_for_by_the_session_and_resolved_to_absolute_urls() {
    let (client, backend) = client_answering_in_turn(vec![(
        200,
        "application/json",
        r#"{"stream_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/stream?grant=abc_-9",
            "download_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/download?grant=abc_-9",
            "expires_at":"2026-03-01T20:00:00Z"}"#,
    )])
    .await;

    let grant = client
        .media_grant(GRANTED_FILE.to_owned())
        .await
        .expect("the server granted it");

    assert_eq!(
        grant,
        crate::ffi::MediaGrant {
            stream_url: format!("https://beam.test/v1/files/{GRANTED_FILE}/stream?grant=abc_-9"),
            download_url: format!(
                "https://beam.test/v1/files/{GRANTED_FILE}/download?grant=abc_-9"
            ),
            expires_at_unix: 1_772_395_200,
        }
    );
    let asked = backend.recorded().pop().expect("one request");
    assert_eq!(asked.method, reqwest::Method::POST);
    assert_eq!(asked.url.path(), format!("/v1/files/{GRANTED_FILE}/grant"));
    assert_eq!(cookies_of(&asked), vec!["__Host-beam_session=opaque-value"]);
}

/// A grant URL off the server's origin is no grant: it fails rather than
/// handing a player somewhere else.
#[tokio::test]
async fn a_media_grant_off_the_servers_origin_is_refused() {
    let (client, _) = client_answering_in_turn(vec![(
        200,
        "application/json",
        r#"{"stream_url":"https://elsewhere.test/stream?grant=abc",
            "download_url":"/v1/files/b2b2b2b2-0000-4000-8000-000000000002/download?grant=abc",
            "expires_at":"2026-03-01T20:00:00Z"}"#,
    )])
    .await;

    assert!(matches!(
        client.media_grant(GRANTED_FILE.to_owned()).await,
        Err(BeamError::InvalidServerUrl { .. })
    ));
}

/// A file the viewer may not see is the server's 404, and a malformed id
/// never reaches the server.
#[tokio::test]
async fn a_media_grant_of_a_hidden_or_malformed_file_is_refused() {
    let (client, _) = client_answering(
        404,
        r#"{"type":"https://beam.justinchung.net/reference/errors/#file-not-found",
            "title":"File not found","status":404,"detail":"File not found"}"#,
    )
    .await;

    assert!(matches!(
        client.media_grant(GRANTED_FILE.to_owned()).await,
        Err(BeamError::NotFound { .. })
    ));
    assert!(matches!(
        client.media_grant("not-a-uuid".to_owned()).await,
        Err(BeamError::BadRequest { .. })
    ));
}

/// Each part's chapters, spans and sheets are its own, and the sheets are
/// addressed on the server. A server from before them sends none.
#[tokio::test]
async fn a_plan_carries_what_each_part_has_to_show() {
    const FILM: &str = r#"{"items":[
        {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","is_primary":true,
         "parts":[
            {"file_id":"c1c1c1c1-0000-4000-8000-000000000001","size_bytes":1,
             "subtitle_tracks":[],
             "chapters":[{"start_ms":0,"end_ms":5000,"title":"Overture"},
                         {"start_ms":5000,"end_ms":9000}],
             "markers":[{"kind":"intro","start_ms":10,"end_ms":20},
                        {"kind":"sponsor","start_ms":20,"end_ms":30},
                        {"kind":"credits","start_ms":80,"end_ms":90}],
             "trickplay":{"interval_ms":10000,"tile_width":320,"tile_height":180,
                "columns":10,"rows":10,"tile_count":1,
                "sheet_urls":["/v1/files/c1c1c1c1-0000-4000-8000-000000000001/trickplay/0"]},
             "stream_url":"/v1/files/1/stream","download_url":"/v1/files/1/download"},
            {"file_id":"c1c1c1c1-0000-4000-8000-000000000002","size_bytes":1,
             "subtitle_tracks":[],
             "stream_url":"/v1/files/2/stream","download_url":"/v1/files/2/download"}],
         "size_bytes":2,"video_tracks":[],"audio_tracks":[],"subtitle_tracks":[],
         "stream_url":"/v1/files/1/stream","download_url":"/v1/files/1/download"}],
        "page_info":{"has_next_page":false,"has_previous_page":false}}"#;
    let (client, _) = one_answer(200, FILM).await;

    let plan = client
        .playback_plan(
            Some(MEDIA_ID.to_owned()),
            "c1c1c1c1-0000-4000-8000-000000000001".to_owned(),
        )
        .await
        .expect("planned");

    let [first, second] = plan.parts.as_slice() else {
        panic!("two parts, not {}", plan.parts.len());
    };
    assert_eq!(
        first
            .chapters
            .iter()
            .map(|it| (it.start_ms, it.end_ms, it.title.as_deref()))
            .collect::<Vec<_>>(),
        [(0, 5000, Some("Overture")), (5000, 9000, None)]
    );
    assert_eq!(
        first
            .markers
            .iter()
            .map(|it| (it.kind, it.start_ms, it.end_ms))
            .collect::<Vec<_>>(),
        [(MarkerKind::Intro, 10, 20), (MarkerKind::Credits, 80, 90)],
        "a kind this build cannot name is left out"
    );
    assert_eq!(
        first
            .trickplay
            .clone()
            .and_then(|sheets| trickplay_tile(sheets, 0))
            .map(|tile| tile.sheet_url)
            .as_deref(),
        Some("https://beam.test/v1/files/c1c1c1c1-0000-4000-8000-000000000001/trickplay/0")
    );
    assert!(second.chapters.is_empty() && second.markers.is_empty());
    assert_eq!(second.trickplay, None);
}

#[tokio::test]
async fn selection_is_refused_before_the_profile_is_set() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;

    assert!(matches!(
        client
            .select_playback_source(MEDIA_ID.to_owned(), QualityPolicy::Highest, None)
            .await,
        Err(BeamError::BadRequest { .. })
    ));
}

/// A server whose probe arrives in pieces, each after some milliseconds.
#[derive(Debug)]
struct ProbeBackend {
    clock: Arc<TestClock>,
    pieces: Vec<(u64, usize)>,
    /// Whether it says nothing more, rather than ending, after the last.
    hangs: bool,
    asked: std::sync::atomic::AtomicUsize,
}

/// The body of a [`ProbeBackend`]'s answer.
struct Pieces {
    clock: Arc<TestClock>,
    left: std::collections::VecDeque<(u64, usize)>,
    hangs: bool,
}

impl http_body::Body for Pieces {
    type Data = &'static [u8];
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        static ZEROS: [u8; 1 << 20] = [0; 1 << 20];
        let Some((after_ms, bytes)) = self.left.pop_front() else {
            return if self.hangs {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(None)
            };
        };
        self.clock.advance_ms(after_ms);
        std::task::Poll::Ready(Some(Ok(http_body::Frame::data(&ZEROS[..bytes]))))
    }
}

impl crate::api::HttpBackend for ProbeBackend {
    fn execute(
        &self,
        request: ::http::Request<crate::api::HttpBody>,
    ) -> crate::api::ExecuteFuture<'_> {
        assert_eq!(request.uri().path(), "/v1/link-probe");
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let body = Pieces {
            clock: Arc::clone(&self.clock),
            left: self.pieces.iter().copied().collect(),
            hangs: self.hangs,
        };
        Box::pin(async move {
            Ok(::http::Response::builder()
                .status(200)
                .header("content-type", "application/octet-stream")
                .body(crate::api::HttpBody::wrap(body))
                .expect("a canned response is well-formed"))
        })
    }
}

/// A signed-in client whose server sends a probe as `pieces`.
async fn client_probing(
    pieces: Vec<(u64, usize)>,
    hangs: bool,
) -> (Arc<BeamClient>, Arc<TestClock>, Arc<ProbeBackend>) {
    let (client, id, _storage, clock) = clocked_client().await;
    let backend = Arc::new(ProbeBackend {
        clock: Arc::clone(&clock),
        pieces,
        hangs,
        asked: std::sync::atomic::AtomicUsize::new(0),
    });
    client
        .use_transport(
            &id,
            Arc::clone(&backend) as Arc<dyn crate::api::HttpBackend>,
        )
        .expect("registered");
    (client, clock, backend)
}

#[tokio::test]
async fn the_link_is_measured_once_for_each_network_and_again_when_that_is_old() {
    // A slow start, then 125 kB each 100 ms: 10 Mbit/s.
    let mut pieces = vec![(300, 1_000), (100, 20_000)];
    pieces.extend([(100, 125_000); 10]);
    let (client, clock, backend) = client_probing(pieces, false).await;
    let asked = || backend.asked.load(std::sync::atomic::Ordering::SeqCst);

    assert_eq!(client.link_speed("wifi".to_owned(), false).await, None);
    assert_eq!(asked(), 0, "a metered connection is not spent on a guess");

    let ten = Some(10_000_000);
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(client.link_speed("wifi".to_owned(), false).await, ten);
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(asked(), 1);
    assert_eq!(client.link_speed("mobile".to_owned(), true).await, ten);
    assert_eq!(asked(), 2, "another network is another link");

    clock.advance_secs(600);
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(asked(), 3);
}

/// Waiting for the last byte would hold up the first play by as long as the
/// link is slow.
#[tokio::test(start_paused = true)]
async fn a_probe_that_does_not_end_is_judged_by_what_arrived() {
    let (client, _, _) = client_probing(vec![(100, 1_000), (1_000, 125_000)], true).await;
    let began = tokio::time::Instant::now();
    assert_eq!(
        client.link_speed("wifi".to_owned(), true).await,
        Some(1_000_000)
    );
    assert_eq!(began.elapsed(), std::time::Duration::from_millis(2_500));
}

#[tokio::test]
async fn a_link_that_cannot_be_measured_is_unknown_and_asked_about_again() {
    let (client, backend) = client_answering_in_turn(vec![
        (429, "application/problem+json", "{}"),
        (429, "application/problem+json", "{}"),
    ])
    .await;
    for _ in 0..2 {
        assert_eq!(client.link_speed("wifi".to_owned(), true).await, None);
    }
    assert_eq!(backend.recorded().len(), 2, "a refusal is not remembered");
}

#[tokio::test]
async fn a_server_is_reachable_when_it_answers_anything_at_all() {
    let (unwell, _) = client_answering(503, "{}").await;
    assert!(unwell.is_server_reachable().await);

    let (gone, id, _storage, _clock) = clocked_client().await;
    gone.use_transport(&id, Arc::new(CannedBackend::unreachable()))
        .expect("registered");
    assert!(!gone.is_server_reachable().await);
}

/// The link's speed reaches the choice, and what each version needs reaches
/// the picker.
#[tokio::test]
async fn a_slow_link_starts_the_version_it_carries() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );
    let sources = client
        .media_sources(MEDIA_ID.to_owned())
        .await
        .expect("listed");
    let [heavy, light] = {
        let mut needs: Vec<_> = sources
            .iter()
            .map(|source| (source.required_bps.expect("known"), source.file_id.clone()))
            .collect();
        needs.sort();
        needs.reverse();
        <[_; 2]>::try_from(needs).expect("two versions")
    };
    for (link_bps, expected) in [
        (None, &heavy),
        (Some(heavy.0), &heavy),
        (Some(light.0), &light),
    ] {
        let chosen = client
            .select_playback_source(MEDIA_ID.to_owned(), QualityPolicy::Highest, link_bps)
            .await
            .expect("chosen");
        assert_eq!(chosen.source.file_id, expected.1, "{link_bps:?}");
    }
}
