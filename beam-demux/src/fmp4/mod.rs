//! Repackaging Matroska as fragmented MP4, for Media Source Extensions.
//!
//! [`Remuxer`] reads a file through [`MatroskaExtractor`] and produces what a
//! browser's source buffers take: an initialisation segment for each track, then
//! segments of about a second. Subtitles come out beside them, as the bytes the
//! file stores. Every sample's bytes are the file's own, but for sound the
//! browser has no decoder for: [`Remuxer::select_decoded`] passes that through a
//! decoder it is given, and it comes out as FLAC.
//!
//! What it holds is bounded whatever the file's length: at most a second of each
//! selected track, or [`SEGMENT_BYTES`], and the few frames a decoder may
//! reorder.

mod bits;
mod boxes;
mod codec;
mod decoded;
mod segment;
mod silence;
mod timing;

pub use codec::MediaFormat;
pub use decoded::{AudioDecoder, Pcm};

use crate::byte_source::ByteSource;
use crate::error::ExtractorError;
use crate::layout::Font;
use crate::mkv::{EncodedSample, ExtractorTrack, MatroskaExtractor, SubtitleFormat, TrackKind};
use decoded::{DecodedSound, FrameShape};
use silence::Silence;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use timing::{DecodeTimeline, Sample, TIMESCALE, TimedSample};

/// How much of a track one segment holds.
const SEGMENT_TICKS: u64 = TIMESCALE as u64;
/// Where a segment is cut early, so a high bit rate costs more segments rather
/// than more memory.
const SEGMENT_BYTES: usize = 4 * 1024 * 1024;

/// How far one track may run ahead of the other before the other is taken to
/// have a hole in it, or to be over.
const LAG_TICKS: u64 = 5 * TIMESCALE as u64;

/// How late sound may start after the keyframe reading began on before the wait
/// is covered. A browser bridges a frame or two itself.
const LEADING_GAP_TICKS: u64 = TIMESCALE as u64 / 25;

/// How long a hole in sound may be before it is filled. Less is a muxer's
/// rounding, or a frame lost.
const SOUND_GAP_TICKS: u64 = TIMESCALE as u64 / 10;

/// The most silence written at once, whatever times a damaged file states.
const MAX_SILENCE_TICKS: u64 = 600 * TIMESCALE as u64;

/// How much of a file is read looking for each track's first frame, which some
/// codecs are described by.
const PROBE_FRAMES: usize = 2_000;
const PROBE_BYTES: usize = 16 * 1024 * 1024;

/// How many frames of a track are tried for one that decodes: a few seconds.
const DECODED_FRAMES: usize = 200;

/// How long a caption stays when the file does not say.
const DEFAULT_CAPTION_SECONDS: f64 = 5.0;

/// A track, and what a browser can be given of it.
#[derive(Debug, Clone, PartialEq)]
pub struct RemuxTrack {
    /// The track as the container describes it.
    pub track: ExtractorTrack,
    /// What it comes out as.
    pub output: TrackOutput,
    /// Whether [`Remuxer::select_decoded`] can hand it over as FLAC, given a
    /// decoder for AC-3 and DTS.
    pub is_decodable: bool,
}

/// What a track comes out as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackOutput {
    /// Fragmented MP4. Whether the browser decodes it is for the browser to
    /// say, from the codec string.
    Media(MediaFormat),
    /// Text, in this format.
    Text(SubtitleFormat),
    /// Pictures, in this format.
    Pictures(SubtitleFormat),
    /// Nothing, and why.
    Unplayable(String),
}

impl TrackOutput {
    fn is_subtitle(&self) -> bool {
        matches!(self, Self::Text(_) | Self::Pictures(_))
    }
}

/// Something read out of the file, in the order it is stored.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Samples to append to a track's source buffer.
    Segment {
        /// The track's number.
        track: u64,
        /// The media segment.
        bytes: Vec<u8>,
        /// When each keyframe in it is shown, in seconds.
        keyframes: Vec<f64>,
    },
    /// One subtitle.
    Caption {
        /// The track's number.
        track: u64,
        /// The text or the pictures, as the file stores them.
        data: Vec<u8>,
        /// They are a zlib stream, which is for the caller to undo: the browser
        /// can, and this crate has nothing that does.
        is_deflated: bool,
        /// When it appears, in seconds.
        start: f64,
        /// When it goes, in seconds, where the file says so. Text it does not
        /// say so of is given a few seconds.
        end: Option<f64>,
    },
    /// The file has no more samples.
    End,
}

/// Reads a Matroska file as fragmented MP4.
#[derive(Debug)]
pub struct Remuxer {
    extractor: Arc<MatroskaExtractor>,
    tracks: Vec<RemuxTrack>,
    duration_seconds: Option<f64>,
    /// What fills a hole in each audio track.
    silences: HashMap<u64, Silence>,
    /// The first frame of each track that can be decoded, which says how, or a
    /// later one where that is damaged.
    first_frames: HashMap<u64, Vec<u8>>,
    lanes: Vec<Lane>,
    sequence: u32,
    ready: VecDeque<Output>,
    is_finished: bool,
}

/// One track being written.
#[derive(Debug)]
struct Lane {
    track: u64,
    is_video: bool,
    timeline: DecodeTimeline,
    segment: Vec<TimedSample>,
    /// When the newest sample is shown, or where reading began.
    reached: Option<u64>,
    /// Whether a sample has been read since then.
    has_samples: bool,
    /// The last picture was made to last to the end of the file.
    is_stretched: bool,
    /// What fills a hole in this track's sound.
    silence: Option<Silence>,
    /// When the sound read so far ends.
    sound_ends: u64,
    /// Where the silence being written began, and its frames so far.
    silent: Option<(u64, u64)>,
    /// When the keyframe a video lane started on is shown.
    first_keyframe: Option<u64>,
    /// What this track's sound is decoded by, where the browser cannot.
    decoded: Option<DecodedSound>,
}

impl Lane {
    fn new(track: u64, is_video: bool, silence: Option<Silence>) -> Self {
        Self {
            track,
            is_video,
            timeline: if is_video {
                DecodeTimeline::reordered()
            } else {
                DecodeTimeline::laced()
            },
            segment: Vec::new(),
            reached: None,
            has_samples: false,
            is_stretched: false,
            silence,
            sound_ends: 0,
            silent: None,
            first_keyframe: None,
            decoded: None,
        }
    }

    fn decoding(track: u64, sound: DecodedSound) -> Self {
        let silence = Silence::between(&sound);
        Self {
            decoded: Some(sound),
            ..Self::new(track, false, Some(silence))
        }
    }

    /// This lane with nothing read.
    fn emptied(&mut self) -> Self {
        let mut decoded = self.decoded.take();
        if let Some(sound) = &mut decoded {
            sound.reset();
        }
        Self {
            decoded,
            ..Self::new(self.track, self.is_video, self.silence.take())
        }
    }

    /// Add a sample, unless no decoder could use it: video before the keyframe
    /// reading began on, in either order, refers to frames never read.
    ///
    /// Sound that starts late, or comes back after a hole, has silence put
    /// before it, for the reason [`Remuxer::fill_hole`] gives.
    fn push(&mut self, mut sample: Sample) {
        if let Some(sound) = &mut self.decoded {
            sample.data = sound.transcode(&sample.data);
        }
        if self.is_video {
            if self.first_keyframe.is_none() && sample.is_keyframe {
                self.first_keyframe = Some(sample.presented_at);
            }
            if self
                .first_keyframe
                .is_none_or(|first| sample.presented_at < first)
            {
                return;
            }
        }
        if !self.is_video {
            let ends = match self.reached {
                Some(from) if !self.has_samples => from + LEADING_GAP_TICKS,
                _ => self.sound_ends + SOUND_GAP_TICKS,
            };
            if sample.presented_at > ends && self.reached.is_some() {
                self.fill_silence(sample.presented_at);
            }
            let frame = self.silence.as_ref().map_or(0, |silence| silence.ticks(1));
            // Several frames may share a block, and with it one time.
            let is_laced = self.has_samples && self.reached == Some(sample.presented_at);
            let starts = if is_laced {
                self.sound_ends
            } else {
                sample.presented_at
            };
            self.sound_ends = starts + frame;
            self.silent = None;
        }
        self.reached = self.reached.max(Some(sample.presented_at));
        self.has_samples = true;
        self.is_stretched = false;
        self.timeline.push(sample);
    }

    /// Write silence from where the sound ends up to `until`.
    fn fill_silence(&mut self, until: u64) {
        let Some(silence) = &self.silence else {
            return;
        };
        let from = match self.reached {
            Some(from) if !self.has_samples => from,
            _ => self.sound_ends,
        };
        let until = until.min(from.saturating_add(MAX_SILENCE_TICKS));
        let (began, written) = self.silent.unwrap_or((from, 0));
        let mut frames = written;
        // Bounded by the hole as well as by the frames' own length, so that a
        // fault in working that out cannot take all the memory there is.
        for frame in written..Silence::most_frames(until.saturating_sub(began)) {
            if began + silence.ticks(frame + 1) > until {
                break;
            }
            self.timeline.push(Sample {
                data: silence.frame.clone(),
                presented_at: began + silence.ticks(frame),
                is_keyframe: true,
            });
            self.reached = Some(began + silence.ticks(frame));
            self.has_samples = true;
            frames = frame + 1;
        }
        if frames > 0 {
            self.sound_ends = began + silence.ticks(frames);
            self.silent = Some((began, frames));
        }
    }

    /// Whether the segment being filled is as large as one gets.
    fn is_segment_full(&self) -> bool {
        let ticks: u64 = self
            .segment
            .iter()
            .map(|timed| u64::from(timed.duration))
            .sum();
        let bytes: usize = self
            .segment
            .iter()
            .map(|timed| timed.sample.data.len())
            .sum();
        ticks >= SEGMENT_TICKS || bytes >= SEGMENT_BYTES
    }
}

impl Remuxer {
    /// Open `source`, and describe its tracks.
    ///
    /// `fallback_duration` is used where the container states no duration.
    /// Nothing is selected until [`Remuxer::select`].
    pub fn open(
        source: Arc<dyn ByteSource>,
        fallback_duration: Option<f64>,
    ) -> Result<Self, ExtractorError> {
        let extractor = MatroskaExtractor::open(source)?;
        let duration_seconds = extractor
            .duration_seconds()
            .or(fallback_duration)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
        let described = extractor.tracks();
        let first_frames = probe_first_frames(&extractor, &described)?;
        extractor.seek(0.0)?;

        let tracks: Vec<_> = described
            .into_iter()
            .map(|track| {
                let first_frame = first_frames.get(&track.number);
                let output = describe_output(&extractor, &track, first_frame);
                let is_decodable = extractor.unreadable_reason(track.number).is_none()
                    && decoded::is_decodable(
                        &track,
                        first_frame.map(|sample| sample.data.as_slice()),
                    );
                RemuxTrack {
                    track,
                    output,
                    is_decodable,
                }
            })
            .collect();
        let silences = tracks
            .iter()
            .filter_map(|RemuxTrack { track, .. }| {
                let first_frame = first_frames.get(&track.number);
                let first_frame = first_frame.map(|sample| sample.data.as_slice());
                Some((track.number, Silence::of(track, first_frame)?))
            })
            .collect();
        let first_frames = first_frames
            .into_iter()
            .filter(|(number, _)| {
                let is_it = |track: &&RemuxTrack| track.track.number == *number;
                tracks.iter().find(is_it).is_some_and(|it| it.is_decodable)
            })
            .map(|(number, sample)| (number, sample.data))
            .collect();

        Ok(Self {
            extractor,
            tracks,
            duration_seconds,
            silences,
            first_frames,
            lanes: Vec::new(),
            sequence: 0,
            ready: VecDeque::new(),
            is_finished: false,
        })
    }

    /// Every track the container declares, in its order.
    #[must_use]
    pub fn tracks(&self) -> &[RemuxTrack] {
        &self.tracks
    }

    /// The file's duration in seconds, where it is known.
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f64> {
        self.duration_seconds
    }

    /// Read these audio and video tracks from now on, and every subtitle track
    /// beside them. [`Remuxer::seek`] says where from.
    pub fn select(&mut self, tracks: &[u64]) {
        let mut selected = Vec::new();
        self.lanes.clear();
        for RemuxTrack { track, output, .. } in &self.tracks {
            match output {
                TrackOutput::Media(_) if tracks.contains(&track.number) => {
                    let is_video = track.kind == TrackKind::Video;
                    let silence = self.silences.get(&track.number).cloned();
                    self.lanes.push(Lane::new(track.number, is_video, silence));
                    selected.push(track.number);
                }
                TrackOutput::Text(_) | TrackOutput::Pictures(_) => selected.push(track.number),
                TrackOutput::Media(_) | TrackOutput::Unplayable(_) => {}
            }
        }
        self.extractor.select_tracks(selected);
    }

    /// [`Remuxer::select`], with the sound of `audio` decoded by `decoder`.
    ///
    /// Where that fails, nothing near the start of the track decodes.
    pub fn select_decoded(
        &mut self,
        video: u64,
        audio: u64,
        mut decoder: Box<dyn AudioDecoder>,
    ) -> Result<(), ExtractorError> {
        self.select(&[video]);
        let shape = self.decoded_shape(audio, decoder.as_mut())?;
        let track = self.tracks.iter().find(|it| it.track.number == audio);
        let (it, shape) = track
            .zip(shape)
            .ok_or_else(|| ExtractorError::Unsupported {
                detail: format!("track {audio} cannot be decoded"),
            })?;
        let sound = DecodedSound::new(&it.track, shape, decoder);
        self.lanes.push(Lane::decoding(audio, sound));
        let subtitles = self.tracks.iter().filter(|it| it.output.is_subtitle());
        let subtitles = subtitles.map(|it| it.track.number);
        self.extractor
            .select_tracks(subtitles.chain([video, audio]).collect());
        Ok(())
    }

    /// What `decoder` makes of a track's frames, from the first that is not
    /// damaged. That one is kept, so that selecting the track again, as every
    /// seek does, does not look for it again.
    fn decoded_shape(
        &mut self,
        number: u64,
        decoder: &mut dyn AudioDecoder,
    ) -> Result<Option<FrameShape>, ExtractorError> {
        let Some(first) = self.first_frames.get(&number) else {
            return Ok(None);
        };
        if let Some(shape) = FrameShape::of(decoder, first) {
            return Ok(Some(shape));
        }
        self.extractor.select_tracks(vec![number]);
        self.extractor.seek(0.0)?;
        for _ in 0..DECODED_FRAMES {
            let Some(sample) = self.extractor.next_sample()? else {
                break;
            };
            if let Some(shape) = FrameShape::of(decoder, &sample.data) {
                self.first_frames.insert(number, sample.data);
                return Ok(Some(shape));
            }
        }
        Ok(None)
    }

    /// The private bytes of a track: for subtitles, their styles or palette.
    #[must_use]
    pub fn codec_private(&self, number: u64) -> Option<&[u8]> {
        let track = self.tracks.iter().find(|it| it.track.number == number)?;
        Some(&track.track.codec_private)
    }

    /// Where the fonts attached to the file are, for its subtitles.
    pub fn fonts(&self) -> Result<Vec<Font>, ExtractorError> {
        self.extractor.fonts()
    }

    /// The initialisation segment for a track, where it is one that has one.
    #[must_use]
    pub fn init_segment(&self, number: u64) -> Option<Vec<u8>> {
        let RemuxTrack { track, output, .. } =
            self.tracks.iter().find(|it| it.track.number == number)?;
        let lane = self.lanes.iter().find(|lane| lane.track == number);
        if let Some(sound) = lane.and_then(|lane| lane.decoded.as_ref()) {
            return Some(segment::init_segment(track, &sound.format()));
        }
        match output {
            TrackOutput::Media(format) => Some(segment::init_segment(track, format)),
            TrackOutput::Text(_) | TrackOutput::Pictures(_) | TrackOutput::Unplayable(_) => None,
        }
    }

    /// Read on from the last keyframe at or before `seconds`, and say where
    /// that is.
    pub fn seek(&mut self, seconds: f64) -> Result<f64, ExtractorError> {
        self.ready.clear();
        self.is_finished = false;
        let landed = self.extractor.seek(seconds)?;
        for lane in &mut self.lanes {
            *lane = lane.emptied();
            lane.reached = Some(ticks(landed));
        }
        Ok(landed)
    }

    /// Read until there is something to hand over.
    pub fn next_output(&mut self) -> Result<Output, ExtractorError> {
        loop {
            if let Some(output) = self.ready.pop_front() {
                return Ok(output);
            }
            if self.is_finished {
                return Ok(Output::End);
            }
            match self.extractor.next_sample()? {
                Some(sample) => self.take(sample),
                None if self.extractor.is_cut_short() => {
                    return Err(ExtractorError::Malformed {
                        detail: "the file ends before its last cluster does".to_owned(),
                    });
                }
                None => self.finish(),
            }
        }
    }

    fn take(&mut self, sample: EncodedSample) {
        let number = sample.track;
        let Some(index) = self.lanes.iter().position(|lane| lane.track == number) else {
            let track = self.tracks.iter().find(|it| it.track.number == number);
            let is_text = track.is_some_and(|it| matches!(it.output, TrackOutput::Text(_)));
            let duration = sample
                .duration_seconds
                .or(is_text.then_some(DEFAULT_CAPTION_SECONDS));
            self.ready.push_back(Output::Caption {
                track: number,
                start: sample.pts_seconds,
                end: duration.map(|duration| sample.pts_seconds + duration),
                data: sample.data,
                is_deflated: self.extractor.is_deflated(number),
            });
            return;
        };
        self.lanes[index].push(to_ticks(sample));
        self.fill_segment(index);

        let reached = self.lanes[index].reached;
        for behind in 0..self.lanes.len() {
            if behind != index {
                self.fill_hole(behind, reached);
            }
        }
    }

    /// Cover a hole in one track while another plays on.
    ///
    /// A browser plays only where every source buffer has something, so a
    /// commentary that ends before the film, or a file whose sound starts late,
    /// would stop playback for good. Sound is followed by silence, a little
    /// behind the other track in case more of it is still to come. The last
    /// picture is made to last to the end of the file; pictures that do come
    /// later replace what they overlap.
    fn fill_hole(&mut self, index: usize, reached: Option<u64>) {
        let lane = &mut self.lanes[index];
        let Some((behind, ahead)) = lane.reached.zip(reached) else {
            return;
        };
        if ahead <= behind + LAG_TICKS {
            return;
        }
        if !lane.is_video {
            lane.fill_silence(ahead - LAG_TICKS);
        } else if let Some(end) = self.duration_seconds.map(ticks)
            && !lane.is_stretched
        {
            lane.is_stretched = true;
            lane.timeline.flush(Some(end));
            self.fill_segment(index);
            self.cut_segment(index);
            return;
        }
        self.fill_segment(index);
    }

    /// Move every settled sample into the lane's segment, handing the segment
    /// over whenever it is full.
    fn fill_segment(&mut self, index: usize) {
        while let Some(timed) = self.lanes[index].timeline.pop() {
            self.lanes[index].segment.push(timed);
            if self.lanes[index].is_segment_full() {
                self.cut_segment(index);
            }
        }
    }

    fn cut_segment(&mut self, index: usize) {
        let samples = std::mem::take(&mut self.lanes[index].segment);
        if samples.is_empty() {
            return;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.ready.push_back(Output::Segment {
            track: self.lanes[index].track,
            keyframes: samples
                .iter()
                .filter(|timed| timed.sample.is_keyframe)
                .map(|timed| seconds(timed.sample.presented_at))
                .collect(),
            bytes: segment::media_segment(self.sequence, &samples),
        });
    }

    fn finish(&mut self) {
        self.is_finished = true;
        let reached = self.lanes.iter().filter_map(|lane| lane.reached).max();
        for lane in self.lanes.iter_mut().filter(|lane| !lane.is_video) {
            if let Some(reached) = reached.filter(|&at| at > lane.sound_ends + SOUND_GAP_TICKS) {
                lane.fill_silence(reached);
            }
        }
        for index in 0..self.lanes.len() {
            self.lanes[index].timeline.flush(None);
            self.fill_segment(index);
            self.cut_segment(index);
        }
    }
}

/// Read the first frame of every audio and video track, or as many as turn up
/// near the start of the file.
fn probe_first_frames(
    extractor: &MatroskaExtractor,
    tracks: &[ExtractorTrack],
) -> Result<HashMap<u64, EncodedSample>, ExtractorError> {
    let mut missing: HashSet<u64> = tracks
        .iter()
        .filter(|track| matches!(track.kind, TrackKind::Video | TrackKind::Audio))
        .map(|track| track.number)
        .collect();
    extractor.select_tracks(missing.iter().copied().collect());

    let mut first_frames = HashMap::new();
    let mut bytes = 0;
    for _ in 0..PROBE_FRAMES {
        if missing.is_empty() || bytes > PROBE_BYTES {
            break;
        }
        let Some(sample) = extractor.next_sample()? else {
            break;
        };
        bytes += sample.data.len();
        if missing.remove(&sample.track) {
            first_frames.insert(sample.track, sample);
        }
    }
    Ok(first_frames)
}

fn describe_output(
    extractor: &MatroskaExtractor,
    track: &ExtractorTrack,
    first_frame: Option<&EncodedSample>,
) -> TrackOutput {
    if let Some(reason) = extractor.unreadable_reason(track.number) {
        return TrackOutput::Unplayable(reason);
    }
    if extractor.is_deflated(track.number) && track.kind != TrackKind::Subtitle {
        return TrackOutput::Unplayable("its frames are stored compressed".to_owned());
    }
    if track.kind == TrackKind::Subtitle {
        return match track.subtitle_format {
            Some(
                format @ (SubtitleFormat::SubRip | SubtitleFormat::Ass | SubtitleFormat::WebVtt),
            ) => TrackOutput::Text(format),
            Some(format @ (SubtitleFormat::Pgs | SubtitleFormat::VobSub)) => {
                TrackOutput::Pictures(format)
            }
            _ => TrackOutput::Unplayable(format!("{} is not a known format", track.codec_id)),
        };
    }
    let shape = extractor.video_shape(track.number);
    let first_frame = first_frame.map(|sample| sample.data.as_slice());
    match codec::media_format(track, &shape, first_frame) {
        Ok(format) => TrackOutput::Media(format),
        Err(reason) => TrackOutput::Unplayable(reason),
    }
}

fn to_ticks(sample: EncodedSample) -> Sample {
    Sample {
        presented_at: ticks(sample.pts_seconds),
        is_keyframe: sample.is_keyframe,
        data: sample.data,
    }
}

fn ticks(seconds: f64) -> u64 {
    // A float-to-integer `as` saturates, so this is total.
    (seconds * f64::from(TIMESCALE)).round() as u64
}

fn seconds(ticks: u64) -> f64 {
    ticks as f64 / f64::from(TIMESCALE)
}

#[cfg(test)]
mod tests;
