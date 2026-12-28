//! A Matroska/WebM extractor over a [`ByteSource`].

use crate::byte_source::ByteSource;
use crate::codec::{AudioCodec, VideoCodec};
use crate::error::{ByteSourceError, ExtractorError};
use crate::layout::{Font, Layout};
use crate::progress::{GuardedReader, ProgressGuard, REVISIT_READ_LIMIT};
use crate::reader::{ByteSourceReader, FaultLog};
use matroska_demuxer::{
    Colour, ContentCompAlgo, ContentEncodingValue, Frame, MatroskaFile, Primaries, Range,
    TrackEntry, TrackType, TransferCharacteristics,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Nanoseconds in a second, as the Matroska timestamp scale expresses it.
const NANOS_PER_SECOND: f64 = 1_000_000_000.0;

/// How far back a seek will search for a keyframe before giving up, in
/// seconds. Beyond this a file is either keyframe-starved or not really
/// seekable, and scanning further costs more than starting late does.
const SEEK_BACKOFF_SECONDS: [f64; 7] = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

/// How many frames a single keyframe search will examine, so a pathological
/// file cannot turn a seek into an unbounded scan.
const SEEK_SCAN_FRAME_LIMIT: usize = 4096;

/// What a track carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
/// -- the same reasoning source selection applies to undecodable video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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
/// Every method takes `&self` and locks internally, because `beam-client-core`
/// hands it to UniFFI, which exposes an object by shared reference. The lock is
/// not contention-sensitive: one playback session drives one extractor from one
/// thread.
#[derive(Debug)]
pub struct MatroskaExtractor {
    inner: Mutex<Inner>,
    tracks: Vec<ExtractorTrack>,
    /// What was done to each track's frames before they were stored, for the
    /// tracks something was done to.
    encodings: HashMap<u64, FrameEncoding>,
    shapes: HashMap<u64, VideoShape>,
    layout: Layout,
    /// A reader at the start of the file, holding what opening it fetched.
    start: ByteSourceReader,
    /// Nanoseconds per timestamp tick.
    timestamp_scale: u64,
    duration_seconds: Option<f64>,
    fault: FaultLog,
}

/// What a container did to a track's frames before storing them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FrameEncoding {
    /// The bytes every frame opens with were left out, to be put back.
    HeaderStripped(Vec<u8>),
    /// Each is a zlib stream. Handed over as one.
    Deflated,
    /// Something this extractor does not undo, by name.
    Unsupported(&'static str),
}

/// How a video track's picture is meant to be shown, beyond its size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VideoShape {
    /// The width and height of a pixel, where it is not square.
    pub(crate) pixel_aspect: Option<(u32, u32)>,
    /// The colour the container states.
    pub(crate) colour: Option<ColourInfo>,
}

/// Colour, as the code points of ITU-T H.273.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColourInfo {
    pub(crate) primaries: u8,
    pub(crate) transfer: u8,
    pub(crate) matrix: u8,
    pub(crate) is_full_range: bool,
}

#[derive(Debug)]
struct Inner {
    file: MatroskaFile<GuardedReader>,
    /// The guard the reader inside `file` reports to, reset before and
    /// consulted after every parser call.
    progress: Arc<ProgressGuard>,
    selected: HashSet<u64>,
}

impl MatroskaExtractor {
    /// Open `source` as a Matroska or WebM file.
    ///
    /// Reads only the header and track entries; no media bytes are fetched
    /// until [`MatroskaExtractor::next_sample`] is called.
    pub fn open(source: Arc<dyn ByteSource>) -> Result<Arc<Self>, ExtractorError> {
        let mut reader = ByteSourceReader::new(source);
        // Taken before the reader disappears into the parser, which offers no
        // way back to it.
        let fault = reader.fault_log();
        let layout = Layout::read(&mut reader);
        let start = reader.clone();
        let progress = Arc::new(ProgressGuard::new(REVISIT_READ_LIMIT));
        let reader = GuardedReader::new(reader, Arc::clone(&progress));
        let file = open_file(reader, &progress, &fault)?;

        let timestamp_scale = file.info().timestamp_scale().get();
        let duration_seconds = file
            .info()
            .duration()
            .map(|ticks| ticks * timestamp_scale as f64 / NANOS_PER_SECOND);

        let tracks: Vec<ExtractorTrack> = file.tracks().iter().map(describe_track).collect();

        let encodings = file
            .tracks()
            .iter()
            .filter_map(|track| Some((track.track_number().get(), frame_encoding(track)?)))
            .collect();
        let shapes = file
            .tracks()
            .iter()
            .map(|track| (track.track_number().get(), video_shape(track)))
            .collect();

        // Selecting everything by default means a caller that only wants to
        // enumerate tracks does not have to make a second call, and a caller
        // that wants a subset says so explicitly.
        let selected = tracks.iter().map(|track| track.number).collect();

        Ok(Arc::new(Self {
            inner: Mutex::new(Inner {
                file,
                progress,
                selected,
            }),
            tracks,
            encodings,
            shapes,
            layout,
            start,
            timestamp_scale,
            duration_seconds,
            fault,
        }))
    }

    /// Every track the container declares, in the order it declares them.
    #[must_use]
    pub fn tracks(&self) -> Vec<ExtractorTrack> {
        self.tracks.clone()
    }

    /// The file's duration in seconds, where the container states one.
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f64> {
        self.duration_seconds
    }

    /// Restrict [`MatroskaExtractor::next_sample`] to these track numbers.
    ///
    /// An empty list selects nothing, which is a valid -- if useless -- state
    /// rather than a shorthand for "everything": a caller that computed an
    /// empty selection has a bug, and silently playing all tracks would hide
    /// it behind a wall of audio.
    pub fn select_tracks(&self, tracks: Vec<u64>) {
        let mut inner = self.lock();
        inner.selected = tracks.into_iter().collect();
    }

    /// The next sample on a selected track, or `None` at end of file.
    pub fn next_sample(&self) -> Result<Option<EncodedSample>, ExtractorError> {
        let mut inner = self.lock();
        let scale = self.timestamp_scale;

        let mut frame = Frame::default();
        loop {
            if !read_frame(&mut inner, &mut frame, &self.fault)? {
                return Ok(None);
            }
            if inner.selected.contains(&frame.track) {
                let mut sample = sample_from_frame(&frame, scale);
                if let Some(FrameEncoding::HeaderStripped(header)) =
                    self.encodings.get(&frame.track)
                {
                    sample.data.splice(..0, header.iter().copied());
                }
                return Ok(Some(sample));
            }
        }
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
        let target = seconds.max(0.0);
        let target_ticks = self.ticks_for(target);
        let mut inner = self.lock();

        // The index points at the first video block, and a seek there would
        // lose whatever sound the file stores ahead of it.
        if target_ticks == 0 {
            return self.rewind(&mut inner).map(|()| target);
        }

        // With no video track selected there is no keyframe to find, and audio
        // frames are all independently decodable -- so the requested position
        // is reachable exactly.
        if !inner.has_selected_video(&self.tracks) {
            seek_ticks(&mut inner, target_ticks, target, &self.fault)?;
            return Ok(target);
        }

        // Selected video tracks only, matching `has_selected_video` above. A
        // file with more than one video track would otherwise let the scan
        // land on a keyframe belonging to a track `next_sample` filters out,
        // leaving the reader mid-GOP for the track actually being played --
        // which is a corrupt picture after a seek rather than an error.
        let video_tracks: HashSet<u64> = self
            .tracks
            .iter()
            .filter(|track| track.kind == TrackKind::Video)
            .map(|track| track.number)
            .filter(|number| inner.selected.contains(number))
            .collect();

        // Past the end there is nothing to play, not a last keyframe to go to.
        let is_past_the_end = self.duration_seconds.is_some_and(|end| target > end);
        if !is_past_the_end && let Some(cue) = self.layout.cue_before(target_ticks, &video_tracks) {
            seek_ticks(&mut inner, cue.ticks, target, &self.fault)?;
            // An index can be wrong, and a decoder started in the wrong place
            // shows garbage, so it is believed only once checked.
            if next_on_track(&mut inner, cue.track, &self.fault)?
                .is_some_and(|frame| is_keyframe(&frame) && frame.timestamp == cue.ticks)
            {
                seek_ticks(&mut inner, cue.ticks, target, &self.fault)?;
                return Ok(self.seconds_for(cue.ticks));
            }
        }

        for backoff in SEEK_BACKOFF_SECONDS {
            let from_ticks = target_ticks.saturating_sub(self.ticks_for(backoff));
            seek_ticks(&mut inner, from_ticks, target, &self.fault)?;

            let mut best: Option<u64> = None;
            let mut frame = Frame::default();
            for _ in 0..SEEK_SCAN_FRAME_LIMIT {
                if !read_frame(&mut inner, &mut frame, &self.fault)? {
                    break;
                }
                if frame.timestamp > target_ticks {
                    break;
                }
                if video_tracks.contains(&frame.track) && is_keyframe(&frame) {
                    best = Some(frame.timestamp);
                }
            }

            if let Some(keyframe_ticks) = best {
                seek_ticks(&mut inner, keyframe_ticks, target, &self.fault)?;
                return Ok(self.seconds_for(keyframe_ticks));
            }

            if from_ticks == 0 {
                break;
            }
        }

        // No keyframe at or before the target. Landing on the target itself is
        // better than refusing: the decoder will drop frames until it finds
        // one it can start from, which is a late picture rather than no
        // playback at all.
        seek_ticks(&mut inner, target_ticks, target, &self.fault)?;
        Ok(target)
    }
}

impl MatroskaExtractor {
    /// Why no decoder could use this track's frames, where that is so.
    pub(crate) fn unreadable_reason(&self, track: u64) -> Option<String> {
        match self.encodings.get(&track)? {
            FrameEncoding::HeaderStripped(_) | FrameEncoding::Deflated => None,
            FrameEncoding::Unsupported(name) => Some(format!("its frames are stored {name}")),
        }
    }

    /// Whether this track's samples are zlib streams, not undone here.
    pub(crate) fn is_deflated(&self, track: u64) -> bool {
        self.encodings.get(&track) == Some(&FrameEncoding::Deflated)
    }

    /// Where the file's attached fonts are, read through a reader of its own:
    /// this does not move the one samples come from.
    pub(crate) fn fonts(&self) -> Result<Vec<Font>, ExtractorError> {
        let mut reader = self.start.clone();
        clear_fault(&self.fault);
        let fonts = self.layout.fonts(&mut reader);
        last_fault(&self.fault).map_or(Ok(fonts), |error| Err(error.into()))
    }

    /// How a video track's picture is meant to be shown.
    pub(crate) fn video_shape(&self, track: u64) -> VideoShape {
        self.shapes.get(&track).cloned().unwrap_or_default()
    }

    /// Whether the file is shorter than it says it is.
    ///
    /// A copy that stopped part-way may end between two blocks, which the
    /// parser cannot tell from the end of the film.
    pub(crate) fn is_cut_short(&self) -> bool {
        self.layout.is_cut_short
    }

    /// Go back to the first block of the file, by opening it again: the parser
    /// has no other way there.
    fn rewind(&self, inner: &mut Inner) -> Result<(), ExtractorError> {
        clear_fault(&self.fault);
        let reader = GuardedReader::new(self.start.clone(), Arc::clone(&inner.progress));
        inner.file = open_file(reader, &inner.progress, &self.fault)?;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A poisoned lock means a previous call panicked mid-parse. Recovering
        // the guard is correct here: the parser holds no invariant that a
        // panic could have left half-applied that a subsequent call would not
        // simply fail on again.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ticks_for(&self, seconds: f64) -> u64 {
        let ticks = seconds * NANOS_PER_SECOND / self.timestamp_scale as f64;
        // A float-to-integer `as` saturates, so a negative count is already
        // zero; only an infinite one has to be refused, or it would saturate
        // to the end of the file.
        if ticks.is_finite() { ticks as u64 } else { 0 }
    }

    fn seconds_for(&self, ticks: u64) -> f64 {
        ticks as f64 * self.timestamp_scale as f64 / NANOS_PER_SECOND
    }
}

impl Inner {
    // Equivalent under mutation: with no selected video track the keyframe
    // scan in `seek` finds no keyframe and falls back to the requested
    // position, which is exactly what this short-circuit returns. Answering
    // `true` changes how many frames a seek reads, never where it lands.
    #[mutants::skip]
    fn has_selected_video(&self, tracks: &[ExtractorTrack]) -> bool {
        tracks
            .iter()
            .any(|track| track.kind == TrackKind::Video && self.selected.contains(&track.number))
    }
}

/// Whether a decoder can start at this frame.
///
/// The parser says for every frame it returns; should it ever not, assuming a
/// keyframe is the lesser error. The alternative is a seek that finds no start
/// point at all and never renders, where this at worst shows one corrupt
/// picture before the decoder resynchronises.
fn is_keyframe(frame: &Frame) -> bool {
    frame.is_keyframe.unwrap_or(true)
}

fn sample_from_frame(frame: &Frame, timestamp_scale: u64) -> EncodedSample {
    let scale = timestamp_scale as f64 / NANOS_PER_SECOND;
    EncodedSample {
        track: frame.track,
        data: frame.data.clone(),
        pts_seconds: frame.timestamp as f64 * scale,
        duration_seconds: frame.duration.map(|ticks| ticks as f64 * scale),
        is_keyframe: is_keyframe(frame),
    }
}

/// Run one parser call, turning a panic, or a loop that stopped making
/// progress through the file, into a malformed-file error.
///
/// matroska-demuxer 0.8.1 reads a block's relative timestamp with `i16::abs`,
/// which overflows on `i16::MIN`, both when reading frames and when a seek
/// probes a block's timestamp. Its parser is generic over the reader, so it is
/// compiled into this crate under this crate's overflow checks: a release
/// build wraps and then fails the `u64` conversion as an error, while a build
/// with overflow checks -- every dev build -- panics. A corrupt file is the
/// file's fault, so it is reported as one rather than as a crash.
///
/// A stalled call is refused whatever the parser made of it: matroska-demuxer
/// reads the error [`ProgressGuard`] injects as end of file in several places
/// and may well report success, but a file that sent it round in circles is
/// corrupt, not finished.
fn guard_parse<T>(
    progress: &ProgressGuard,
    parse: impl FnOnce() -> T,
) -> Result<T, ExtractorError> {
    progress.begin();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(parse));
    if progress.is_stalled() {
        return Err(ExtractorError::Malformed {
            detail: "the parser stopped making progress through the file".to_owned(),
        });
    }
    outcome.map_err(|_| ExtractorError::Malformed {
        detail: "the parser rejected a corrupt block".to_owned(),
    })
}

fn open_file(
    reader: GuardedReader,
    progress: &ProgressGuard,
    fault: &FaultLog,
) -> Result<MatroskaFile<GuardedReader>, ExtractorError> {
    guard_parse(progress, || MatroskaFile::open(reader))?
        .map_err(|error| map_demux_error(error, fault))
}

/// The next frame on `track`, unless it is implausibly far away.
fn next_on_track(
    inner: &mut Inner,
    track: u64,
    fault: &FaultLog,
) -> Result<Option<Frame>, ExtractorError> {
    let mut frame = Frame::default();
    for _ in 0..SEEK_SCAN_FRAME_LIMIT {
        if !read_frame(inner, &mut frame, fault)? {
            break;
        }
        if frame.track == track {
            return Ok(Some(frame));
        }
    }
    Ok(None)
}

/// Read the next frame; `false` at end of file.
fn read_frame(
    inner: &mut Inner,
    frame: &mut Frame,
    fault: &FaultLog,
) -> Result<bool, ExtractorError> {
    let Inner { file, progress, .. } = inner;
    clear_fault(fault);
    let is_frame = guard_parse(progress, || file.next_frame(frame))?
        .map_err(|error| map_demux_error(error, fault))?;
    // The parser takes any read error between two blocks for the end of the
    // file, so a lost connection would end the film early.
    match last_fault(fault) {
        Some(error) if !is_frame => Err(error.into()),
        _ => Ok(is_frame),
    }
}

fn seek_ticks(
    inner: &mut Inner,
    ticks: u64,
    requested: f64,
    fault: &FaultLog,
) -> Result<(), ExtractorError> {
    let Inner { file, progress, .. } = inner;
    clear_fault(fault);
    let outcome = guard_parse(progress, || file.seek(ticks))?;
    if let Some(error) = last_fault(fault) {
        return Err(error.into());
    }
    outcome.map_err(|error| ExtractorError::Seek {
        seconds: requested,
        detail: error.to_string(),
    })
}

/// The byte source's failure during the current call, if it failed.
fn last_fault(fault: &FaultLog) -> Option<ByteSourceError> {
    fault
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Forget an earlier call's failure: a source that failed once may work again,
/// and what goes wrong next must not be blamed on it.
fn clear_fault(fault: &FaultLog) {
    *fault
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

fn frame_encoding(track: &TrackEntry) -> Option<FrameEncoding> {
    const FRAMES: u64 = 1;
    let [encoding] = track.content_encodings()? else {
        return Some(FrameEncoding::Unsupported("encoded more than once"));
    };
    if encoding.scope() & FRAMES == 0 {
        return None;
    }
    Some(match encoding.encoding() {
        ContentEncodingValue::Compression(compression) => match compression.algo() {
            ContentCompAlgo::Stripping => {
                FrameEncoding::HeaderStripped(compression.settings().unwrap_or_default().to_vec())
            }
            ContentCompAlgo::Zlib => FrameEncoding::Deflated,
            _ => FrameEncoding::Unsupported("compressed"),
        },
        ContentEncodingValue::Encryption(_) => FrameEncoding::Unsupported("encrypted"),
        ContentEncodingValue::Unknown => FrameEncoding::Unsupported("in an unknown encoding"),
    })
}

fn video_shape(track: &TrackEntry) -> VideoShape {
    let Some(video) = track.video() else {
        return VideoShape::default();
    };
    let pixel_aspect = video.display_width().zip(video.display_height()).and_then(
        |(display_width, display_height)| {
            // The ratio of the shown shape to the stored one.
            let horizontal = display_width
                .get()
                .checked_mul(video.pixel_height().get())?;
            let vertical = display_height
                .get()
                .checked_mul(video.pixel_width().get())?;
            let divisor = greatest_common_divisor(horizontal, vertical);
            let aspect = (
                u32::try_from(horizontal / divisor).ok()?,
                u32::try_from(vertical / divisor).ok()?,
            );
            (aspect != (1, 1)).then_some(aspect)
        },
    );
    VideoShape {
        pixel_aspect,
        colour: video.colour().and_then(colour_info),
    }
}

fn greatest_common_divisor(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        greatest_common_divisor(b, a % b)
    }
}

/// The colour a track states, unless it says nothing of its transfer function,
/// in which case the video's own headers are the better witness.
fn colour_info(colour: &Colour) -> Option<ColourInfo> {
    const UNSPECIFIED: u8 = 2;
    // The parser names each code point; this asks it which number it named.
    fn code_point<T: From<u64> + PartialEq>(value: Option<T>) -> u8 {
        let value = value.filter(|value| *value != T::from(u64::from(UNSPECIFIED)));
        value
            .and_then(|value| (0..=u8::MAX).find(|&code| T::from(u64::from(code)) == value))
            .unwrap_or(UNSPECIFIED)
    }
    let transfer = code_point::<TransferCharacteristics>(colour.transfer_characteristics());
    (transfer != UNSPECIFIED).then(|| ColourInfo {
        primaries: code_point::<Primaries>(colour.primaries()),
        transfer,
        matrix: code_point(colour.matrix_coefficients()),
        is_full_range: colour.range() == Some(Range::Full),
    })
}

fn describe_track(track: &TrackEntry) -> ExtractorTrack {
    let codec_id = track.codec_id().to_owned();
    let kind = match track.track_type() {
        TrackType::Video => TrackKind::Video,
        TrackType::Audio => TrackKind::Audio,
        TrackType::Subtitle => TrackKind::Subtitle,
        _ => TrackKind::Other,
    };

    let video = track.video();
    let audio = track.audio();

    ExtractorTrack {
        number: track.track_number().get(),
        kind,
        video_codec: (kind == TrackKind::Video)
            .then(|| VideoCodec::from_matroska_codec_id(&codec_id)),
        audio_codec: (kind == TrackKind::Audio)
            .then(|| AudioCodec::from_matroska_codec_id(&codec_id)),
        subtitle_format: (kind == TrackKind::Subtitle).then(|| subtitle_format(&codec_id)),
        codec_private: track.codec_private().unwrap_or_default().to_vec(),
        width: video.map_or(0, |video| clamp_u32(video.pixel_width().get())),
        height: video.map_or(0, |video| clamp_u32(video.pixel_height().get())),
        sample_rate: audio.map_or(0, |audio| clamp_u32(audio.sampling_frequency() as u64)),
        channels: audio.map_or(0, |audio| {
            u16::try_from(audio.channels().get()).unwrap_or(u16::MAX)
        }),
        language: track.language().map(str::to_owned),
        name: track.name().map(str::to_owned),
        is_default: track.flag_default(),
        is_forced: track.flag_forced(),
        codec_id,
    }
}

fn subtitle_format(codec_id: &str) -> SubtitleFormat {
    match codec_id.trim().to_ascii_uppercase().as_str() {
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => SubtitleFormat::SubRip,
        "S_TEXT/ASS" | "S_TEXT/SSA" => SubtitleFormat::Ass,
        "S_TEXT/WEBVTT" => SubtitleFormat::WebVtt,
        "S_HDMV/PGS" => SubtitleFormat::Pgs,
        "S_VOBSUB" => SubtitleFormat::VobSub,
        _ => SubtitleFormat::Unknown,
    }
}

fn clamp_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The containers this extractor can open, as lowercased file extensions.
pub const CONTAINERS: [&str; 3] = ["mkv", "webm", "mka"];

/// Classify a parser failure, consulting the reader's fault log first.
///
/// An `IoError` here is ambiguous on its own: it is what the parser reports
/// both when the byte source failed *and* when a corrupt file declared an
/// element longer than the bytes that follow it. Only the reader knows which
/// happened, so it is asked rather than guessed at -- the difference is
/// "check your connection" against "this file is damaged", and getting it
/// backwards sends the viewer to retry something that will never work.
fn map_demux_error(error: matroska_demuxer::DemuxError, fault: &FaultLog) -> ExtractorError {
    use matroska_demuxer::DemuxError;

    if let Some(source_error) = last_fault(fault) {
        return source_error.into();
    }

    match error {
        // The source was fine, so this is the parser running off the end of a
        // file that lied about its own structure.
        DemuxError::IoError(inner) => ExtractorError::Malformed {
            detail: inner.to_string(),
        },
        DemuxError::UnsupportedDocType(_) | DemuxError::UnsupportedDocTypeReadVersion(_) => {
            ExtractorError::Unsupported {
                detail: error.to_string(),
            }
        }
        other => ExtractorError::Malformed {
            detail: other.to_string(),
        },
    }
}

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;
