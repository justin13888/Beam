//! Choosing a file to play, and explaining every file that was not chosen.
//!
//! Rejected sources are returned alongside the choice rather than filtered
//! away. A source picker that silently hides the 4K remux leaves the user
//! wondering where it went; one that greys it out with "no AV1 decoder on
//! this device" has told them something true and actionable -- and, given
//! Beam's answer to an unplayable file is "index a compatible version", it
//! tells the operator exactly what to do about it.

use super::extras::{
    Chapter, PlaybackMarker, Trickplay, chapters_from, markers_from, trickplay_from,
};
use super::link_speed::required_bps;
use super::reason::{RejectionCause, SelectionReason};
use super::start_tracks::{StartTracks, start_tracks};
use super::{AudioCodec, DeviceProfile, VideoCodec};
use crate::error::BeamError;
use crate::servers::ServerRecord;

/// The core's view of one playable file, normalised from the generated type.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MediaSourceView {
    /// Identifier used to stream or download this file.
    pub file_id: String,
    /// Size on disk.
    pub size_bytes: u64,
    /// Duration in seconds, where probing determined one.
    pub duration_secs: Option<f64>,
    /// Container format as probed (`mkv`, `mp4`, ...).
    pub container: Option<String>,
    /// MIME type as recorded by the indexer.
    pub mime_type: Option<String>,
    /// Video codec exactly as probing reported it.
    pub video_codec: Option<String>,
    /// Video width in pixels.
    pub width: Option<u32>,
    /// Video height in pixels.
    pub height: Option<u32>,
    /// Overall bit rate, where probing determined one.
    pub bit_rate: Option<u64>,
    /// HDR format (`HDR10`, `Dolby Vision`, ...) where the stream carries one.
    pub hdr_format: Option<String>,
    /// Every audio track in the file.
    pub audio_tracks: Vec<AudioTrackView>,
    /// Server-relative direct-play URL.
    pub stream_url: String,
    /// Server-relative download URL.
    pub download_url: String,
    /// The files this source plays, in order (issue #233): one for a whole
    /// file, each part of a multi-part movie otherwise.
    ///
    /// A player queues one item per part, and reports progress against the
    /// part that is playing, at the position within that part. Empty only for
    /// a view built without the server's list, which a player treats as the
    /// single part `file_id` names.
    #[uniffi(default)]
    pub parts: Vec<SourcePartView>,
    /// The disc structure this source was copied from whole (issue #234), when
    /// it is a DVD or Blu-ray folder rip's main title.
    #[uniffi(default)]
    pub disc_structure: Option<DiscStructure>,
    /// The first part's subtitle tracks: the file's own, by stream index, then
    /// the subtitle files beside it (issue #189).
    #[uniffi(default)]
    pub subtitle_tracks: Vec<SubtitleTrackView>,
    /// Which of `audio_tracks` (from 0) the server names as the one to start
    /// on for this viewer (issue #264): their first preferred audio language
    /// the source carries, else the file's default, else the first. Absent
    /// for a source with no audio track, and for a view built without the
    /// server's answer.
    #[uniffi(default)]
    pub default_audio_track_index: Option<u32>,
    /// Which of `subtitle_tracks` (from 0) the server names as the one to
    /// start on for this viewer, by their subtitle mode and languages beside
    /// the default audio track; absent to start without subtitles.
    #[uniffi(default)]
    pub default_subtitle_track_index: Option<u32>,
    /// The speed a link needs to play this without waiting, in bits per
    /// second ([`super::link_speed::required_bps`]). `None` where the server
    /// told neither its length nor its bit rate.
    #[uniffi(default)]
    pub required_bps: Option<u64>,
}

impl MediaSourceView {
    /// Whether `file_id` names this source: its first file, or any of its
    /// parts.
    ///
    /// Continue-watching names the part last played, which for a multi-part
    /// movie need not be the first, so a lookup by the first file alone would
    /// lose the viewer's place.
    #[must_use]
    pub fn contains_file(&self, file_id: &str) -> bool {
        self.file_id == file_id || self.parts.iter().any(|part| part.file_id == file_id)
    }

    /// Normalise a generated `MediaSource` into the core's own view, resolving
    /// its relative URLs against the server that served it.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::InvalidServerUrl`] when one of its URLs cannot be
    /// resolved against `record`'s origin.
    pub fn from_generated(
        source: crate::api::types::MediaSource,
        record: &ServerRecord,
    ) -> Result<Self, BeamError> {
        // The view describes one picture: the source's first video track, which
        // the server lists by stream index. The server lists sources primary
        // first, and this keeps that order.
        let video = source.video_tracks.into_iter().next();
        let parts = source
            .parts
            .into_iter()
            .map(|part| {
                Ok(SourcePartView {
                    file_id: part.file_id.to_string(),
                    part_number: part.part_number.into_option(),
                    size_bytes: part.size_bytes,
                    duration_secs: part.duration_secs.into_option(),
                    stream_url: record.absolute_url(&part.stream_url)?,
                    subtitle_tracks: subtitle_views(part.subtitle_tracks, record)?,
                    default_subtitle_track_index: part.default_subtitle_track_index.into_option(),
                    chapters: chapters_from(part.chapters.unwrap_or_default()),
                    markers: markers_from(part.markers.unwrap_or_default()),
                    trickplay: part
                        .trickplay
                        .into_option()
                        .map(|sheets| trickplay_from(sheets, record))
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>, BeamError>>()?;
        let duration_secs = source.duration_secs.into_option();
        let bit_rate = video.as_ref().and_then(|v| v.bit_rate.into_option());
        Ok(Self {
            file_id: source.file_id.to_string(),
            size_bytes: source.size_bytes,
            duration_secs,
            container: source.container_format.into_option(),
            mime_type: source.mime_type.into_option(),
            video_codec: video.as_ref().map(|v| v.codec.clone()),
            width: video.as_ref().map(|v| v.width),
            height: video.as_ref().map(|v| v.height),
            bit_rate,
            hdr_format: video.and_then(|v| v.hdr_format.into_option()),
            audio_tracks: source
                .audio_tracks
                .into_iter()
                .map(|track| AudioTrackView {
                    codec: track.codec,
                    language: track.language.into_option(),
                    channels: track.channels,
                    is_default: track.is_default,
                })
                .collect(),
            stream_url: record.absolute_url(&source.stream_url)?,
            download_url: record.absolute_url(&source.download_url)?,
            parts,
            disc_structure: source.disc_structure.into_option().and_then(|structure| {
                use crate::api::types::MediaSourceDiscStructure as Wire;
                match structure {
                    Wire::Dvd => Some(DiscStructure::Dvd),
                    Wire::BluRay => Some(DiscStructure::BluRay),
                    // A structure this build cannot name labels nothing. The
                    // file plays or does not by its codecs, as any other does.
                    Wire::Unknown(_) => None,
                }
            }),
            subtitle_tracks: subtitle_views(source.subtitle_tracks, record)?,
            default_audio_track_index: source.default_audio_track_index.into_option(),
            default_subtitle_track_index: source.default_subtitle_track_index.into_option(),
            required_bps: required_bps(source.size_bytes, duration_secs, bit_rate),
        })
    }
}

/// Normalise a file's subtitle tracks, resolving a sidecar's URLs against the
/// server that served them.
fn subtitle_views(
    tracks: Vec<crate::api::types::SubtitleTrack>,
    record: &ServerRecord,
) -> Result<Vec<SubtitleTrackView>, BeamError> {
    tracks
        .into_iter()
        .map(|track| {
            let crate::api::types::SubtitleTrack {
                origin,
                index,
                sidecar_id,
                codec,
                language,
                title,
                is_default,
                is_forced,
                is_hearing_impaired,
                is_text,
                url,
                webvtt_url,
            } = track;
            Ok(SubtitleTrackView {
                origin: match origin {
                    crate::api::types::SubtitleOrigin::Embedded => SubtitleOrigin::Embedded,
                    crate::api::types::SubtitleOrigin::Sidecar => SubtitleOrigin::Sidecar,
                    // An origin a newer server added is read from what the
                    // two differ in: only a stream of the file has an index
                    // in it. The track is never dropped, because the server's
                    // default names one by its place in this list, and a
                    // sidecar with no URL is one no player is handed.
                    crate::api::types::SubtitleOrigin::Unknown(_) if index.is_value() => {
                        SubtitleOrigin::Embedded
                    }
                    crate::api::types::SubtitleOrigin::Unknown(_) => SubtitleOrigin::Sidecar,
                },
                index: index.into_option(),
                sidecar_id: sidecar_id.into_option().map(|id| id.to_string()),
                codec,
                language: language.into_option(),
                title: title.into_option(),
                is_default,
                is_forced,
                is_hearing_impaired,
                is_text,
                url: url
                    .into_option()
                    .map(|path| record.absolute_url(&path))
                    .transpose()?,
                webvtt_url: webvtt_url
                    .into_option()
                    .map(|path| record.absolute_url(&path))
                    .transpose()?,
            })
        })
        .collect()
}

/// One file of a playback plan: what the platform player queues as one item.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaybackPart {
    /// The file, which its progress is reported against.
    pub file_id: String,
    /// Absolute URL to stream it from.
    pub url: String,
    /// Its duration, where probing determined one.
    pub duration_secs: Option<f64>,
    /// Its size on disk, by which bytes kept of it are told from those of a
    /// file that has since replaced it. Absent for a part planned without the
    /// server's source list.
    #[uniffi(default)]
    pub size_bytes: Option<u64>,
    /// The subtitle files beside it (issue #189), each with a URL to fetch it
    /// from. A file's own subtitle streams are not listed: the player's
    /// extractor finds those in the file.
    pub sidecar_subtitles: Vec<SubtitleTrackView>,
    /// The audio and subtitle track the server names for this viewer (issue
    /// #329). Absent for a part planned without the server's source list,
    /// where the player keeps its own choice.
    #[uniffi(default)]
    pub start_tracks: Option<StartTracks>,
    /// This file's chapters, in order.
    #[uniffi(default)]
    pub chapters: Vec<Chapter>,
    /// This file's spans worth skipping.
    #[uniffi(default)]
    pub markers: Vec<PlaybackMarker>,
    /// This file's scrub-preview sheets, where the server has made them.
    #[uniffi(default)]
    pub trickplay: Option<Trickplay>,
}

/// The parts to queue for `file_id`, and which of them to start in.
///
/// From the source that holds `file_id` as its first file or any part. Where
/// there is no such source -- the lookup failed, or the file is not among
/// them -- the plan is the one file alone, at `single_url`: exactly what
/// the player played before a source knew its parts, so nothing that played
/// then stops playing now.
#[must_use]
pub fn plan_parts(
    sources: &[MediaSourceView],
    file_id: &str,
    single_url: String,
) -> (Vec<PlaybackPart>, u32) {
    let sidecars = |tracks: &[SubtitleTrackView]| {
        tracks
            .iter()
            .filter(|track| track.origin == SubtitleOrigin::Sidecar && track.url.is_some())
            .cloned()
            .collect::<Vec<_>>()
    };
    let Some(source) = sources.iter().find(|source| source.contains_file(file_id)) else {
        return (
            vec![PlaybackPart {
                file_id: file_id.to_owned(),
                url: single_url,
                duration_secs: None,
                size_bytes: None,
                sidecar_subtitles: Vec::new(),
                start_tracks: None,
                chapters: Vec::new(),
                markers: Vec::new(),
                trickplay: None,
            }],
            0,
        );
    };
    if source.parts.is_empty() {
        return (
            vec![PlaybackPart {
                file_id: source.file_id.clone(),
                url: source.stream_url.clone(),
                duration_secs: source.duration_secs,
                size_bytes: Some(source.size_bytes),
                sidecar_subtitles: sidecars(&source.subtitle_tracks),
                start_tracks: Some(start_tracks(
                    source,
                    &source.subtitle_tracks,
                    source.default_subtitle_track_index,
                )),
                chapters: Vec::new(),
                markers: Vec::new(),
                trickplay: None,
            }],
            0,
        );
    }
    let parts: Vec<PlaybackPart> = source
        .parts
        .iter()
        .map(|part| PlaybackPart {
            file_id: part.file_id.clone(),
            url: part.stream_url.clone(),
            duration_secs: part.duration_secs,
            size_bytes: Some(part.size_bytes),
            sidecar_subtitles: sidecars(&part.subtitle_tracks),
            start_tracks: Some(start_tracks(
                source,
                &part.subtitle_tracks,
                part.default_subtitle_track_index,
            )),
            chapters: part.chapters.clone(),
            markers: part.markers.clone(),
            trickplay: part.trickplay.clone(),
        })
        .collect();
    let start = parts
        .iter()
        .position(|part| part.file_id == file_id)
        .and_then(|index| u32::try_from(index).ok())
        .unwrap_or(0);
    (parts, start)
}

/// One file of a source, played in the order the source lists it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SourcePartView {
    /// The file this part plays.
    pub file_id: String,
    /// The part the filename names (`CD2` is `2`), from 1; absent for a whole
    /// file.
    pub part_number: Option<u32>,
    /// This part's size on disk.
    pub size_bytes: u64,
    /// This part's duration, where probing determined one.
    pub duration_secs: Option<f64>,
    /// Absolute direct-play URL for this part.
    pub stream_url: String,
    /// This part's own subtitle tracks: a subtitle file beside a part times
    /// that part.
    pub subtitle_tracks: Vec<SubtitleTrackView>,
    /// Which of this part's `subtitle_tracks` (from 0) the server names as
    /// the one to start it on, chosen as the source's
    /// `default_subtitle_track_index` is; absent for none.
    #[uniffi(default)]
    pub default_subtitle_track_index: Option<u32>,
    /// This part's chapters, in order.
    #[uniffi(default)]
    pub chapters: Vec<Chapter>,
    /// This part's spans worth skipping.
    #[uniffi(default)]
    pub markers: Vec<PlaybackMarker>,
    /// This part's scrub-preview sheets, where the server has made them.
    #[uniffi(default)]
    pub trickplay: Option<Trickplay>,
}

/// The disc structure a source was copied from whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DiscStructure {
    /// A DVD's VOBs: MPEG program streams.
    Dvd,
    /// A Blu-ray's clips: BDAV MPEG transport streams (`.m2ts`).
    BluRay,
}

/// Where a subtitle track comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SubtitleOrigin {
    /// A stream inside the media file, which the player's extractor finds.
    Embedded,
    /// A subtitle file beside the media file, which the player fetches itself.
    Sidecar,
}

/// One subtitle track of a source file.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SubtitleTrackView {
    /// Embedded in the file, or a file beside it.
    pub origin: SubtitleOrigin,
    /// The stream's index in its file; present exactly for an embedded track.
    pub index: Option<u32>,
    /// The subtitle file's identifier; present exactly for a sidecar.
    pub sidecar_id: Option<String>,
    /// FFmpeg's codec name: `subrip`, `webvtt`, `ass`, `mov_text`, or an image
    /// format such as `hdmv_pgs_subtitle`.
    pub codec: String,
    /// The ISO 639-2/B language code (`eng`, `spa`).
    pub language: Option<String>,
    /// The track's own title (`Commentary`, `pt-BR`).
    pub title: Option<String>,
    /// Whether the file marks this track as the default.
    pub is_default: bool,
    /// Subtitles only for foreign-language dialogue.
    pub is_forced: bool,
    /// Subtitles for the deaf and hard of hearing (SDH).
    pub is_hearing_impaired: bool,
    /// Text a client can render itself, as opposed to an image format it
    /// must decode.
    pub is_text: bool,
    /// Absolute URL of the track as stored; present exactly for a sidecar.
    pub url: Option<String>,
    /// Absolute URL of the track as WebVTT, for a SubRip or WebVTT sidecar
    /// small enough to convert.
    pub webvtt_url: Option<String>,
}

/// One audio track within a source.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AudioTrackView {
    /// Codec exactly as probing reported it.
    pub codec: String,
    /// ISO 639 language code, where the file declared one.
    pub language: Option<String>,
    /// Channel count.
    pub channels: u16,
    /// Whether the file marks this track as default.
    pub is_default: bool,
}

/// Why a source cannot be played on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RejectionReason {
    /// The player cannot demux the container.
    ContainerUnsupported,
    /// No decoder for the video codec.
    VideoCodecUnsupported,
    /// No decoder for any of the audio tracks.
    AudioCodecUnsupported,
    /// A decoder exists but not at this resolution.
    ResolutionExceedsDecoder,
    /// A decoder exists but not at this bit rate.
    BitrateExceedsDecoder,
    /// The stream is HDR and nothing here can present it.
    HdrUnsupported,
    /// Playable, but excluded by the caller's quality policy.
    ExcludedByPolicy,
    /// The source carries no video stream.
    NoVideoStream,
    /// Only a software decoder matched, and software decoding is disabled.
    SoftwareDecodeDisabled,
    /// A Blu-ray folder rip, whose BDAV transport streams (`.m2ts`, a 4-byte
    /// timestamp before every packet) no native player here is confirmed to
    /// demux.
    DiscStructureUnsupported,
}

impl RejectionReason {
    /// The playback-telemetry reason a rejection is counted under, or `None`
    /// for one that is not a failure at all.
    ///
    /// The telemetry vocabulary is coarser on purpose: it answers "which part
    /// of the file could this device not play", and every decoder-capability
    /// limit -- size, bit rate, HDR, a software-only match, a missing video
    /// stream -- is the video stream not playing. A policy exclusion is the
    /// viewer's or the caller's choice, not the device failing, so counting it
    /// would make a quality preference look like an incompatibility.
    ///
    /// Exhaustive with no wildcard arm, so a new reason cannot be added
    /// without deciding where it is counted.
    #[must_use]
    pub const fn failure_reason(self) -> Option<crate::telemetry::FailureReason> {
        use crate::telemetry::FailureReason;
        match self {
            Self::ContainerUnsupported | Self::DiscStructureUnsupported => {
                Some(FailureReason::Container)
            }
            Self::VideoCodecUnsupported
            | Self::ResolutionExceedsDecoder
            | Self::BitrateExceedsDecoder
            | Self::HdrUnsupported
            | Self::SoftwareDecodeDisabled
            | Self::NoVideoStream => Some(FailureReason::VideoCodec),
            Self::AudioCodecUnsupported => Some(FailureReason::AudioCodec),
            Self::ExcludedByPolicy => None,
        }
    }
}

/// A source that was considered and set aside, with the reason.
///
/// Within this crate it is built only through [`Self::new`], so `reason` and
/// `detail` are always the ones `cause` implies. The fields stay public
/// because a `uniffi::Record` crosses the FFI as plain data: Kotlin and Swift
/// can construct one directly, and a test fixture may leave `detail` empty. A
/// localised screen phrases from `cause`; `detail` is the English fallback for
/// logs and for a screen with no localisation yet (the Apple picker), which
/// must tolerate it being empty.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RejectedSource {
    /// Which file.
    pub file_id: String,
    /// Why, as the coarse machine-readable reason telemetry counts.
    pub reason: RejectionReason,
    /// Why, with the parameters a sentence about it names. This is what a
    /// screen phrases from its own string resources.
    pub cause: RejectionCause,
    /// The cause in English, for an error's detail and for logs. Not UI
    /// copy: no locale can change it.
    pub detail: String,
}

impl RejectedSource {
    /// A rejection of `file_id` for `cause`.
    #[must_use]
    pub fn new(file_id: String, cause: RejectionCause) -> Self {
        Self {
            file_id,
            reason: cause.reason(),
            detail: cause.describe(),
            cause,
        }
    }
}

/// How well a playable source plays here. A source that cannot play at all
/// is a [`RejectionCause`] instead, from [`playability`].
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Playability {
    /// Every stream has a hardware decoder.
    Hardware,
    /// Playable, but at least one stream falls to a software decoder. Worth
    /// surfacing: a 4K HEVC stream in software will stutter on most phones.
    Software {
        /// Which stream is the problem, phrased for a person.
        detail: String,
    },
}

/// How to choose among the playable sources.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QualityPolicy {
    /// The highest-quality source this device can play (FR-704).
    Highest,
    /// The highest-quality source that does not exceed the display. On a
    /// 1080p phone this avoids spending 4K of bandwidth on pixels the panel
    /// cannot show, without ever picking something unplayable.
    MatchScreen,
    /// The smallest playable source, for a constrained connection.
    Smallest,
    /// A specific file, chosen by the user in the source picker.
    Specific {
        /// The file the user picked.
        file_id: String,
    },
}

/// The outcome of a successful selection.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SourceSelection {
    /// The chosen source.
    pub source: MediaSourceView,
    /// How well it will play.
    pub playability: Playability,
    /// Index into the chosen source's `audio_tracks`, where one was picked.
    pub audio_track_index: Option<u32>,
    /// Why this source won, for each client to phrase in its own words.
    pub reason: SelectionReason,
    /// Every source not chosen, each with its reason.
    pub rejected: Vec<RejectedSource>,
    /// The speed the choice was made for, in bits per second, where one was
    /// known. For the picker to show beside what each source needs.
    #[uniffi(default)]
    pub link_bps: Option<u64>,
}

/// Judge one source against a device, in isolation.
///
/// # Errors
///
/// Returns the [`RejectionCause`] when the source cannot be played here.
pub fn playability(
    source: &MediaSourceView,
    profile: &DeviceProfile,
) -> Result<Playability, RejectionCause> {
    // Before the container check, because it would pass: a Blu-ray's clips
    // probe as `mpegts`, which ExoPlayer lists, but they are BDAV streams --
    // 192-byte packets, a timestamp before each -- and ExoPlayer's TS
    // extractor reads 188-byte packets only. Until playback of one is
    // confirmed on a device, saying so beats a decoder error mid-start. A DVD
    // is left to the ordinary checks: its VOBs are plain MPEG program streams,
    // which a device either demuxes and decodes or does not.
    if source.disc_structure == Some(DiscStructure::BluRay) {
        return Err(RejectionCause::DiscStructureUnsupported);
    }

    let container = source.container.as_deref().unwrap_or_default();
    if !profile.supports_container(container) {
        return Err(RejectionCause::ContainerUnsupported {
            container: container.to_uppercase(),
        });
    }

    let Some(raw_codec) = source.video_codec.as_deref() else {
        return Err(RejectionCause::NoVideoStream);
    };

    let codec = VideoCodec::from_probe(raw_codec);
    let Some(decoder) = profile.video_decoder_for(codec) else {
        return Err(RejectionCause::VideoCodecUnsupported {
            codec: raw_codec.to_uppercase(),
        });
    };

    let (width, height) = (source.width.unwrap_or(0), source.height.unwrap_or(0));
    if !decoder.accepts_size(width, height) {
        return Err(RejectionCause::ResolutionExceedsDecoder {
            codec: raw_codec.to_uppercase(),
            width,
            height,
        });
    }

    if let Some(bit_rate) = source.bit_rate
        && !decoder.accepts_bitrate(bit_rate)
    {
        return Err(RejectionCause::BitrateExceedsDecoder {
            codec: raw_codec.to_uppercase(),
            megabits_per_second: bit_rate / 1_000_000,
        });
    }

    // HDR is only a hard failure when the decoder cannot handle the bit depth.
    // An HDR stream on an SDR panel tone-maps rather than failing, so it is
    // not grounds for rejection -- only for preferring an SDR alternative.
    if let Some(hdr) = source.hdr_format.as_deref() {
        let handled = if hdr.to_ascii_lowercase().contains("dolby") {
            decoder.supports_dolby_vision
        } else {
            decoder.supports_hdr10 || decoder.supports_10_bit
        };
        if !handled {
            return Err(RejectionCause::HdrUnsupported {
                hdr_format: hdr.to_owned(),
            });
        }
    }

    if !source.audio_tracks.is_empty() {
        let any_audio = source.audio_tracks.iter().any(|track| {
            profile
                .audio_decoder_for(AudioCodec::from_probe(&track.codec))
                .is_some()
        });
        if !any_audio {
            return Err(RejectionCause::AudioCodecUnsupported {
                codecs: source
                    .audio_tracks
                    .iter()
                    .map(|t| t.codec.to_uppercase())
                    .collect(),
            });
        }
    }

    if !decoder.is_hardware_accelerated {
        if !profile.allow_software_decode {
            return Err(RejectionCause::SoftwareDecodeDisabled {
                codec: raw_codec.to_uppercase(),
            });
        }
        return Ok(Playability::Software {
            detail: format!(
                "{} decodes in software here and may stutter",
                raw_codec.to_uppercase()
            ),
        });
    }

    Ok(Playability::Hardware)
}

/// Choose a source, or explain why none can be played.
///
/// On failure the caller receives every rejection, which is what lets the UI
/// say "your library has this title, but not in a form this device can play"
/// rather than an unqualified error.
///
/// `link_bps` is the speed of the link the source would be fetched over, where
/// it was measured. It narrows the ranked policies to the sources it can carry;
/// where it carries none of them, the one that asks the least of it wins, since
/// playing with waits beats not playing. A source whose needs are unknown is
/// taken to fit. It never narrows a [`QualityPolicy::Specific`] pick.
///
/// # Errors
///
/// Returns every [`RejectedSource`] when nothing satisfies the device and
/// policy, including when `sources` is empty.
pub fn select_source(
    sources: &[MediaSourceView],
    profile: &DeviceProfile,
    policy: &QualityPolicy,
    link_bps: Option<u64>,
) -> Result<SourceSelection, Vec<RejectedSource>> {
    let mut playable: Vec<(&MediaSourceView, Playability)> = Vec::new();
    let mut rejected: Vec<RejectedSource> = Vec::new();

    for source in sources {
        match playability(source, profile) {
            Ok(verdict) => playable.push((source, verdict)),
            Err(cause) => rejected.push(RejectedSource::new(source.file_id.clone(), cause)),
        }
    }

    // A specific pick is the user's decision in the source picker; honour it
    // whenever it is playable at all, without applying any ranking.
    if let QualityPolicy::Specific { file_id } = policy {
        return match playable.iter().find(|(s, _)| &s.file_id == file_id) {
            Some((source, verdict)) => Ok(finish(
                source,
                verdict.clone(),
                profile,
                SelectionReason::Chosen,
                rejected,
            )),
            None => {
                if !rejected.iter().any(|r| &r.file_id == file_id) {
                    rejected.push(RejectedSource::new(
                        file_id.clone(),
                        RejectionCause::NoLongerAvailable,
                    ));
                }
                Err(rejected)
            }
        };
    }

    if playable.is_empty() {
        return Err(rejected);
    }

    // Hardware before software, so a source that merely *can* play never
    // beats one that plays well.
    let (hardware, software): (Vec<_>, Vec<_>) = playable
        .iter()
        .cloned()
        .partition(|(_, verdict)| matches!(verdict, Playability::Hardware));
    let pool = if hardware.is_empty() {
        &software
    } else {
        &hardware
    };
    let unhurried = rank(pool, profile, policy);

    let (chosen, verdict, reason) = match link_bps {
        None => unhurried,
        Some(link_bps) => {
            // Among those the link carries, hardware still comes first; but a
            // file decoded in software beats one that keeps stopping.
            let carried = [&hardware, &software]
                .into_iter()
                .map(|pool| {
                    pool.iter()
                        .filter(|(source, _)| fits(source, link_bps))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .find(|pool| !pool.is_empty());
            match carried {
                Some(pool) => {
                    let ranked = rank(&pool, profile, policy);
                    if ranked.0.file_id == unhurried.0.file_id {
                        unhurried
                    } else {
                        (ranked.0, ranked.1, SelectionReason::FitsLink)
                    }
                }
                None => {
                    let (source, verdict) = pool
                        .iter()
                        .min_by_key(|(source, _)| source.required_bps)
                        .expect("pool is non-empty");
                    (*source, verdict.clone(), SelectionReason::NoneFitsLink)
                }
            }
        }
    };

    // Everything playable but not chosen is still reported, so the picker can
    // list it as an available alternative rather than dropping it.
    for (source, _) in &playable {
        if source.file_id != chosen.file_id {
            let cause = match (source.required_bps, link_bps) {
                (Some(required_bps), Some(link_bps)) if required_bps > link_bps => {
                    RejectionCause::ExceedsLink { required_bps }
                }
                _ => RejectionCause::NotBestMatch,
            };
            rejected.push(RejectedSource::new(source.file_id.clone(), cause));
        }
    }

    Ok(SourceSelection {
        link_bps,
        ..finish(chosen, verdict, profile, reason, rejected)
    })
}

/// Whether a link of `link_bps` carries `source`.
fn fits(source: &MediaSourceView, link_bps: u64) -> bool {
    source
        .required_bps
        .is_none_or(|required| required <= link_bps)
}

/// The source `policy` ranks first in `pool`, which is not empty, and why.
fn rank<'a>(
    pool: &[(&'a MediaSourceView, Playability)],
    profile: &DeviceProfile,
    policy: &QualityPolicy,
) -> (&'a MediaSourceView, Playability, SelectionReason) {
    let best_of = |pool: &[(&'a MediaSourceView, Playability)]| {
        pool.iter()
            .max_by_key(|(source, _)| quality_key(source))
            .expect("pool is non-empty")
            .clone()
    };
    let ((source, verdict), reason) = match policy {
        QualityPolicy::Specific { .. } => unreachable!("handled by the caller"),
        QualityPolicy::Highest => (best_of(pool), SelectionReason::Highest),
        QualityPolicy::Smallest => {
            let smallest = pool
                .iter()
                .min_by_key(|(source, _)| source.size_bytes)
                .expect("pool is non-empty");
            (smallest.clone(), SelectionReason::Smallest)
        }
        QualityPolicy::MatchScreen => {
            // Prefer the largest source that fits the panel; if every source
            // is bigger than the panel, take the smallest of them rather than
            // failing -- the alternative is refusing to play a title the
            // device can decode perfectly well.
            let within: Vec<_> = pool
                .iter()
                .filter(|(source, _)| source.height.unwrap_or(0) <= profile.display_height)
                .cloned()
                .collect();
            if within.is_empty() {
                let least = pool
                    .iter()
                    .min_by_key(|(source, _)| quality_key(source))
                    .expect("pool is non-empty");
                (least.clone(), SelectionReason::LowestAboveScreen)
            } else {
                (best_of(&within), SelectionReason::BestForScreen)
            }
        }
    };
    (source, verdict, reason)
}

/// Choose a smaller file to fall back to after sustained rebuffering.
///
/// The candidates are every source that demands less of the connection than
/// the one playing: by bit rate where both sides declare one, and by size
/// otherwise. They are then ranked by [`select_source`] with
/// [`QualityPolicy::MatchScreen`], so the result runs through
/// [`playability`] like any other choice -- a smaller file this device cannot
/// decode is never a fallback -- and is the *best* of the smaller files that
/// fits the screen rather than the smallest outright. A step down costs the
/// viewer as little picture as it can; if the connection still cannot keep
/// up, the next sustained rebuffer steps down again.
///
/// The selection's `rejected` list covers only the smaller candidates, and its
/// `reason` is [`SelectionReason::Downgraded`], naming the new file's height
/// where it is known.
///
/// Returns `None` when `current_file_id` is not among `sources`, or when no
/// smaller source plays here: the honest outcome then is to keep stalling on
/// the file that does play, not to switch to one that does not.
#[must_use]
pub fn select_downgrade(
    sources: &[MediaSourceView],
    current_file_id: &str,
    profile: &DeviceProfile,
) -> Option<SourceSelection> {
    // Any part: a multi-part movie that stalls in its second part is playing
    // the second part's file, not the one the source is named by.
    let current = sources
        .iter()
        .find(|source| source.contains_file(current_file_id))?;
    let cheaper: Vec<MediaSourceView> = sources
        .iter()
        .filter(|candidate| demands_less_than(candidate, current))
        .cloned()
        .collect();

    let mut selection = select_source(&cheaper, profile, &QualityPolicy::MatchScreen, None).ok()?;
    selection.reason = SelectionReason::Downgraded {
        height: selection.source.height.filter(|height| *height > 0),
    };
    Some(selection)
}

/// Whether `candidate` needs less bandwidth than `current`.
///
/// Bit rate is the measure that matters, and it is compared only when both
/// files declare one; a file missing it is judged by size instead, which is
/// the same measure for two versions of one title of about the same length.
fn demands_less_than(candidate: &MediaSourceView, current: &MediaSourceView) -> bool {
    match (candidate.bit_rate, current.bit_rate) {
        (Some(candidate_rate), Some(current_rate)) => candidate_rate < current_rate,
        _ => candidate.size_bytes < current.size_bytes,
    }
}

/// Ordering key for "quality": pixels, then bit rate, then size.
///
fn quality_key(source: &MediaSourceView) -> (u64, u64, u64) {
    let pixels = u64::from(source.width.unwrap_or(0)) * u64::from(source.height.unwrap_or(0));
    (pixels, source.bit_rate.unwrap_or(0), source.size_bytes)
}

fn finish(
    source: &MediaSourceView,
    playability: Playability,
    profile: &DeviceProfile,
    reason: SelectionReason,
    rejected: Vec<RejectedSource>,
) -> SourceSelection {
    SourceSelection {
        source: source.clone(),
        playability,
        audio_track_index: choose_audio_track(source, profile),
        reason,
        rejected,
        link_bps: None,
    }
}

/// Pick an audio track: preferred language first, then the file's default,
/// then the most channels, and only ever one the device can decode.
fn choose_audio_track(source: &MediaSourceView, profile: &DeviceProfile) -> Option<u32> {
    let decodable: Vec<(usize, &AudioTrackView)> = source
        .audio_tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| {
            profile
                .audio_decoder_for(AudioCodec::from_probe(&track.codec))
                .is_some()
        })
        .collect();

    let best = decodable.iter().max_by_key(|(index, track)| {
        let language_rank = track
            .language
            .as_deref()
            .and_then(|language| {
                profile
                    .preferred_audio_languages
                    .iter()
                    .position(|preferred| preferred.eq_ignore_ascii_case(language))
            })
            // Unlisted languages rank below every listed one; negating the
            // position makes "earlier in the list" larger.
            .map_or(0_i64, |position| {
                i64::try_from(profile.preferred_audio_languages.len() - position).unwrap_or(0)
            });
        // `index` is negated so an earlier track wins a tie, matching the
        // order the file itself declares.
        (
            language_rank,
            track.is_default,
            track.channels,
            -i64::try_from(*index).unwrap_or(0),
        )
    })?;

    u32::try_from(best.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::builders::{DeviceProfileBuilder, MediaSourceBuilder};

    fn uhd_hevc() -> MediaSourceView {
        MediaSourceBuilder::new("uhd")
            .video("hevc", 3840, 2160)
            .bitrate(60_000_000)
            .size(40_000_000_000)
            .container("mkv")
            .build()
    }

    fn hd_h264() -> MediaSourceView {
        MediaSourceBuilder::new("hd")
            .video("h264", 1920, 1080)
            .bitrate(8_000_000)
            .size(4_000_000_000)
            .build()
    }

    fn sd_h264() -> MediaSourceView {
        MediaSourceBuilder::new("sd")
            .video("h264", 854, 480)
            .bitrate(1_500_000)
            .size(700_000_000)
            .build()
    }

    #[test]
    fn highest_picks_the_best_source_the_device_can_actually_decode() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.source.file_id, "uhd");
        assert_eq!(chosen.playability, Playability::Hardware);
    }

    #[test]
    fn a_device_without_the_codec_falls_to_the_next_best_source() {
        // This is the case that justifies the whole module: the 4K remux is
        // present and the user can see it, but this device has no HEVC
        // decoder, so playback silently uses the H.264 rip instead of failing.
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.source.file_id, "hd");

        let uhd = chosen
            .rejected
            .iter()
            .find(|r| r.file_id == "uhd")
            .expect("the 4K source is reported, not hidden");
        assert_eq!(uhd.reason, RejectionReason::VideoCodecUnsupported);
        assert_eq!(
            uhd.cause,
            RejectionCause::VideoCodecUnsupported {
                codec: "HEVC".to_owned()
            },
            "the cause names the codec, so a client can phrase it"
        );
        assert!(
            uhd.detail.contains("HEVC"),
            "detail names the codec: {}",
            uhd.detail
        );
    }

    /// Each cause carries what its sentence names, taken from the source and
    /// not from the decoder: the client phrases the file's own figures.
    #[test]
    fn a_rejection_carries_the_figures_its_sentence_names() {
        let reject = |source: MediaSourceView, profile: &DeviceProfile| {
            select_source(&[source], profile, &QualityPolicy::Highest, None)
                .expect_err("the only source cannot play")
                .remove(0)
        };
        let fhd_hevc = DeviceProfileBuilder::new()
            .hardware_video("video/hevc", 1920, 1080)
            .hardware_audio("audio/mp4a-latm")
            .build();

        let too_large = reject(uhd_hevc(), &fhd_hevc);
        assert_eq!(
            too_large.cause,
            RejectionCause::ResolutionExceedsDecoder {
                codec: "HEVC".to_owned(),
                width: 3840,
                height: 2160,
            }
        );

        let mut capped = DeviceProfileBuilder::budget_h264_only().build();
        for decoder in &mut capped.video_decoders {
            decoder.max_bitrate_bps = Some(5_000_000);
        }
        // 8.9 Mbps against a 5 Mbps decoder: rounded down, not up.
        let mut heavy = hd_h264();
        heavy.bit_rate = Some(8_900_000);
        let heavy = reject(heavy, &capped);
        assert_eq!(
            heavy.cause,
            RejectionCause::BitrateExceedsDecoder {
                codec: "H264".to_owned(),
                megabits_per_second: 8,
            }
        );

        let avi = reject(
            MediaSourceBuilder::new("avi").container("avi").build(),
            &DeviceProfileBuilder::phone_h264_hevc()
                .containers(&["mkv"])
                .build(),
        );
        assert_eq!(
            avi.cause,
            RejectionCause::ContainerUnsupported {
                container: "AVI".to_owned()
            }
        );

        let silent = reject(
            MediaSourceBuilder::new("dts")
                .audio(&[("dts", Some("eng"), 6, true), ("truehd", None, 8, false)])
                .build(),
            &DeviceProfileBuilder::budget_h264_only().build(),
        );
        assert_eq!(
            silent.cause,
            RejectionCause::AudioCodecUnsupported {
                codecs: vec!["DTS".to_owned(), "TRUEHD".to_owned()]
            }
        );

        let hdr = reject(
            MediaSourceBuilder::new("hdr")
                .video("hevc", 3840, 2160)
                .hdr("HDR10")
                .build(),
            &DeviceProfileBuilder::phone_h264_hevc().build(),
        );
        assert_eq!(
            hdr.cause,
            RejectionCause::HdrUnsupported {
                hdr_format: "HDR10".to_owned()
            }
        );

        let software_off = reject(
            uhd_hevc(),
            &DeviceProfileBuilder::new()
                .software_video("video/hevc", 3840, 2160)
                .hardware_audio("audio/mp4a-latm")
                .build(),
        );
        assert_eq!(
            software_off.cause,
            RejectionCause::SoftwareDecodeDisabled {
                codec: "HEVC".to_owned()
            }
        );

        // Each rejection's reason and English are the ones its cause implies.
        for rejection in [too_large, heavy, avi, silent, hdr, software_off] {
            assert_eq!(rejection.reason, rejection.cause.reason());
            assert_eq!(rejection.detail, rejection.cause.describe());
        }
    }

    /// Each policy says which rule chose the source, so the picker can say
    /// why in the viewer's language.
    #[test]
    fn a_selection_names_the_rule_that_chose_it() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .display(1920, 1080)
            .build();
        let reason = |sources: &[MediaSourceView], profile: &DeviceProfile, policy| {
            select_source(sources, profile, &policy, None)
                .expect("a source")
                .reason
        };

        assert_eq!(
            reason(&sources, &profile, QualityPolicy::Highest),
            SelectionReason::Highest
        );
        assert_eq!(
            reason(&sources, &profile, QualityPolicy::Smallest),
            SelectionReason::Smallest
        );
        assert_eq!(
            reason(&sources, &profile, QualityPolicy::MatchScreen),
            SelectionReason::BestForScreen
        );
        assert_eq!(
            reason(
                &sources,
                &profile,
                QualityPolicy::Specific {
                    file_id: "sd".to_owned()
                }
            ),
            SelectionReason::Chosen
        );
        let small_screen = DeviceProfileBuilder::phone_h264_hevc()
            .display(640, 360)
            .build();
        assert_eq!(
            reason(&sources, &small_screen, QualityPolicy::MatchScreen),
            SelectionReason::LowestAboveScreen
        );
    }

    #[test]
    fn every_playable_source_is_still_reported_so_the_picker_can_list_it() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Highest, None).expect("a source");
        let reported: Vec<_> = chosen
            .rejected
            .iter()
            .map(|r| (r.file_id.as_str(), &r.cause))
            .collect();
        assert!(reported.contains(&("hd", &RejectionCause::NotBestMatch)));
        assert!(reported.contains(&("sd", &RejectionCause::NotBestMatch)));
    }

    #[test]
    fn match_screen_does_not_spend_4k_of_bandwidth_on_a_1080p_panel() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .display(1920, 1080)
            .build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::MatchScreen, None).expect("a source");
        assert_eq!(chosen.source.file_id, "hd");
    }

    #[test]
    fn match_screen_still_plays_when_every_source_exceeds_the_panel() {
        // Refusing to play a title the device decodes perfectly well, purely
        // because the panel is small, would be a worse outcome than scaling.
        let sources = [uhd_hevc()];
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .display(1280, 720)
            .build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::MatchScreen, None).expect("a source");
        assert_eq!(chosen.source.file_id, "uhd");
    }

    #[test]
    fn smallest_picks_the_least_data() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Smallest, None).expect("a source");
        assert_eq!(chosen.source.file_id, "sd");
    }

    #[test]
    fn a_specific_pick_overrides_ranking_entirely() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_source(
            &sources,
            &profile,
            &QualityPolicy::Specific {
                file_id: "sd".to_owned(),
            },
            None,
        )
        .expect("a source");
        assert_eq!(chosen.source.file_id, "sd");
    }

    #[test]
    fn a_specific_pick_that_cannot_play_is_an_error_not_a_substitution() {
        // Silently substituting would make the source picker lie about what
        // is playing.
        let sources = [uhd_hevc(), hd_h264()];
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let rejections = select_source(
            &sources,
            &profile,
            &QualityPolicy::Specific {
                file_id: "uhd".to_owned(),
            },
            None,
        )
        .expect_err("must not fall back");
        let picked: Vec<_> = rejections.iter().filter(|r| r.file_id == "uhd").collect();
        assert_eq!(
            picked.len(),
            1,
            "the pick is rejected once, for its own reason"
        );
        assert_ne!(picked[0].reason, RejectionReason::ExcludedByPolicy);
    }

    /// A pick that names no source the server listed -- it was removed since
    /// the picker was drawn -- is refused as no longer available.
    #[test]
    fn a_specific_pick_of_a_vanished_source_is_no_longer_available() {
        // One listed source this device cannot play, so the pick is told
        // apart from a rejection that is already there.
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let rejections = select_source(
            &[uhd_hevc(), hd_h264()],
            &profile,
            &QualityPolicy::Specific {
                file_id: "gone".to_owned(),
            },
            None,
        )
        .expect_err("nothing to play");

        let gone = rejections
            .iter()
            .find(|r| r.file_id == "gone")
            .expect("the pick is named");
        assert_eq!(gone.reason, RejectionReason::ExcludedByPolicy);
        assert_eq!(gone.cause, RejectionCause::NoLongerAvailable);
    }

    #[test]
    fn hardware_beats_software_even_at_lower_quality() {
        let sources = [uhd_hevc(), hd_h264()];
        let profile = DeviceProfileBuilder::new()
            .software_video("video/hevc", 3840, 2160)
            .hardware_video("video/avc", 1920, 1080)
            .hardware_audio("audio/mp4a-latm")
            .allow_software()
            .build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(
            chosen.source.file_id, "hd",
            "a stuttering 4K software decode is not a better default than smooth 1080p"
        );
    }

    #[test]
    fn software_only_playback_is_flagged_rather_than_hidden() {
        let sources = [uhd_hevc()];
        let profile = DeviceProfileBuilder::new()
            .software_video("video/hevc", 3840, 2160)
            .hardware_audio("audio/mp4a-latm")
            .allow_software()
            .build();

        let chosen =
            select_source(&sources, &profile, &QualityPolicy::Highest, None).expect("a source");
        assert!(matches!(chosen.playability, Playability::Software { .. }));
    }

    #[test]
    fn software_decode_is_refused_when_the_user_turned_it_off() {
        let sources = [uhd_hevc()];
        let profile = DeviceProfileBuilder::new()
            .software_video("video/hevc", 3840, 2160)
            .hardware_audio("audio/mp4a-latm")
            .build();

        let rejections = select_source(&sources, &profile, &QualityPolicy::Highest, None)
            .expect_err("software decode is disabled");
        assert_eq!(
            rejections[0].reason,
            RejectionReason::SoftwareDecodeDisabled
        );
    }

    #[test]
    fn an_undemuxable_container_is_rejected_before_any_codec_is_considered() {
        let source = MediaSourceBuilder::new("avi").container("avi").build();
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .containers(&["mp4", "mkv"])
            .build();

        let rejections = select_source(&[source], &profile, &QualityPolicy::Highest, None)
            .expect_err("cannot demux avi");
        assert_eq!(rejections[0].reason, RejectionReason::ContainerUnsupported);
    }

    #[test]
    fn a_probed_mp4_or_matroska_file_is_playable_on_a_profile_naming_its_extension() {
        // The container the server serves is FFmpeg's demuxer list. Matched
        // against single names whole, every MP4 and Matroska file in a library
        // read as undemuxable and its title as unavailable (#554).
        for (probed, listed) in [("mov,mp4,m4a,3gp,3g2,mj2", "mp4"), ("matroska,webm", "mkv")] {
            let source = MediaSourceBuilder::new("f").container(probed).build();
            let profile = DeviceProfileBuilder::budget_h264_only()
                .containers(&[listed])
                .build();

            let selection = select_source(&[source], &profile, &QualityPolicy::Highest, None)
                .unwrap_or_else(|rejections| {
                    panic!("{probed} on a profile listing {listed}: {rejections:?}")
                });
            assert_eq!(selection.source.file_id, "f");
        }
    }

    #[test]
    fn a_blu_ray_folder_is_rejected_even_where_its_container_would_pass() {
        // The clips probe as `mpegts`, which the profile lists, and as H.264,
        // which it decodes: every ordinary check passes, and ExoPlayer would
        // still fail on the 192-byte BDAV packets. The alternative edition
        // plays instead.
        let blu_ray = MediaSourceBuilder::new("bd")
            .container("mpegts")
            .video("h264", 1920, 1080)
            .disc(DiscStructure::BluRay)
            .build();
        let remux = MediaSourceBuilder::new("mkv").container("mkv").build();
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .containers(&["mkv", "mpegts"])
            .build();

        let chosen = select_source(&[blu_ray, remux], &profile, &QualityPolicy::Highest, None)
            .expect("the remux plays");
        assert_eq!(chosen.source.file_id, "mkv");
        let rejected = chosen
            .rejected
            .iter()
            .find(|r| r.file_id == "bd")
            .expect("the Blu-ray is listed, not hidden");
        assert_eq!(rejected.reason, RejectionReason::DiscStructureUnsupported);
    }

    #[test]
    fn a_dvd_folder_is_judged_by_the_ordinary_checks() {
        // A DVD's VOBs are plain MPEG program streams: a device that demuxes
        // and decodes them plays them, so the disc structure alone is no
        // reason to refuse one.
        let dvd = MediaSourceBuilder::new("dvd")
            .container("mpeg")
            .video("h264", 720, 480)
            .disc(DiscStructure::Dvd)
            .build();
        let can_demux = DeviceProfileBuilder::phone_h264_hevc()
            .containers(&["mpeg"])
            .build();
        let cannot_demux = DeviceProfileBuilder::phone_h264_hevc()
            .containers(&["mkv"])
            .build();

        let chosen = select_source(
            std::slice::from_ref(&dvd),
            &can_demux,
            &QualityPolicy::Highest,
            None,
        )
        .expect("a demuxable DVD plays");
        assert_eq!(chosen.source.file_id, "dvd");
        let rejections = select_source(&[dvd], &cannot_demux, &QualityPolicy::Highest, None)
            .expect_err("an undemuxable DVD does not");
        assert_eq!(rejections[0].reason, RejectionReason::ContainerUnsupported);
    }

    #[test]
    fn a_source_contains_every_one_of_its_parts_and_nothing_else() {
        let multi_part = MediaSourceBuilder::new("cd1")
            .parts(&[("cd1", 3000.0), ("cd2", 2800.0)])
            .build();
        assert!(multi_part.contains_file("cd1"));
        assert!(multi_part.contains_file("cd2"));
        assert!(!multi_part.contains_file("cd3"));

        // A view built without the server's parts still names its own file.
        let whole = MediaSourceBuilder::new("whole").build();
        assert!(whole.contains_file("whole"));
        assert!(!whole.contains_file("cd1"));
    }

    #[test]
    fn a_resolution_above_the_decoder_ceiling_is_rejected() {
        let sources = [uhd_hevc()];
        let profile = DeviceProfileBuilder::new()
            .hardware_video("video/hevc", 1920, 1080)
            .hardware_audio("audio/mp4a-latm")
            .build();

        let rejections = select_source(&sources, &profile, &QualityPolicy::Highest, None)
            .expect_err("too large");
        assert_eq!(
            rejections[0].reason,
            RejectionReason::ResolutionExceedsDecoder
        );
    }

    #[test]
    fn a_file_whose_only_audio_is_undecodable_is_rejected() {
        // A DTS-HD track on a device with only AAC: the video would play in
        // silence, which is not "playable".
        let source = MediaSourceBuilder::new("dts")
            .audio(&[("dts", Some("eng"), 6, true)])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let rejections = select_source(&[source], &profile, &QualityPolicy::Highest, None)
            .expect_err("no decodable audio");
        assert_eq!(rejections[0].reason, RejectionReason::AudioCodecUnsupported);
    }

    #[test]
    fn a_file_with_one_decodable_track_among_several_still_plays() {
        let source = MediaSourceBuilder::new("mixed")
            .audio(&[
                ("truehd", Some("eng"), 8, true),
                ("aac", Some("eng"), 2, false),
            ])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let chosen = select_source(&[source], &profile, &QualityPolicy::Highest, None)
            .expect("aac is decodable");
        assert_eq!(
            chosen.audio_track_index,
            Some(1),
            "the undecodable TrueHD track must not be selected"
        );
    }

    #[test]
    fn the_preferred_language_wins_over_the_files_default_track() {
        let source = MediaSourceBuilder::new("dual")
            .audio(&[
                ("aac", Some("jpn"), 2, true),
                ("aac", Some("eng"), 2, false),
            ])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only()
            .preferred_languages(&["eng"])
            .build();

        let chosen =
            select_source(&[source], &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.audio_track_index, Some(1));
    }

    #[test]
    fn an_earlier_preferred_language_wins_over_a_later_one() {
        let source = MediaSourceBuilder::new("dual")
            .audio(&[
                ("aac", Some("eng"), 2, false),
                ("aac", Some("jpn"), 2, false),
            ])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only()
            .preferred_languages(&["eng", "jpn"])
            .build();

        let chosen =
            select_source(&[source], &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.audio_track_index, Some(0));
    }

    /// Tracks nothing tells apart are taken in the order the file declares
    /// them.
    #[test]
    fn indistinguishable_tracks_resolve_to_the_first() {
        let source = MediaSourceBuilder::new("triple")
            .audio(&[
                ("aac", Some("eng"), 2, false),
                ("aac", Some("eng"), 2, false),
                ("aac", Some("eng"), 2, false),
            ])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let chosen =
            select_source(&[source], &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.audio_track_index, Some(0));
    }

    /// Quality ranks by the picture's pixel count, so a scope-width frame
    /// with fewer pixels does not outrank a taller one.
    #[test]
    fn the_highest_quality_is_the_most_pixels() {
        let scope = MediaSourceBuilder::new("scope")
            .video("h264", 3840, 800)
            .bitrate(8_000_000)
            .size(1_000_000_000)
            .build();
        let qhd = MediaSourceBuilder::new("qhd")
            .video("h264", 2560, 1440)
            .bitrate(8_000_000)
            .size(1_000_000_000)
            .build();
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_source(&[scope, qhd], &profile, &QualityPolicy::Highest, None)
            .expect("a source");
        assert_eq!(chosen.source.file_id, "qhd");
    }

    #[test]
    fn the_files_default_track_wins_when_no_language_is_preferred() {
        let source = MediaSourceBuilder::new("dual")
            .audio(&[
                ("aac", Some("jpn"), 2, false),
                ("aac", Some("eng"), 2, true),
            ])
            .build();
        let profile = DeviceProfileBuilder::budget_h264_only().build();

        let chosen =
            select_source(&[source], &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(chosen.audio_track_index, Some(1));
    }

    #[test]
    fn hdr_is_rejected_only_when_the_decoder_cannot_carry_the_bit_depth() {
        let hdr = MediaSourceBuilder::new("hdr")
            .video("hevc", 3840, 2160)
            .hdr("HDR10")
            .build();

        // 8-bit-only HEVC decoder: genuinely cannot decode the stream.
        let sdr_only = DeviceProfileBuilder::phone_h264_hevc().build();
        let rejections = select_source(
            std::slice::from_ref(&hdr),
            &sdr_only,
            &QualityPolicy::Highest,
            None,
        )
        .expect_err("8-bit decoder cannot carry HDR10");
        assert_eq!(rejections[0].reason, RejectionReason::HdrUnsupported);

        // 10-bit decoder on an SDR panel: decodes and tone-maps, so it plays.
        let tone_mapping = DeviceProfileBuilder::flagship_av1_hdr()
            .display(1920, 1080)
            .build();
        assert!(
            select_source(
                std::slice::from_ref(&hdr),
                &tone_mapping,
                &QualityPolicy::Highest,
                None
            )
            .is_ok()
        );

        // Either capability alone carries HDR10: a Main10 decoder that does not
        // advertise the HDR10 profile, and one that advertises it alone.
        for (hdr10, ten_bit) in [(false, true), (true, false)] {
            let mut profile = DeviceProfileBuilder::phone_h264_hevc().build();
            for decoder in &mut profile.video_decoders {
                decoder.supports_hdr10 = hdr10;
                decoder.supports_10_bit = ten_bit;
            }
            assert!(
                select_source(
                    std::slice::from_ref(&hdr),
                    &profile,
                    &QualityPolicy::Highest,
                    None
                )
                .is_ok(),
                "hdr10 {hdr10}, 10-bit {ten_bit}"
            );
        }
    }

    #[test]
    fn a_source_with_no_video_stream_is_rejected() {
        let source = MediaSourceBuilder::new("audio-only")
            .without_video()
            .build();
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let rejections = select_source(&[source], &profile, &QualityPolicy::Highest, None)
            .expect_err("no video stream");
        assert_eq!(rejections[0].reason, RejectionReason::NoVideoStream);
    }

    #[test]
    fn no_sources_at_all_is_an_empty_rejection_list_not_a_panic() {
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();
        let rejections = select_source(&[], &profile, &QualityPolicy::Highest, None)
            .expect_err("nothing to play");
        assert!(rejections.is_empty());
    }

    fn hd_h264_small() -> MediaSourceView {
        MediaSourceBuilder::new("hd-small")
            .video("h264", 1920, 1080)
            .bitrate(4_000_000)
            .size(2_000_000_000)
            .build()
    }

    fn hd_av1() -> MediaSourceView {
        MediaSourceBuilder::new("hd-av1")
            .video("av1", 1920, 1080)
            .bitrate(3_000_000)
            .size(1_500_000_000)
            .build()
    }

    #[test]
    fn a_downgrade_steps_to_the_best_smaller_source_not_the_smallest() {
        // From 4K, the 1080p file is the step that costs the least picture;
        // jumping straight to 480p would punish a connection that only
        // narrowly failed to carry the remux.
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "uhd", &profile).expect("a smaller source");
        assert_eq!(chosen.source.file_id, "hd");
        assert_eq!(
            chosen.reason,
            SelectionReason::Downgraded { height: Some(1080) }
        );
    }

    #[test]
    fn a_downgrade_from_a_later_part_finds_the_source_it_belongs_to() {
        let multi_part_uhd = MediaSourceBuilder::new("uhd-cd1")
            .video("hevc", 3840, 2160)
            .bitrate(60_000_000)
            .size(40_000_000_000)
            .parts(&[("uhd-cd1", 3600.0), ("uhd-cd2", 3600.0)])
            .build();
        let sources = [multi_part_uhd, hd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "uhd-cd2", &profile).expect("a smaller source");
        assert_eq!(chosen.source.file_id, "hd");
    }

    #[test]
    fn a_second_downgrade_steps_down_again() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "hd", &profile).expect("a smaller source");
        assert_eq!(chosen.source.file_id, "sd");
    }

    #[test]
    fn the_smallest_source_has_nowhere_to_go() {
        let sources = [uhd_hevc(), hd_h264(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        assert_eq!(select_downgrade(&sources, "sd", &profile), None);
    }

    #[test]
    fn a_smaller_source_this_device_cannot_decode_is_never_a_fallback() {
        // The AV1 file is the smaller one, but this phone has no AV1 decoder:
        // switching to it would turn a stall into a failure.
        let sources = [hd_h264(), hd_av1()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        assert_eq!(select_downgrade(&sources, "hd", &profile), None);
    }

    #[test]
    fn a_downgrade_skips_an_undecodable_rung_for_a_decodable_one() {
        let sources = [hd_h264(), hd_av1(), sd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "hd", &profile).expect("the SD file plays");
        assert_eq!(chosen.source.file_id, "sd");
        assert!(
            chosen.rejected.iter().any(
                |r| r.file_id == "hd-av1" && r.reason == RejectionReason::VideoCodecUnsupported
            ),
            "the skipped file is reported with its reason: {:?}",
            chosen.rejected
        );
    }

    #[test]
    fn bit_rate_decides_which_is_smaller_when_both_declare_one() {
        // The extended cut is the bigger file but the lighter stream; size
        // alone would call it "larger" and miss the fallback.
        let long_but_light = MediaSourceBuilder::new("extended")
            .video("h264", 1280, 720)
            .bitrate(2_000_000)
            .size(9_000_000_000)
            .build();
        let sources = [hd_h264(), long_but_light];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "hd", &profile).expect("a lighter stream");
        assert_eq!(chosen.source.file_id, "extended");
    }

    #[test]
    fn size_decides_when_a_bit_rate_is_missing() {
        let mut unprobed = MediaSourceBuilder::new("unprobed")
            .video("h264", 1280, 720)
            .size(1_000_000_000)
            .build();
        unprobed.bit_rate = None;
        let sources = [hd_h264(), unprobed];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "hd", &profile).expect("a smaller file");
        assert_eq!(chosen.source.file_id, "unprobed");
    }

    #[test]
    fn an_equally_heavy_source_is_not_a_downgrade() {
        let twin = MediaSourceBuilder::new("twin")
            .video("h264", 1280, 720)
            .bitrate(8_000_000)
            .size(1_000_000_000)
            .build();
        let sources = [hd_h264(), twin];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        assert_eq!(select_downgrade(&sources, "hd", &profile), None);

        // Nor when the twin is unprobed, so its size is what is compared.
        let mut unprobed_twin = hd_h264();
        unprobed_twin.file_id = "unprobed-twin".to_owned();
        unprobed_twin.bit_rate = None;
        let sources = [hd_h264(), unprobed_twin];
        assert_eq!(select_downgrade(&sources, "hd", &profile), None);
    }

    #[test]
    fn a_file_that_is_not_among_the_sources_has_no_downgrade() {
        // A later part of a multi-part movie, say, which is not itself a
        // source: nothing here says what it is smaller than.
        let sources = [uhd_hevc(), hd_h264()];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        assert_eq!(select_downgrade(&sources, "elsewhere", &profile), None);
    }

    #[test]
    fn a_downgrade_without_a_known_height_still_says_why() {
        let unknown = MediaSourceBuilder::new("unknown")
            .video("h264", 0, 0)
            .bitrate(1_000_000)
            .size(500_000_000)
            .build();
        let sources = [hd_h264(), unknown];
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();

        let chosen = select_downgrade(&sources, "hd", &profile).expect("a smaller file");
        assert_eq!(
            chosen.reason,
            SelectionReason::Downgraded { height: None },
            "an unknown height is no height, not 0p"
        );
    }

    #[test]
    fn a_downgrade_prefers_a_hardware_decode_among_the_smaller_files() {
        let sources = [uhd_hevc(), hd_h264_small(), hd_av1()];
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .software_video("video/av01", 1920, 1080)
            .allow_software()
            .build();

        let chosen = select_downgrade(&sources, "uhd", &profile).expect("a smaller file");
        assert_eq!(chosen.source.file_id, "hd-small");
        assert_eq!(chosen.playability, Playability::Hardware);
    }

    #[test]
    fn ranking_does_not_depend_on_the_order_sources_arrive_in() {
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();
        let forward = [uhd_hevc(), hd_h264(), sd_h264()];
        let reversed = [sd_h264(), hd_h264(), uhd_hevc()];

        let a = select_source(&forward, &profile, &QualityPolicy::Highest, None).expect("a source");
        let b =
            select_source(&reversed, &profile, &QualityPolicy::Highest, None).expect("a source");
        assert_eq!(a.source.file_id, b.source.file_id);
    }

    /// A plan never lists a file's own streams as files to fetch: only a
    /// sidecar with a URL is something the player loads beside the media.
    #[test]
    fn only_fetchable_sidecars_reach_the_plan() {
        let track = |origin, url: Option<&str>| SubtitleTrackView {
            origin,
            index: None,
            sidecar_id: None,
            codec: "subrip".to_owned(),
            language: None,
            title: None,
            is_default: false,
            is_forced: false,
            is_hearing_impaired: false,
            is_text: true,
            url: url.map(str::to_owned),
            webvtt_url: None,
        };
        let mut source = MediaSourceBuilder::new("whole").build();
        source.size_bytes = 123;
        source.subtitle_tracks = vec![
            track(SubtitleOrigin::Embedded, None),
            track(SubtitleOrigin::Sidecar, Some("https://beam.test/s.srt")),
            track(SubtitleOrigin::Sidecar, None),
        ];

        let (parts, start) = plan_parts(&[source], "whole", "unused".to_owned());

        assert_eq!(start, 0);
        assert_eq!(parts.len(), 1, "a whole file is a plan of one part");
        assert_eq!(parts[0].url, "/v1/files/whole/stream");
        assert_eq!(parts[0].size_bytes, Some(123));
        let urls: Vec<Option<&str>> = parts[0]
            .sidecar_subtitles
            .iter()
            .map(|t| t.url.as_deref())
            .collect();
        assert_eq!(urls, vec![Some("https://beam.test/s.srt")]);
    }

    /// Three versions, whose needs are 62.5, 10 and 1.875 Mbit/s by the bit
    /// rate alone: with no length to go by, that is the measure.
    fn by_need() -> [MediaSourceView; 3] {
        [uhd_hevc(), hd_h264(), sd_h264()].map(|mut source| {
            source.required_bps = source.bit_rate.map(|bps| bps * 5 / 4);
            source
        })
    }

    #[test]
    fn a_measured_link_narrows_the_choice_to_what_it_carries() {
        use SelectionReason::{BestForScreen, FitsLink, Highest, NoneFitsLink, Smallest};
        let profile = DeviceProfileBuilder::phone_h264_hevc()
            .display(1920, 1080)
            .build();
        for (policy, link_bps, expected, reason) in [
            (QualityPolicy::Highest, None, "uhd", Highest),
            (QualityPolicy::Highest, Some(75_000_000), "uhd", Highest),
            (QualityPolicy::Highest, Some(74_999_999), "hd", FitsLink),
            (QualityPolicy::Highest, Some(10_000_000), "hd", FitsLink),
            (QualityPolicy::Highest, Some(9_999_999), "sd", FitsLink),
            (QualityPolicy::Highest, Some(1_000_000), "sd", NoneFitsLink),
            // The link changed nothing, so it is not the reason.
            (
                QualityPolicy::MatchScreen,
                Some(20_000_000),
                "hd",
                BestForScreen,
            ),
            (QualityPolicy::MatchScreen, Some(2_000_000), "sd", FitsLink),
            (QualityPolicy::Smallest, Some(20_000_000), "sd", Smallest),
        ] {
            let chosen = select_source(&by_need(), &profile, &policy, link_bps).expect("a source");
            assert_eq!(
                (
                    chosen.source.file_id.as_str(),
                    chosen.reason,
                    chosen.link_bps
                ),
                (expected, reason, link_bps),
                "{policy:?} at {link_bps:?}"
            );
        }
    }

    #[test]
    fn a_version_the_viewer_picked_is_played_whatever_the_link() {
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();
        let picked = QualityPolicy::Specific {
            file_id: "uhd".to_owned(),
        };
        let chosen =
            select_source(&by_need(), &profile, &picked, Some(1_000_000)).expect("a source");
        assert_eq!(chosen.source.file_id, "uhd");
        assert_eq!(chosen.reason, SelectionReason::Chosen);
    }

    #[test]
    fn a_version_too_big_for_the_link_says_what_it_needs() {
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();
        let chosen = select_source(
            &by_need(),
            &profile,
            &QualityPolicy::Highest,
            Some(10_000_000),
        )
        .expect("a source");
        let cause = |id: &str| {
            let of = |r: &&RejectedSource| r.file_id == id;
            chosen.rejected.iter().find(of).map(|r| r.cause.clone())
        };
        assert_eq!(
            cause("uhd"),
            Some(RejectionCause::ExceedsLink {
                required_bps: 75_000_000
            })
        );
        assert_eq!(cause("sd"), Some(RejectionCause::NotBestMatch));
    }

    /// A stutter now and then beats a stop every few seconds.
    #[test]
    fn a_software_decode_that_fits_beats_a_hardware_one_that_does_not() {
        let mut heavy = hd_h264();
        heavy.required_bps = Some(10_000_000);
        let mut light = MediaSourceBuilder::new("light")
            .video("hevc", 1280, 720)
            .build();
        light.required_bps = Some(2_000_000);
        let profile = DeviceProfileBuilder::budget_h264_only()
            .software_video("video/hevc", 3840, 2160)
            .allow_software()
            .build();
        let choose = |link_bps| {
            let sources = [heavy.clone(), light.clone()];
            select_source(&sources, &profile, &QualityPolicy::Highest, Some(link_bps))
                .expect("a source")
                .source
                .file_id
        };
        assert_eq!(choose(10_000_000), "hd");
        assert_eq!(choose(5_000_000), "light");
        assert_eq!(choose(1_000_000), "hd", "with neither, hardware again");
    }

    /// Not knowing what a version needs is no reason to hide it.
    #[test]
    fn a_version_whose_needs_are_unknown_is_taken_to_fit() {
        let mut unknown = uhd_hevc();
        unknown.required_bps = None;
        let profile = DeviceProfileBuilder::phone_h264_hevc().build();
        let sources = [unknown, sd_h264()];
        let chosen = select_source(&sources, &profile, &QualityPolicy::Highest, Some(1_000))
            .expect("a source");
        assert_eq!(chosen.source.file_id, "uhd");
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use crate::capability::builders::{DeviceProfileBuilder, MediaSourceBuilder};
    use proptest::prelude::*;

    /// A file as a library might hold it: a codec the phone may or may not
    /// decode, at some size, resolution and bit rate.
    fn source() -> impl Strategy<Value = (&'static str, u64, u32, u64)> {
        (
            prop_oneof![Just("h264"), Just("hevc"), Just("av1"), Just("vp6")],
            1_u64..50_000_000_000,
            prop_oneof![Just(480_u32), Just(720), Just(1080), Just(2160)],
            1_000_000_u64..80_000_000,
        )
    }

    fn policy() -> impl Strategy<Value = QualityPolicy> {
        prop_oneof![
            Just(QualityPolicy::Highest),
            Just(QualityPolicy::Smallest),
            Just(QualityPolicy::MatchScreen),
        ]
    }

    /// The part of a source a policy ranks on: two sources equal here are a
    /// tie the policy has no reason to break either way.
    fn rank(source: &MediaSourceView, policy: &QualityPolicy) -> (u64, u64, u64) {
        match policy {
            QualityPolicy::Smallest => (source.size_bytes, 0, 0),
            _ => quality_key(source),
        }
    }

    proptest! {
        /// The selection is one of the sources offered, every other source is
        /// accounted for as rejected, and the order the server listed them in
        /// changes what is chosen only between sources the policy ranks equal.
        #[test]
        fn a_selection_is_one_of_its_inputs_whatever_their_order(
            files in proptest::collection::vec(source(), 0..8),
            policy in policy(),
        ) {
            let sources: Vec<MediaSourceView> = files
                .iter()
                .enumerate()
                .map(|(index, (codec, size, height, bit_rate))| {
                    MediaSourceBuilder::new(&format!("s{index}"))
                        .video(codec, height * 16 / 9, *height)
                        .size(*size)
                        .bitrate(*bit_rate)
                        .build()
                })
                .collect();
            let mut reversed = sources.clone();
            reversed.reverse();
            let profile = DeviceProfileBuilder::phone_h264_hevc().build();

            let forward = select_source(&sources, &profile, &policy, None);
            let backward = select_source(&reversed, &profile, &policy, None);

            match (forward, backward) {
                (Ok(a), Ok(b)) => {
                    prop_assert!(sources.contains(&a.source));
                    prop_assert!(sources.contains(&b.source));
                    prop_assert_eq!(rank(&a.source, &policy), rank(&b.source, &policy));

                    let mut accounted: Vec<&str> =
                        a.rejected.iter().map(|r| r.file_id.as_str()).collect();
                    accounted.push(a.source.file_id.as_str());
                    accounted.sort_unstable();
                    let mut offered: Vec<&str> =
                        sources.iter().map(|s| s.file_id.as_str()).collect();
                    offered.sort_unstable();
                    prop_assert_eq!(accounted, offered);
                }
                (Err(a), Err(b)) => {
                    prop_assert_eq!(a.len(), sources.len(), "every source has a reason");
                    prop_assert_eq!(b.len(), sources.len());
                }
                (a, b) => prop_assert!(false, "order changed the verdict: {:?} / {:?}", a, b),
            }
        }
    }
}
