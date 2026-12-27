//! Container demuxing the client owns, because no server will do it.
//!
//! [ADR-0004] commits Beam to direct play: the server never transcodes and
//! never remuxes, so the container is delivered exactly as it sits on disk.
//! That is fine on Android, where Media3 demuxes Matroska natively, and it is
//! not fine on Apple, where AVFoundation demuxes MP4, MOV and a handful of
//! others and simply cannot open an `.mkv` -- which is a large share of a
//! typical self-hosted library.
//!
//! There are only two honest answers to that: tell the viewer the file will
//! never play, or demux it ourselves. This module is the second. It reads
//! Matroska and WebM and hands out **encoded** samples with the codec-private
//! bytes needed to build a decoder; it decodes nothing. Decoding stays with
//! the platform's hardware decoders, which is the whole reason a native client
//! is worth writing ([ADR-0012]).
//!
//! The split is deliberate and is the boundary to defend in review:
//!
//! | Concern | Owner |
//! |---|---|
//! | Fetching bytes | the platform, via [`crate::ports::byte_source::ByteSource`] |
//! | Parsing the container | `beam-demux`, which this module exposes over UniFFI |
//! | Building format descriptions, decoding, rendering, A/V sync | the platform |
//!
//! Nothing here is Apple-specific. Android does not need it today because
//! Media3 already demuxes Matroska, but a future GTK client would. The browser
//! does, and uses `beam-demux` directly ([ADR-0025]).
//!
//! [ADR-0004]: ../../docs/architecture/decisions/ADR-0004-never-transcode.md
//! [ADR-0012]: ../../docs/architecture/decisions/ADR-0012-native-client-rust-core.md
//! [ADR-0025]: ../../docs/architecture/decisions/ADR-0025-browser-matroska-playback.md

use crate::capability::{AudioCodec, VideoCodec};
use crate::error::ExtractorError;
use crate::ports::byte_source::{ByteSource, ForeignByteSource};
use std::sync::Arc;

pub use beam_demux::{EncodedSample, ExtractorTrack, SubtitleFormat, TrackKind};

/// What a track carries.
#[uniffi::remote(Enum)]
pub enum TrackKind {
    /// Video.
    Video,
    /// Audio.
    Audio,
    /// Subtitles, of any format.
    Subtitle,
    /// Anything else the container may carry.
    Other,
}

/// How a subtitle track is encoded.
///
/// Reported even for formats the platform cannot render, because under direct
/// play that is a permanent property of the file the viewer may need to act on
/// -- the same reasoning `capability::select` applies to undecodable video.
#[uniffi::remote(Enum)]
pub enum SubtitleFormat {
    /// SubRip, plain text.
    SubRip,
    /// Advanced SubStation Alpha, styled text.
    Ass,
    /// WebVTT, plain text.
    WebVtt,
    /// Blu-ray presentation graphics: bitmaps, not text.
    Pgs,
    /// DVD subtitles: bitmaps, not text.
    VobSub,
    /// Present, but in a format this extractor does not name.
    Unknown,
}

/// One track inside the container.
#[uniffi::remote(Record)]
pub struct ExtractorTrack {
    /// The container's own track number, and the identifier every other method
    /// here takes. Not an index: Matroska track numbers are one-based and need
    /// not be contiguous.
    pub number: u64,
    /// What the track carries.
    pub kind: TrackKind,
    /// The container's raw `CodecID`, kept verbatim for diagnostics.
    pub codec_id: String,
    /// The normalised video codec, for a video track.
    pub video_codec: Option<VideoCodec>,
    /// The normalised audio codec, for an audio track.
    pub audio_codec: Option<AudioCodec>,
    /// The subtitle format, for a subtitle track.
    pub subtitle_format: Option<SubtitleFormat>,
    /// `CodecPrivate` verbatim -- `avcC` for H.264, `hvcC` for HEVC, `av1C`
    /// for AV1, the magic cookie for AAC. The platform needs these bytes to
    /// build a format description, and this extractor deliberately does not
    /// interpret them: parsing them here would duplicate what CoreMedia
    /// already does, and get it wrong differently.
    pub codec_private: Vec<u8>,
    /// Coded width in pixels, for a video track.
    pub width: u32,
    /// Coded height in pixels, for a video track.
    pub height: u32,
    /// Sampling frequency in hertz, for an audio track.
    pub sample_rate: u32,
    /// Channel count, for an audio track.
    pub channels: u16,
    /// The track's language, as the container spells it.
    pub language: Option<String>,
    /// The track's human-readable name, where it has one.
    pub name: Option<String>,
    /// Whether the container marks this track as the default for its kind.
    pub is_default: bool,
    /// Whether the container marks this track as forced.
    pub is_forced: bool,
}

/// One encoded, undecoded sample.
#[uniffi::remote(Record)]
pub struct EncodedSample {
    /// The track this sample belongs to.
    pub track: u64,
    /// The encoded bytes, exactly as the container stored them.
    pub data: Vec<u8>,
    /// Presentation timestamp, in seconds from the start of the file.
    pub pts_seconds: f64,
    /// The sample's own duration, where the container states one. Absent for
    /// most video, present for subtitles.
    pub duration_seconds: Option<f64>,
    /// Whether a decoder can start here.
    pub is_keyframe: bool,
}

/// A Matroska or WebM file, read through a platform-supplied byte source.
///
/// Every method takes `&self` and locks internally, because UniFFI exposes an
/// object by shared reference. The lock is not contention-sensitive: one
/// playback session drives one extractor from one thread.
#[derive(Debug, uniffi::Object)]
pub struct MatroskaExtractor(Arc<beam_demux::MatroskaExtractor>);

#[uniffi::export]
impl MatroskaExtractor {
    /// Open `source` as a Matroska or WebM file.
    ///
    /// Reads only the header and track entries; no media bytes are fetched
    /// until [`MatroskaExtractor::next_sample`] is called.
    #[uniffi::constructor]
    pub fn open(source: Arc<dyn ByteSource>) -> Result<Arc<Self>, ExtractorError> {
        Ok(Arc::new(Self(beam_demux::MatroskaExtractor::open(
            Arc::new(ForeignByteSource(source)),
        )?)))
    }

    /// Every track the container declares, in the order it declares them.
    #[must_use]
    pub fn tracks(&self) -> Vec<ExtractorTrack> {
        self.0.tracks()
    }

    /// The file's duration in seconds, where the container states one.
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f64> {
        self.0.duration_seconds()
    }

    /// Restrict [`MatroskaExtractor::next_sample`] to these track numbers.
    ///
    /// An empty list selects nothing, which is a valid -- if useless -- state
    /// rather than a shorthand for "everything": a caller that computed an
    /// empty selection has a bug, and silently playing all tracks would hide
    /// it behind a wall of audio.
    pub fn select_tracks(&self, tracks: Vec<u64>) {
        self.0.select_tracks(tracks);
    }

    /// The next sample on a selected track, or `None` at end of file.
    pub fn next_sample(&self) -> Result<Option<EncodedSample>, ExtractorError> {
        self.0.next_sample()
    }

    /// Position the extractor at the last keyframe at or before `seconds`, and
    /// report where it actually landed.
    ///
    /// Seeking to the requested position directly would be wrong: Matroska
    /// positions to the first frame at or after a timestamp, and that frame is
    /// usually not a keyframe, so a decoder handed it would produce nothing
    /// until the next one arrived. Landing on the preceding keyframe lets the
    /// caller decode forward and discard, which is what every player does.
    ///
    /// The returned position is the caller's, not a suggestion: it is the
    /// timestamp of the first sample `next_sample` will now return, so the
    /// caller can decide how much to discard.
    pub fn seek(&self, seconds: f64) -> Result<f64, ExtractorError> {
        self.0.seek(seconds)
    }
}

/// The containers this extractor can open, lowercased.
///
/// Exported so the platform builds its `DeviceProfile` from what the client can
/// actually demux rather than from a list hand-copied into Swift. That copy is
/// exactly how a device ends up claiming to support a container the extractor
/// was never taught, and `capability::select` would then offer a source that
/// cannot play.
#[uniffi::export]
#[must_use]
pub fn probe_containers() -> Vec<String> {
    beam_demux::CONTAINERS.map(str::to_owned).to_vec()
}

/// Whether this extractor, rather than the platform's own player, should open
/// a source whose probed container is `container`.
///
/// `container` is what the server probed -- FFmpeg's comma-separated demuxer
/// list, `matroska,webm` for Matroska and WebM alike -- or a single name such
/// as a URL's extension. It is demuxed here when any of its names is one of
/// [`probe_containers`], with `matroska` counting as `mkv`: the same rule
/// [`crate::capability::DeviceProfile::supports_container`] applies, so a
/// source selection picks as playable is routed to the engine that can open
/// it. An unknown (empty) container is not claimed, because this extractor
/// refuses anything that is not Matroska while the platform's player sniffs
/// content.
#[uniffi::export]
#[must_use]
pub fn core_demuxes_container(container: &str) -> bool {
    crate::capability::container_lists_any(container, &probe_containers())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ByteSourceError;

    /// A file, as the platform hands one over.
    #[derive(Debug)]
    struct Fixture(&'static [u8]);

    impl ByteSource for Fixture {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, ByteSourceError> {
            let start = offset as usize;
            self.0
                .get(start..start + length as usize)
                .map(<[u8]>::to_vec)
                .ok_or(ByteSourceError::OutOfBounds {
                    offset,
                    length: u64::from(length),
                })
        }
    }

    /// The calls a platform makes, in the order it makes them: what comes back
    /// is what the demuxer read through the platform's own byte source.
    #[test]
    fn a_platform_reads_a_file_through_its_own_byte_source() {
        const H264_AAC: &[u8] = include_bytes!("../../fixtures/h264_aac.mkv");
        let extractor = MatroskaExtractor::open(Arc::new(Fixture(H264_AAC))).expect("opens");
        assert!(extractor.duration_seconds().is_some_and(|secs| secs > 0.5));
        let video = extractor
            .tracks()
            .into_iter()
            .find(|track| track.kind == TrackKind::Video)
            .expect("a video track");
        assert_eq!(video.video_codec, Some(VideoCodec::H264));

        extractor.select_tracks(vec![video.number]);
        let mut count = 0;
        while let Some(sample) = extractor.next_sample().expect("reads") {
            assert_eq!(sample.track, video.number);
            count += 1;
        }
        assert_eq!(count, 9);

        assert_eq!(extractor.seek(0.0).expect("seeks"), 0.0);
        let first = extractor.next_sample().expect("reads").expect("a sample");
        assert!(first.is_keyframe);
    }

    #[test]
    fn a_probed_demuxer_list_is_claimed_when_any_of_its_names_is_demuxed_here() {
        // The server serves FFmpeg's demuxer list, never a bare extension, so
        // a platform routing on the whole string would send every Matroska
        // file to a player that cannot open it.
        for (container, expected) in [
            ("matroska,webm", true),
            ("matroska", true),
            ("MKV", true),
            (".webm", true),
            (" mka ", true),
            ("mov,mp4,m4a,3gp,3g2,mj2", false),
            ("mp4", false),
            ("mpegts", false),
            // Unknown: the platform's player sniffs content, this extractor
            // refuses anything that is not Matroska.
            ("", false),
            (",", false),
        ] {
            assert_eq!(
                core_demuxes_container(container),
                expected,
                "core_demuxes_container({container:?})"
            );
        }
    }

    #[test]
    fn engine_routing_agrees_with_source_selection_over_what_this_extractor_demuxes() {
        // A source `select_source` picks as playable only because this
        // extractor demuxes it must be routed here, or it fails at start. Both
        // answers come from one rule; this pins that they still do.
        let profile = crate::capability::builders::DeviceProfileBuilder::new()
            .containers(
                &probe_containers()
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            )
            .build();
        for container in [
            "matroska,webm",
            "matroska",
            "mov,mp4,m4a,3gp,3g2,mj2",
            "MKV",
            ".mka",
            "avi",
        ] {
            assert_eq!(
                core_demuxes_container(container),
                profile.supports_container(container),
                "{container:?}"
            );
        }
    }
}
