use kynos::Schema;
use serde::Serialize;
use uuid::Uuid;

use crate::models::search::PageInfo;

/// One playable/downloadable version of a media item. Beam models multiple
/// deliverable qualities/editions as distinct source files rather than
/// transcoding on demand (see ADR-0004: never live-transcode); this is how a
/// client picks among them for constrained-bandwidth playback.
///
/// The one track model Beam has (issue #189): every video, audio and
/// subtitle track here is tied to this file, addressed by its stream index,
/// and names its codec as FFmpeg does (`h264`, `eac3`, `subrip`).
///
/// A movie split across files (`Movie (2019) - CD1.avi`, `- CD2.avi`) is one
/// source whose `parts` play in sequence (issue #233): a client is expected
/// to play each part's `stream_url` in turn -- a concatenated playlist -- and
/// Beam never joins them (ADR-0004). A whole file is a source of one part. The fields
/// that name one file -- `file_id`, the tracks, the chapters, markers and
/// trickplay, `stream_url`, `download_url`, `mime_type` and
/// `container_format` -- are the first part's; `size_bytes` and
/// `duration_secs` are the whole source's.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct MediaSource {
    /// The file this source starts with: its only file, or its first part.
    pub file_id: Uuid,
    /// Whether this is the source a client plays when the viewer has not
    /// chosen. Exactly one source of a title is primary, and it is listed
    /// first: the default edition, then the tallest picture, the highest
    /// video bit rate and the largest file.
    pub is_primary: bool,
    /// The edition the filename names (`Director's Cut`); absent for the
    /// default edition, and always for an episode.
    pub edition: Option<String>,
    /// Present when this file holds a run of episodes (`S01E01-E03`): its
    /// duration is then the whole run's, not one episode's.
    pub episode_span: Option<EpisodeSpan>,
    /// Present when this source is a DVD or Blu-ray folder rip's main title
    /// (issue #234): its parts are the disc's own stream files, served as
    /// they are (ADR-0004). Absent for a set of discs that mixes DVD and
    /// Blu-ray, since no one kind describes it.
    pub disc_structure: Option<DiscStructure>,
    /// The files this source plays, in order: one for a whole file, each
    /// part of a multi-part movie otherwise. Never empty.
    pub parts: Vec<SourcePart>,
    /// Every part's size, together.
    pub size_bytes: u64,
    pub mime_type: Option<String>,
    pub container_format: Option<String>,
    /// Every part's duration, together; absent while any part's is unknown.
    pub duration_secs: Option<f64>,
    /// Video tracks, by stream index.
    pub video_tracks: Vec<VideoTrack>,
    /// Audio tracks, by stream index.
    pub audio_tracks: Vec<AudioTrack>,
    /// Subtitle tracks: the file's own, by stream index, then the subtitle
    /// files beside it.
    pub subtitle_tracks: Vec<SubtitleTrack>,
    /// Which of `audio_tracks` (from 0) to start on for the caller: the
    /// first of their preferred audio languages this source carries, else
    /// the track the file marks default, else the first (issue #264).
    /// Absent only for a source with no audio track.
    pub default_audio_track_index: Option<u32>,
    /// Which of `subtitle_tracks` (from 0) to start on for the caller, by
    /// their subtitle mode and languages (`GET /v1/me/language-preferences`)
    /// beside the default audio track; absent to start without subtitles.
    pub default_subtitle_track_index: Option<u32>,
    /// The file's chapters, in order, as its container lists them (issue
    /// #265); empty for a file with none.
    //
    // `default`, so the field is optional on the wire: a client generated
    // from this document still reads a server from before it.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// The spans of the file a client offers to skip -- its intro, its
    /// credits, a recap, a preview -- in the order they start: for each
    /// kind, the one an administrator set or Beam detected in the audio a
    /// season's episodes share (issue #332), else the one a chapter titled
    /// for it names; empty when there is none.
    #[serde(default)]
    pub markers: Vec<PlaybackMarker>,
    /// The file's scrub-preview sheets; absent until Beam has made them for
    /// the file as it is now, and for a file that gives none.
    pub trickplay: Option<Trickplay>,
    /// Direct-play stream URL for this file (Range-request capable, inline).
    pub stream_url: String,
    /// Download URL for this file (Range-request capable, `Content-Disposition: attachment`).
    pub download_url: String,
}

/// Every source of a movie or an episode, primary first: what
/// `GET /v1/media/{id}/sources` returns.
///
/// A connection, as `GET /v1/media` answers, though a title's sources
/// are few enough that it is never paged: `items` is the whole list, both of
/// `page_info`'s `has_*_page` flags are `false`, and it carries no cursors.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct MediaSourceConnection {
    /// The title's sources, primary first. Empty for an episode with no
    /// file yet.
    pub items: Vec<MediaSource>,
    /// Always a single, complete page.
    pub page_info: PageInfo,
}

impl MediaSourceConnection {
    /// All of `sources`, as the one page they fill.
    pub fn complete(sources: Vec<MediaSource>) -> Self {
        Self {
            items: sources,
            page_info: PageInfo::complete(),
        }
    }
}

/// One file of a source, played in the order the source's `parts` lists it.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct SourcePart {
    pub file_id: Uuid,
    /// The part the filename names (`CD2` is `2`), from 1; absent for a
    /// whole file.
    #[schema(minimum = 1)]
    pub part_number: Option<u32>,
    pub size_bytes: u64,
    pub duration_secs: Option<f64>,
    /// This file's subtitle tracks, as the source's `subtitle_tracks` lists
    /// the first part's: a subtitle file beside a part times that part.
    pub subtitle_tracks: Vec<SubtitleTrack>,
    /// Which of this part's `subtitle_tracks` (from 0) to start it on for
    /// the caller, chosen as the source's `default_subtitle_track_index` is,
    /// beside the source's default audio track; absent for none.
    pub default_subtitle_track_index: Option<u32>,
    /// This file's chapters, in order (issue #265).
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// This file's skippable spans, on its own timeline.
    #[serde(default)]
    pub markers: Vec<PlaybackMarker>,
    /// This file's scrub-preview sheets, when Beam has made them.
    pub trickplay: Option<Trickplay>,
    /// Direct-play stream URL for this file.
    pub stream_url: String,
    /// Download URL for this file.
    pub download_url: String,
}

/// The disc structure a source was copied from whole (issue #234).
///
/// Its parts are the disc's stream files: a DVD's VOBs are MPEG program
/// streams (`mpeg`), usually MPEG-2 video with AC-3 or MPEG audio; a
/// Blu-ray's clips are BDAV MPEG transport streams (`mpegts` with a 4-byte
/// timestamp before each packet). Beam serves them as they are and never
/// remuxes them (ADR-0004), so a client that cannot demux or decode them
/// lists the source as not directly playable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum DiscStructure {
    /// A `VIDEO_TS/` folder: its main title set's VOBs.
    Dvd,
    /// A `BDMV/` folder: the clips its main playlist plays.
    BluRay,
}

/// The episodes one file holds, first and last inclusive.
#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize, Schema)]
pub struct EpisodeSpan {
    pub first_episode_number: u32,
    pub last_episode_number: u32,
}

/// A video stream of a source file.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct VideoTrack {
    /// The stream's index in its file.
    pub index: u32,
    /// FFmpeg's codec name: `h264`, `hevc`, `av1`, `vp9`, `mpeg2video`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Frames per second; absent when the file does not say.
    pub frame_rate: Option<f64>,
    /// Average bit rate in bits per second; absent when the file does not
    /// say.
    pub bit_rate: Option<u64>,
    /// `HDR10` or `HLG`; absent for standard dynamic range.
    pub hdr_format: Option<String>,
}

/// An audio stream of a source file.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct AudioTrack {
    /// The stream's index in its file.
    pub index: u32,
    /// FFmpeg's codec name: `aac`, `ac3`, `eac3`, `truehd`, `dts`, `flac`,
    /// `opus`.
    pub codec: String,
    /// The ISO 639-2/B code the file tags the track with (`eng`, `jpn`).
    pub language: Option<String>,
    /// The track's own title (`Commentary`).
    pub title: Option<String>,
    pub channels: u16,
    /// A description of the channel layout (`5.1(side)`).
    pub channel_layout: Option<String>,
    /// Samples per second; absent when the file does not say.
    pub sample_rate: Option<u32>,
    /// Average bit rate in bits per second; absent when the file does not
    /// say.
    pub bit_rate: Option<u64>,
    /// The file marks this track as the one to play by default.
    pub is_default: bool,
    pub is_forced: bool,
}

/// Where a subtitle track lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleOrigin {
    /// A stream inside the video file. Beam never extracts one (ADR-0004):
    /// a client reads it from the stream itself.
    Embedded,
    /// A subtitle file beside the video, served on its own.
    Sidecar,
}

/// A subtitle track of a source file.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct SubtitleTrack {
    pub origin: SubtitleOrigin,
    /// The stream's index in its file; present exactly for an embedded
    /// track.
    pub index: Option<u32>,
    /// The subtitle file's identifier; present exactly for a sidecar.
    pub sidecar_id: Option<Uuid>,
    /// FFmpeg's codec name: `subrip`, `webvtt`, `ass`, `ssa`, `mov_text`, or
    /// an image format such as `hdmv_pgs_subtitle`.
    pub codec: String,
    /// The ISO 639-2/B language code (`eng`, `spa`).
    pub language: Option<String>,
    /// The track's own title (`Commentary`, `pt-BR`).
    pub title: Option<String>,
    pub is_default: bool,
    /// Subtitles only for foreign-language dialogue.
    pub is_forced: bool,
    /// Subtitles for the deaf and hard of hearing (SDH).
    pub is_hearing_impaired: bool,
    /// Text a client can render itself, as opposed to an image format it
    /// must decode.
    pub is_text: bool,
    /// Where to fetch the track as stored; present exactly for a sidecar.
    pub url: Option<String>,
    /// Where to fetch the track as WebVTT, which a browser's `<track>`
    /// element reads; present for a SubRip or WebVTT sidecar small enough to
    /// convert.
    pub webvtt_url: Option<String>,
}

/// One chapter of a file, on that file's timeline (issue #265).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
pub struct Chapter {
    /// Where the chapter starts, in milliseconds from the file's start.
    pub start_ms: u64,
    /// Where it ends, in milliseconds from the file's start; never before
    /// `start_ms`.
    pub end_ms: u64,
    /// The chapter's own title; absent when the file names none.
    pub title: Option<String>,
}

/// What a [`PlaybackMarker`] marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMarkerKind {
    /// A recap of earlier episodes (`Previously on...`).
    Recap,
    /// The opening titles or theme: skipping it lands at `end_ms`.
    Intro,
    /// The closing credits: where a client offers the next episode.
    Credits,
    /// A preview of the next episode, after the credits.
    Preview,
}

/// A span of a file a client offers to skip (issue #265): the one an
/// administrator set, or Beam detected (issue #332), else the one read from
/// the file's chapter titled for it (`Previously On`, `Opening`, `Intro`,
/// `Ending`, `End Credits`, `Next Episode`). At most one of each kind per
/// file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
pub struct PlaybackMarker {
    pub kind: PlaybackMarkerKind,
    /// Where the span starts, in milliseconds from the file's start.
    pub start_ms: u64,
    /// Where it ends; always after `start_ms`.
    pub end_ms: u64,
}

impl PlaybackMarkerKind {
    /// Every kind, in the order a file usually plays them.
    pub const ALL: [Self; 4] = [Self::Recap, Self::Intro, Self::Credits, Self::Preview];

    /// The kind's one spelling, on the wire and in a path.
    fn as_str(self) -> &'static str {
        match self {
            Self::Recap => "recap",
            Self::Intro => "intro",
            Self::Credits => "credits",
            Self::Preview => "preview",
        }
    }
}

/// A path segment that names no marker kind.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("unrecognised marker kind")]
pub struct UnknownMarkerKind;

// `Display` and `FromStr` because Kynos parses and renders a path parameter
// through those (`/v1/admin/files/{file_id}/markers/{kind}`, issue #332),
// both read from the one spelling `as_str` gives.
impl std::fmt::Display for PlaybackMarkerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PlaybackMarkerKind {
    type Err = UnknownMarkerKind;

    fn from_str(segment: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == segment)
            .ok_or(UnknownMarkerKind)
    }
}

impl kynos::schema::ParamValue for PlaybackMarkerKind {}

/// Where one of a file's markers comes from (issue #332).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMarkerOrigin {
    /// A chapter of the file titled for it.
    Chapter,
    /// Beam found it in the audio the file shares with other episodes of
    /// its season.
    Detected,
    /// An administrator set it.
    Admin,
}

/// One of a file's markers, as an administrator manages it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
pub struct FileMarker {
    pub kind: PlaybackMarkerKind,
    /// Where the span starts, in milliseconds from the file's start.
    pub start_ms: u64,
    /// Where it ends; always after `start_ms`.
    pub end_ms: u64,
    /// Where it comes from: a set or detected marker overrides the
    /// chapter-named one of its kind.
    pub origin: PlaybackMarkerOrigin,
}

/// A file's markers, as every `/v1/admin/files/{file_id}/markers` operation
/// answers: at most one of each kind, in the order they start -- the
/// `markers` its sources carry, with where each comes from.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct FileMarkerList {
    pub file_id: Uuid,
    pub items: Vec<FileMarker>,
}

/// The span to mark, in milliseconds from the file's start.
#[derive(Clone, Debug, Serialize, serde::Deserialize, Schema)]
pub struct SetFileMarkerRequest {
    pub start_ms: u64,
    /// After `start_ms`, and no later than the file's end.
    pub end_ms: u64,
}

/// A file's scrub-preview thumbnails (issue #265): JPEG sheets of tiles, tile
/// `n` the frame at `n * interval_ms` (the keyframe at or before it), laid
/// left to right and then top to bottom, `columns` by `rows` to a sheet.
/// Tile `n` is on sheet `n / (columns * rows)`, at column
/// `n % (columns * rows) % columns` and row `n % (columns * rows) / columns`;
/// the last sheet is part-filled when `tile_count` is not a multiple of a
/// sheet's tiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Schema)]
pub struct Trickplay {
    /// The time between two tiles, in milliseconds.
    #[schema(minimum = 1)]
    pub interval_ms: u32,
    /// One tile's width in pixels.
    #[schema(minimum = 1)]
    pub tile_width: u32,
    /// One tile's height in pixels.
    #[schema(minimum = 1)]
    pub tile_height: u32,
    /// Tiles across one sheet.
    #[schema(minimum = 1)]
    pub columns: u32,
    /// Tiles down one sheet.
    #[schema(minimum = 1)]
    pub rows: u32,
    /// Tiles in every sheet together.
    #[schema(minimum = 1)]
    pub tile_count: u32,
    /// Where to fetch each sheet, in order (`image/jpeg`).
    pub sheet_urls: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::PlaybackMarkerKind;
    use crate::models::param_value_contract::{assert_param_value_round_trips, schema_values};

    #[test]
    fn every_marker_kind_the_schema_lists_round_trips_as_a_path_segment() {
        assert_param_value_round_trips::<PlaybackMarkerKind>();
    }

    /// `ALL` is every kind the schema lists, so a kind added to the type is
    /// one the marker code iterates over too.
    #[test]
    fn all_holds_every_described_kind() {
        let all: Vec<String> = PlaybackMarkerKind::ALL
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(all, schema_values::<PlaybackMarkerKind>());
    }
}
