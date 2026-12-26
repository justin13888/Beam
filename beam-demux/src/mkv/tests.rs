use super::*;
use crate::byte_source::InMemoryByteSource;
use crate::test_media::{Block, TrackSpec, block, indexed_matroska};

// Real containers, not a hand-built element tree. See fixtures/README.md.
const H264: &[u8] = include_bytes!("../../../beam-client-core/fixtures/h264.mkv");
const HEVC: &[u8] = include_bytes!("../../../beam-client-core/fixtures/hevc.mkv");
const H264_AAC: &[u8] = include_bytes!("../../../beam-client-core/fixtures/h264_aac.mkv");
const VP9_OPUS: &[u8] = include_bytes!("../../../beam-client-core/fixtures/vp9_opus.webm");
/// H.264 with a keyframe every third frame: at 0.0s, 0.2s and 0.4s.
const H264_GOP3: &[u8] = include_bytes!("../../../beam-client-core/fixtures/h264_gop3.mkv");
/// H.264 with a SubRip subtitle track beside it.
const H264_SRT: &[u8] = include_bytes!("../../../beam-client-core/fixtures/h264_srt.mkv");

fn extractor(bytes: &[u8]) -> Arc<MatroskaExtractor> {
    MatroskaExtractor::open(Arc::new(InMemoryByteSource::new(bytes.to_vec())))
        .expect("fixture should open")
}

fn drain(extractor: &MatroskaExtractor) -> Vec<EncodedSample> {
    let mut samples = Vec::new();
    while let Some(sample) = extractor.next_sample().expect("read should succeed") {
        samples.push(sample);
    }
    samples
}

/// The reader fetches in windows a cluster's worth wide, so opening a
/// small file and reading every sample of it is one request, not one per
/// element. Over a network that is the difference between opening a file
/// and waiting on it.
#[test]
fn opening_and_reading_a_small_file_is_one_fetch() {
    let source = Arc::new(InMemoryByteSource::new(H264_AAC.to_vec()));
    let extractor = MatroskaExtractor::open(source.clone() as Arc<dyn ByteSource>).expect("opens");

    drain(&extractor);

    assert_eq!(source.read_count(), 1);
}

#[test]
fn a_single_video_track_is_described_from_the_container() {
    let extractor = extractor(H264);
    let tracks = extractor.tracks();

    assert_eq!(tracks.len(), 1);
    let video = &tracks[0];
    assert_eq!(video.kind, TrackKind::Video);
    assert_eq!(video.video_codec, Some(VideoCodec::H264));
    assert_eq!(video.audio_codec, None);
    assert_eq!((video.width, video.height), (64, 64));
}

/// A subtitle track is described as one, with its format, so a player
/// can offer it or say why it cannot.
#[test]
fn a_subtitle_track_is_described_with_its_format() {
    let tracks = extractor(H264_SRT).tracks();

    let subtitle = tracks
        .iter()
        .find(|track| track.kind == TrackKind::Subtitle)
        .expect("the fixture's SubRip track");
    assert_eq!(subtitle.subtitle_format, Some(SubtitleFormat::SubRip));
    assert_eq!(subtitle.video_codec, None);
    assert_eq!(subtitle.audio_codec, None);
}

#[test]
fn codec_private_bytes_are_handed_over_verbatim() {
    // The platform builds its format description from these; an extractor
    // that dropped or reinterpreted them would leave a decoder that cannot
    // be configured, which surfaces as a black picture rather than as an
    // error.
    let h264 = extractor(H264);
    let avcc = &h264.tracks()[0].codec_private;
    assert!(!avcc.is_empty(), "H.264 track carried no avcC");
    // An avcC record opens with configurationVersion == 1.
    assert_eq!(avcc[0], 1);

    let hevc = extractor(HEVC);
    let hvcc = &hevc.tracks()[0].codec_private;
    assert!(!hvcc.is_empty(), "HEVC track carried no hvcC");
    assert_eq!(hevc.tracks()[0].video_codec, Some(VideoCodec::H265));
}

#[test]
fn a_two_track_file_describes_both_kinds() {
    let extractor = extractor(H264_AAC);
    let tracks = extractor.tracks();

    assert_eq!(tracks.len(), 2);
    let video = tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
        .expect("no video track");
    let audio = tracks
        .iter()
        .find(|track| track.kind == TrackKind::Audio)
        .expect("no audio track");

    assert_eq!(video.video_codec, Some(VideoCodec::H264));
    assert_eq!(audio.audio_codec, Some(AudioCodec::Aac));
    assert_eq!(audio.sample_rate, 44_100);
    assert_eq!(audio.channels, 1);
    assert_ne!(video.number, audio.number);
}

#[test]
fn webm_is_read_through_the_same_path_as_matroska() {
    // WebM is a Matroska subset. If this needed its own branch, the branch
    // would be the bug.
    let extractor = extractor(VP9_OPUS);
    let tracks = extractor.tracks();

    assert_eq!(tracks.len(), 2);
    assert!(
        tracks
            .iter()
            .any(|track| track.video_codec == Some(VideoCodec::Vp9))
    );
    assert!(
        tracks
            .iter()
            .any(|track| track.audio_codec == Some(AudioCodec::Opus))
    );
}

#[test]
fn every_sample_belongs_to_a_declared_track_and_carries_bytes() {
    let extractor = extractor(H264_AAC);
    let declared: HashSet<u64> = extractor
        .tracks()
        .iter()
        .map(|track| track.number)
        .collect();

    let samples = drain(&extractor);

    assert!(!samples.is_empty(), "fixture yielded no samples");
    for sample in &samples {
        assert!(
            declared.contains(&sample.track),
            "sample on undeclared track {}",
            sample.track
        );
        assert!(!sample.data.is_empty(), "sample carried no bytes");
        assert!(sample.pts_seconds >= 0.0);
    }
}

#[test]
fn presentation_timestamps_stay_within_the_declared_duration() {
    // Catches a units error in the timestamp-scale conversion, which would
    // otherwise show up as playback that runs a thousand times too fast.
    let extractor = extractor(H264_AAC);
    let duration = extractor
        .duration_seconds()
        .expect("fixture declares a duration");

    assert!(
        (0.55..0.7).contains(&duration),
        "duration {duration}s is not the fixture's ~0.6s"
    );
    for sample in drain(&extractor) {
        assert!(
            sample.pts_seconds <= duration + 0.5,
            "sample at {}s is past a {duration}s file",
            sample.pts_seconds
        );
    }
}

#[test]
fn the_first_video_sample_is_one_a_decoder_can_start_from() {
    let extractor = extractor(H264);

    let first = extractor
        .next_sample()
        .expect("read should succeed")
        .expect("fixture yielded no samples");

    assert!(first.is_keyframe);
}

#[test]
fn selecting_one_track_excludes_the_other() {
    let extractor = extractor(H264_AAC);
    let audio = extractor
        .tracks()
        .into_iter()
        .find(|track| track.kind == TrackKind::Audio)
        .expect("no audio track");

    extractor.select_tracks(vec![audio.number]);

    let samples = drain(&extractor);
    assert!(!samples.is_empty(), "audio-only selection yielded nothing");
    assert!(
        samples.iter().all(|sample| sample.track == audio.number),
        "a deselected track still produced samples"
    );
}

#[test]
fn selecting_no_tracks_yields_no_samples_rather_than_all_of_them() {
    // An empty selection is a caller's bug. Reading it as "everything"
    // would hide that bug behind every track playing at once.
    let extractor = extractor(H264_AAC);

    extractor.select_tracks(Vec::new());

    assert_eq!(extractor.next_sample().expect("read should succeed"), None);
}

#[test]
fn a_seek_lands_on_a_keyframe_at_or_before_the_requested_position() {
    // The reason `seek` does not simply forward to the container: Matroska
    // positions at the first frame at or after a timestamp, which is
    // usually not a keyframe, and a decoder handed one renders nothing.
    let extractor = extractor(H264);
    let duration = extractor.duration_seconds().unwrap_or(0.6);
    let target = duration / 2.0;

    let landed = extractor.seek(target).expect("seek should succeed");

    assert!(
        landed <= target + f64::EPSILON,
        "seek landed at {landed}s, past the requested {target}s"
    );
    let next = extractor
        .next_sample()
        .expect("read should succeed")
        .expect("no sample after seek");
    assert!(next.is_keyframe, "the sample after a seek is not decodable");
    assert!((next.pts_seconds - landed).abs() < 0.05);
}

/// Between keyframes, a seek lands on the one before the target -- not
/// the first, and not the one after.
#[test]
fn a_seek_between_keyframes_lands_on_the_keyframe_before_it() {
    let extractor = extractor(H264_GOP3);

    let landed = extractor.seek(0.3).expect("seek should succeed");

    assert!((landed - 0.2).abs() < 0.01, "landed at {landed}s");
    let next = extractor
        .next_sample()
        .expect("read should succeed")
        .expect("a sample after the seek");
    assert!(next.is_keyframe);
    assert!((next.pts_seconds - landed).abs() < 0.01);
}

/// A block that states its duration has it converted from ticks to
/// seconds with the same scale as its timestamp: the WebM fixture's final
/// Opus block is a few milliseconds, not thousands of seconds.
#[test]
fn a_stated_block_duration_is_in_seconds() {
    let durations: Vec<f64> = drain(&extractor(VP9_OPUS))
        .iter()
        .filter_map(|sample| sample.duration_seconds)
        .collect();

    assert!(!durations.is_empty(), "the fixture states a block duration");
    for duration in durations {
        assert!((0.001..0.1).contains(&duration), "{duration}s");
    }
}

/// A seek onto a keyframe's own timestamp lands on that keyframe.
#[test]
fn a_seek_onto_a_keyframe_lands_exactly_on_it() {
    let extractor = extractor(H264_GOP3);

    let landed = extractor.seek(0.4).expect("seek should succeed");

    assert!((landed - 0.4).abs() < 0.01, "landed at {landed}s");
}

#[test]
fn seeking_to_the_start_rewinds_to_the_first_sample() {
    let extractor = extractor(H264);
    let first = extractor
        .next_sample()
        .expect("read should succeed")
        .expect("fixture yielded no samples");
    drain(&extractor);

    let landed = extractor.seek(0.0).expect("seek should succeed");
    let after = extractor
        .next_sample()
        .expect("read should succeed")
        .expect("nothing after rewinding");

    assert_eq!(landed, 0.0);
    assert_eq!(after.pts_seconds, first.pts_seconds);
    assert_eq!(after.data, first.data);
}

#[test]
fn a_negative_seek_is_treated_as_the_start_rather_than_refused() {
    // A player subtracting a skip interval near zero produces this
    // routinely; failing the call would turn "skip back 10s at 3s" into an
    // error dialog.
    let extractor = extractor(H264);

    assert_eq!(extractor.seek(-5.0).expect("seek should succeed"), 0.0);
}

#[test]
fn seeking_past_the_end_reports_end_of_file_rather_than_failing() {
    let extractor = extractor(H264);

    extractor.seek(3_600.0).expect("seek should succeed");

    assert_eq!(extractor.next_sample().expect("read should succeed"), None);
}

#[test]
fn an_audio_only_selection_seeks_exactly_because_every_frame_decodes() {
    let extractor = extractor(H264_AAC);
    let audio = extractor
        .tracks()
        .into_iter()
        .find(|track| track.kind == TrackKind::Audio)
        .expect("no audio track");
    extractor.select_tracks(vec![audio.number]);

    let landed = extractor.seek(0.3).expect("seek should succeed");

    assert!((landed - 0.3).abs() < f64::EPSILON);
}

#[test]
fn bytes_that_are_not_a_container_are_refused_rather_than_parsed() {
    let source = Arc::new(InMemoryByteSource::new(vec![0_u8; 4096]));

    let error = MatroskaExtractor::open(source).expect_err("expected refusal");

    assert!(
        matches!(error, ExtractorError::Malformed { .. }),
        "expected Malformed, got {error:?}"
    );
}

#[test]
fn an_empty_source_is_refused_rather_than_opening_an_empty_file() {
    let source = Arc::new(InMemoryByteSource::new(Vec::new()));

    assert!(MatroskaExtractor::open(source).is_err());
}

/// The case `a_corrupted_file_never_panics` found and then spun on for
/// seven hours (#545): one byte turns the Segment's leading SeekHead ID
/// into a CRC-32 ID, and matroska-demuxer before 0.8.3 re-read that CRC-32
/// header forever (hasenbanck/matroska-demuxer#29).
///
/// Run off the test thread with a deadline, so a regression fails here
/// instead of hanging the whole suite as the original did.
#[test]
fn a_segment_that_opens_with_a_crc_element_is_refused_rather_than_looped_on() {
    const SEEK_HEAD_ID: [u8; 4] = [0x11, 0x4D, 0x9B, 0x74];
    const CRC32_ID: u8 = 0xBF;
    let mut bytes = HEVC.to_vec();
    let at = bytes
        .windows(SEEK_HEAD_ID.len())
        .position(|window| window == SEEK_HEAD_ID)
        .expect("the fixture opens its Segment with a SeekHead");
    bytes[at] = CRC32_ID;

    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let outcome = MatroskaExtractor::open(Arc::new(InMemoryByteSource::new(bytes)));
        let _ = send.send(outcome.map(|_| ()));
    });
    let outcome = receive
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("open never returned");

    assert!(
        matches!(outcome, Err(ExtractorError::Malformed { .. })),
        "expected a malformed container, got {outcome:?}"
    );
}

/// The parser reads the error a stalled guard injects as end of file and
/// can report success. That success must not reach the caller: a call
/// that went round in circles read a corrupt file, not a finished one.
#[test]
fn a_call_that_stalled_is_refused_even_when_the_parser_reports_success() {
    let progress = Arc::new(ProgressGuard::new(0));
    let mut reader = GuardedReader::new(
        ByteSourceReader::new(Arc::new(InMemoryByteSource::new(H264.to_vec()))),
        Arc::clone(&progress),
    );

    let outcome = guard_parse(&progress, || {
        use std::io::{Read, Seek, SeekFrom};
        let mut byte = [0_u8];
        let _ = reader.read_exact(&mut byte);
        let _ = reader.seek(SeekFrom::Start(0));
        let _ = reader.read_exact(&mut byte);
        Ok::<bool, ExtractorError>(false)
    });

    match outcome {
        Err(ExtractorError::Malformed { detail }) => assert!(detail.contains("progress")),
        other => panic!("expected a malformed container, got {other:?}"),
    }
}

#[test]
fn a_failing_byte_source_is_reported_as_a_source_failure_not_a_corrupt_file() {
    // The distinction this asserts is the whole reason the reader keeps a
    // fault log: both arrive at the parser as an unexpected EOF, but one is
    // worth retrying and the other never is, and the UI says different
    // things. Compare against the truncated-container case below, which
    // produces the same io::Error and must classify the other way.
    let source = Arc::new(InMemoryByteSource::failing_after(H264_AAC.to_vec(), 0));

    let outcome = MatroskaExtractor::open(source).and_then(|extractor| {
        while extractor.next_sample()?.is_some() {}
        Ok(())
    });

    match outcome {
        Err(ExtractorError::Source { .. }) => {}
        other => panic!("expected a source failure, got {other:?}"),
    }
}

#[test]
fn a_truncated_container_fails_rather_than_reporting_a_short_file() {
    // Half a file parses far enough to look valid, so this is the case a
    // length check alone would miss.
    let half = H264_AAC.len() / 2;
    let source = Arc::new(InMemoryByteSource::new(H264_AAC[..half].to_vec()));

    let outcome = MatroskaExtractor::open(source).and_then(|extractor| {
        while extractor.next_sample()?.is_some() {}
        Ok(())
    });

    match outcome {
        Err(ExtractorError::Malformed { .. }) => {}
        other => panic!("expected a malformed container, got {other:?}"),
    }
}

#[test]
fn every_container_this_extractor_reports_is_one_it_can_actually_open() {
    // The list feeds the platform's DeviceProfile, and a container claimed
    // here but unopenable would have `select_source` offer a file that
    // cannot play. Derived from the fixtures rather than restated.
    for (bytes, extension) in [(H264, "mkv"), (VP9_OPUS, "webm")] {
        assert!(
            CONTAINERS.contains(&extension),
            "{extension} is openable but unreported"
        );
        assert!(
            MatroskaExtractor::open(Arc::new(InMemoryByteSource::new(bytes.to_vec()))).is_ok(),
            "{extension} is reported but did not open"
        );
    }
}

#[test]
fn subtitle_codec_ids_map_to_their_formats() {
    for (codec_id, expected) in [
        ("S_TEXT/UTF8", SubtitleFormat::SubRip),
        ("S_TEXT/ASS", SubtitleFormat::Ass),
        ("S_TEXT/WEBVTT", SubtitleFormat::WebVtt),
        ("S_HDMV/PGS", SubtitleFormat::Pgs),
        ("S_VOBSUB", SubtitleFormat::VobSub),
        ("S_SOMETHING/ELSE", SubtitleFormat::Unknown),
    ] {
        assert_eq!(subtitle_format(codec_id), expected);
    }
}

#[test]
fn a_frame_with_no_keyframe_flag_is_treated_as_decodable() {
    // BlockGroup frames carry no flag. Assuming "not a keyframe" would
    // mean a seek finds no start point and never renders; assuming
    // "keyframe" costs at most one corrupt picture.
    let mut frame = Frame {
        is_keyframe: None,
        ..Frame::default()
    };
    assert!(is_keyframe(&frame));

    frame.is_keyframe = Some(false);
    assert!(!is_keyframe(&frame));
}

/// A film with a keyframe every ten seconds, each picture its own cluster.
fn long_film() -> Vec<u8> {
    let blocks: Vec<Block> = (0..600)
        .map(|index| block(1, index * 1000, index % 10 == 0, &[1; 60_000]))
        .collect();
    indexed_matroska(&[TrackSpec::h264(1)], &blocks)
}

/// Finding a keyframe by reading back from the target costs the film between
/// them several times over, on every seek, over a network.
#[test]
fn a_seek_goes_straight_to_the_keyframe_the_index_names() {
    let source = Arc::new(InMemoryByteSource::new(long_film()));
    let extractor = MatroskaExtractor::open(source.clone() as Arc<dyn ByteSource>).expect("opens");
    let opening = source.read_count();
    assert!(opening <= 2, "opening took {opening} reads");

    assert_eq!(extractor.seek(309.0).expect("seeks"), 300.0);
    let sample = extractor.next_sample().expect("reads").expect("a sample");
    assert_eq!((sample.pts_seconds, sample.is_keyframe), (300.0, true));
    let seeking = source.read_count() - opening;
    assert!(seeking <= 3, "seeking took {seeking} reads");
}

/// An index naming a frame no decoder can start on is not followed.
#[test]
fn an_index_that_is_wrong_is_not_believed() {
    let mut film = long_film();
    // Every cue ten seconds out: the time is the first child of its point.
    const CUE_TIME_HEADER: [u8; 9] = [0xB3, 1, 0, 0, 0, 0, 0, 0, 8];
    for at in 0..film.len() - 17 {
        if film[at..at + 9] == CUE_TIME_HEADER {
            let time = u64::from_be_bytes(film[at + 9..at + 17].try_into().unwrap());
            film[at + 9..at + 17].copy_from_slice(&(time + 3000).to_be_bytes());
        }
    }
    let extractor = extractor(&film);

    let landed = extractor.seek(309.0).expect("seeks");
    let sample = extractor.next_sample().expect("reads").expect("a sample");
    assert!(sample.is_keyframe);
    assert_eq!(landed, sample.pts_seconds);
}
