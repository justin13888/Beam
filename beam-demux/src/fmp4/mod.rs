//! Repackaging Matroska as fragmented MP4, for Media Source Extensions.
//!
//! [`Remuxer`] reads a file through [`MatroskaExtractor`] and produces what a
//! browser's source buffers take: an initialisation segment for each track, then
//! segments of about a second. Text subtitles come out beside them, as the bytes
//! the file stores. Nothing is decoded or re-encoded: every sample's bytes are
//! the file's own.
//!
//! What it holds is bounded whatever the file's length: at most a second of each
//! selected track, or [`SEGMENT_BYTES`], and the few frames a decoder may
//! reorder.

mod bits;
mod boxes;
mod codec;
mod segment;
mod silence;
mod timing;

pub use codec::MediaFormat;

use crate::byte_source::ByteSource;
use crate::error::ExtractorError;
use crate::mkv::{EncodedSample, ExtractorTrack, MatroskaExtractor, SubtitleFormat, TrackKind};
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

/// How long a caption stays when the file does not say.
const DEFAULT_CAPTION_SECONDS: f64 = 5.0;

/// A track, and what a browser can be given of it.
#[derive(Debug, Clone, PartialEq)]
pub struct RemuxTrack {
    /// The track as the container describes it.
    pub track: ExtractorTrack,
    /// What it comes out as.
    pub output: TrackOutput,
}

/// What a track comes out as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackOutput {
    /// Fragmented MP4. Whether the browser decodes it is for the browser to
    /// say, from the codec string.
    Media(MediaFormat),
    /// Text, in this format.
    Text(SubtitleFormat),
    /// Nothing, and why.
    Unplayable(String),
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
        /// The text, as the file stores it.
        text: Vec<u8>,
        /// When it appears, in seconds.
        start: f64,
        /// When it goes, in seconds.
        end: f64,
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
        }
    }

    /// Add a sample, unless no decoder could use it: video before the keyframe
    /// reading began on, in either order, refers to frames never read.
    ///
    /// Sound that starts late, or comes back after a hole, has silence put
    /// before it, for the reason [`Remuxer::fill_hole`] gives.
    fn push(&mut self, sample: Sample) {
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
                RemuxTrack { track, output }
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

        Ok(Self {
            extractor,
            tracks,
            duration_seconds,
            silences,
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

    /// Read these audio and video tracks from now on, and every text subtitle
    /// track beside them. [`Remuxer::seek`] says where from.
    pub fn select(&mut self, tracks: &[u64]) {
        let mut selected = Vec::new();
        self.lanes.clear();
        for RemuxTrack { track, output } in &self.tracks {
            match output {
                TrackOutput::Media(_) if tracks.contains(&track.number) => {
                    let is_video = track.kind == TrackKind::Video;
                    let silence = self.silences.get(&track.number).cloned();
                    self.lanes.push(Lane::new(track.number, is_video, silence));
                    selected.push(track.number);
                }
                TrackOutput::Text(_) => selected.push(track.number),
                TrackOutput::Media(_) | TrackOutput::Unplayable(_) => {}
            }
        }
        self.extractor.select_tracks(selected);
    }

    /// The initialisation segment for a track, where it is one that has one.
    #[must_use]
    pub fn init_segment(&self, number: u64) -> Option<Vec<u8>> {
        self.tracks
            .iter()
            .find(|track| track.track.number == number)
            .and_then(|RemuxTrack { track, output }| match output {
                TrackOutput::Media(format) => Some(segment::init_segment(track, format)),
                TrackOutput::Text(_) | TrackOutput::Unplayable(_) => None,
            })
    }

    /// Read on from the last keyframe at or before `seconds`, and say where
    /// that is.
    pub fn seek(&mut self, seconds: f64) -> Result<f64, ExtractorError> {
        self.ready.clear();
        self.is_finished = false;
        let landed = self.extractor.seek(seconds)?;
        for lane in &mut self.lanes {
            *lane = Lane::new(lane.track, lane.is_video, lane.silence.take());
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
            self.ready.push_back(Output::Caption {
                track: number,
                start: sample.pts_seconds,
                end: sample.pts_seconds
                    + sample.duration_seconds.unwrap_or(DEFAULT_CAPTION_SECONDS),
                text: sample.data,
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
    if track.kind == TrackKind::Subtitle {
        return match track.subtitle_format {
            Some(
                format @ (SubtitleFormat::SubRip | SubtitleFormat::Ass | SubtitleFormat::WebVtt),
            ) => TrackOutput::Text(format),
            Some(SubtitleFormat::Pgs | SubtitleFormat::VobSub) => {
                TrackOutput::Unplayable("its subtitles are pictures, not text".to_owned())
            }
            _ => TrackOutput::Unplayable(format!("{} is not a known text format", track.codec_id)),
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
