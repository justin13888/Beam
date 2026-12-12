//! The pure decisions inside a source, one at a time (issue #527).
//!
//! `sources_tests.rs` drives the catalog end to end through the metadata
//! service; these pin what it cannot reach case by case: which probed values
//! a track reports and which it drops as unknown, when a file spans episodes,
//! and which subtitle files are worth converting.

use beam_domain::models::sidecar::SubtitleFormat;
use beam_domain::models::stream::{
    AudioStreamMetadata, StreamMetadata, StreamType, VideoStreamMetadata,
};
use beam_domain::models::{MediaFileContent, MediaStream};
use uuid::Uuid;

use super::{episode_span, has_webvtt_rendition, tracks};

fn stream(index: u32, stream_type: StreamType, metadata: StreamMetadata) -> MediaStream {
    MediaStream {
        id: Uuid::new_v4(),
        file_id: Uuid::nil(),
        index,
        stream_type,
        codec: "codec".to_string(),
        metadata,
    }
}

fn video(frame_rate: Option<f64>, bit_rate: Option<u64>) -> MediaStream {
    stream(
        0,
        StreamType::Video,
        StreamMetadata::Video(VideoStreamMetadata {
            width: 1920,
            height: 1080,
            frame_rate,
            bit_rate,
            color_space: None,
            color_range: None,
            hdr_format: None,
        }),
    )
}

fn audio(sample_rate: u32, bit_rate: Option<u64>) -> MediaStream {
    stream(
        1,
        StreamType::Audio,
        StreamMetadata::Audio(AudioStreamMetadata {
            language: None,
            title: None,
            channels: 2,
            sample_rate,
            channel_layout: None,
            bit_rate,
            is_default: true,
            is_forced: false,
        }),
    )
}

/// A probe reports an unknown rate as zero, and a damaged one as NaN or
/// infinity; a client shown any of those as a frame rate mis-sizes its
/// decoder or prints nonsense, so only a finite, positive rate is reported.
#[test]
fn a_video_track_reports_only_a_finite_positive_frame_rate() {
    for (probed, reported) in [
        (Some(23.976), Some(23.976)),
        (Some(0.0), None),
        (Some(-1.0), None),
        (Some(f64::NAN), None),
        (Some(f64::INFINITY), None),
        (None, None),
    ] {
        let tracks = tracks(Uuid::nil(), vec![video(probed, None)], Vec::new());
        assert_eq!(tracks.video[0].frame_rate, reported, "probed {probed:?}");
    }
}

#[test]
fn a_zero_bit_rate_or_sample_rate_is_unknown_and_any_other_is_reported() {
    for (probed, reported) in [(Some(8_000_000), Some(8_000_000)), (Some(0), None)] {
        let tracks = tracks(Uuid::nil(), vec![video(None, probed)], Vec::new());
        assert_eq!(tracks.video[0].bit_rate, reported, "probed {probed:?}");
    }
    for (probed, reported) in [(48_000, Some(48_000)), (0, None)] {
        let tracks = tracks(Uuid::nil(), vec![audio(probed, None)], Vec::new());
        assert_eq!(tracks.audio[0].sample_rate, reported, "probed {probed}");
    }
    for (probed, reported) in [(Some(640_000), Some(640_000)), (Some(0), None)] {
        let tracks = tracks(Uuid::nil(), vec![audio(48_000, probed)], Vec::new());
        assert_eq!(tracks.audio[0].bit_rate, reported, "probed {probed:?}");
    }
}

/// A file labelled with an episode run spans episodes only when the run
/// ends after the episode it is a file of; a "run" ending on that same
/// episode is the one episode, which lends the file its duration.
#[test]
fn a_file_spans_episodes_only_when_its_run_ends_after_its_episode() {
    let file = |last_episode_number| {
        let mut file = beam_domain::test_utils::media_file(Uuid::nil(), "/shows/S01E01.mkv");
        file.content = Some(MediaFileContent::Episode {
            episode_id: Uuid::nil(),
            last_episode_number,
        });
        file
    };

    let span = episode_span(&file(Some(3)), Some(1)).expect("episodes 1 to 3");
    assert_eq!(
        (span.first_episode_number, span.last_episode_number),
        (1, 3)
    );
    for (last, episode) in [(Some(1), Some(1)), (None, Some(1)), (Some(3), None)] {
        assert!(
            episode_span(&file(last), episode).is_none(),
            "last {last:?}, episode {episode:?}"
        );
    }
}

/// The cap exists to bound one request's work, not to turn away ordinary
/// subtitles: a SubRip of a few megabytes -- dozens of times a feature
/// film's -- is still converted, and a styled format never is.
#[test]
fn a_subrip_of_a_few_megabytes_still_has_a_webvtt_rendition() {
    let few_megabytes = 3 * 1024 * 1024;
    assert!(has_webvtt_rendition(SubtitleFormat::Srt, few_megabytes));
    assert!(has_webvtt_rendition(SubtitleFormat::Vtt, few_megabytes));
    assert!(!has_webvtt_rendition(SubtitleFormat::Ass, 10));
}
