//! Sound the browser has no decoder for, decoded here and handed over as FLAC.
//!
//! A browser plays FLAC from fragmented MP4 like any other codec, so sound
//! decoded elsewhere takes the same road as sound that was not: the media
//! element keeps it in step through seeks, pauses and changes of speed, and
//! nothing here has a clock. FLAC loses nothing of what was decoded, and
//! is a matter of arithmetic to write.
//!
//! The decoding itself is an [`AudioDecoder`]'s, because this crate holds no
//! codec: `beam-web` gives it one in a module of its own (ADR-0027).

use super::bits::crc16;
use super::codec::{MediaFormat, flac_format};
use crate::codec::AudioCodec;
use crate::mkv::{ExtractorTrack, TrackKind};
use std::fmt::Debug;

/// Decodes one track's frames, in order.
pub trait AudioDecoder: Debug {
    /// The sound in `frame`, or `None` where it is damaged.
    fn decode(&mut self, frame: &[u8]) -> Option<Pcm>;
    /// The next frame does not follow the last.
    fn reset(&mut self);
}

/// Decoded sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    /// How many samples each channel has in a second.
    pub rate: u32,
    /// Which channels there are, as the bits of [`Speaker`].
    pub layout: u32,
    /// The channels' samples for each moment in turn, the channels in the order
    /// of their bits, from -1 to 1.
    pub samples: Vec<f32>,
}

/// Where a channel is heard, numbered as in `WAVEFORMATEXTENSIBLE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Speaker {
    FrontLeft = 0x1,
    FrontRight = 0x2,
    FrontCentre = 0x4,
    LowFrequency = 0x8,
    BackLeft = 0x10,
    BackRight = 0x20,
    BackCentre = 0x100,
    SideLeft = 0x200,
    SideRight = 0x400,
}

/// Half the power, for one channel heard from two places.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The channels a track comes out with. Fixed for the whole track, since a
/// source buffer is told once, though a film's own frames may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channels {
    Stereo,
    /// Front left and right, centre, low frequency, back left and right: FLAC's
    /// six.
    Surround,
}

impl Channels {
    fn count(self) -> usize {
        match self {
            Self::Stereo => 2,
            Self::Surround => 6,
        }
    }

    /// How loud `speaker` is in each channel.
    fn gains(self, speaker: Speaker, is_alone: bool) -> [f32; 6] {
        use Speaker::*;
        match (self, speaker) {
            (Self::Stereo, FrontCentre) if is_alone => [1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            (_, FrontLeft) => [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            (_, FrontRight) => [0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
            (Self::Stereo, FrontCentre) => [HALF_POWER, HALF_POWER, 0.0, 0.0, 0.0, 0.0],
            (Self::Stereo, BackLeft | SideLeft) => [HALF_POWER, 0.0, 0.0, 0.0, 0.0, 0.0],
            (Self::Stereo, BackRight | SideRight) => [0.0, HALF_POWER, 0.0, 0.0, 0.0, 0.0],
            (Self::Stereo, BackCentre) => [0.5, 0.5, 0.0, 0.0, 0.0, 0.0],
            (Self::Stereo, LowFrequency) => [0.0; 6],
            (Self::Surround, FrontCentre) => [0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            (Self::Surround, LowFrequency) => [0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            (Self::Surround, BackLeft | SideLeft) => [0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            (Self::Surround, BackRight | SideRight) => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            (Self::Surround, BackCentre) => [0.0, 0.0, 0.0, 0.0, HALF_POWER, HALF_POWER],
        }
    }
}

/// Whether an [`AudioDecoder`] for AC-3 and DTS decodes this track: what its
/// first frame is, and not only what the container calls it. A DTS track may
/// hold nothing but an extension, which is another codec.
pub(super) fn is_decodable(track: &ExtractorTrack, first_frame: Option<&[u8]>) -> bool {
    const DTS_CORE: &[u8] = &[0x7F, 0xFE, 0x80, 0x01];
    const AC3: &[u8] = &[0x0B, 0x77];
    /// The last `bsid` that is AC-3. E-AC-3 begins alike and has 16.
    const LAST_AC3: u8 = 10;

    let Some(frame) = first_frame.filter(|_| track.kind == TrackKind::Audio) else {
        return false;
    };
    match track.audio_codec {
        Some(AudioCodec::Dts) => frame.starts_with(DTS_CORE),
        Some(AudioCodec::Ac3) => {
            frame.starts_with(AC3) && frame.get(5).is_some_and(|byte| byte >> 3 <= LAST_AC3)
        }
        _ => false,
    }
}

/// A track's sound on its way from a decoder to FLAC.
#[derive(Debug)]
pub(super) struct DecodedSound {
    decoder: Box<dyn AudioDecoder>,
    channels: Channels,
    pub(super) rate: u32,
    /// How many samples each channel has in a frame.
    pub(super) frame_samples: usize,
}

/// What a decoder makes of a frame, which a source buffer is told once.
#[derive(Debug, Clone, Copy)]
pub(super) struct FrameShape {
    rate: u32,
    samples: usize,
}

impl FrameShape {
    /// What `decoder` makes of `frame`, or `None` where that is damaged.
    pub(super) fn of(decoder: &mut dyn AudioDecoder, frame: &[u8]) -> Option<Self> {
        let decoded = decoder.decode(frame);
        decoder.reset();
        let Pcm {
            rate,
            layout,
            samples,
        } = decoded?;
        let samples = samples.len() / speakers(layout)?.len();
        // What FLAC has a number for, which is anything these codecs do.
        let is_writable = (1..=0xFFFF).contains(&samples) && (1..1 << 20).contains(&rate);
        is_writable.then_some(Self { rate, samples })
    }
}

impl DecodedSound {
    /// Begin with `track`, whose frames are of this `shape`.
    pub(super) fn new(
        track: &ExtractorTrack,
        shape: FrameShape,
        decoder: Box<dyn AudioDecoder>,
    ) -> Self {
        Self {
            decoder,
            channels: if track.channels > 2 {
                Channels::Surround
            } else {
                Channels::Stereo
            },
            rate: shape.rate,
            frame_samples: shape.samples,
        }
    }

    pub(super) fn format(&self) -> MediaFormat {
        flac_format(
            self.channels.count() as u8,
            self.rate,
            self.frame_samples as u16,
        )
    }

    pub(super) fn reset(&mut self) {
        self.decoder.reset();
    }

    /// The FLAC frame for one of the file's. One that is damaged, or unlike the
    /// first, is silent: the frames after it still come when they should.
    pub(super) fn transcode(&mut self, frame: &[u8]) -> Vec<u8> {
        self.decoder
            .decode(frame)
            .and_then(|pcm| self.mix(&pcm))
            .map_or_else(|| self.silence(), |channels| flac_frame(&channels))
    }

    pub(super) fn silence(&self) -> Vec<u8> {
        flac_frame(&vec![vec![0; self.frame_samples]; self.channels.count()])
    }

    /// The samples of each channel that comes out.
    fn mix(&self, pcm: &Pcm) -> Option<Vec<Vec<i32>>> {
        let speakers = speakers(pcm.layout)?;
        let length = pcm.samples.len() / speakers.len();
        if pcm.rate != self.rate || length == 0 || length > self.frame_samples {
            return None;
        }
        let gains: Vec<_> = speakers
            .iter()
            .map(|&speaker| self.channels.gains(speaker, speakers.len() == 1))
            .collect();
        Some(
            (0..self.channels.count())
                .map(|channel| {
                    pcm.samples
                        .chunks_exact(speakers.len())
                        .map(|moment| {
                            let sum: f32 = moment
                                .iter()
                                .zip(&gains)
                                .map(|(sample, gains)| sample * gains[channel])
                                .sum();
                            // `as` saturates, and takes what is no number as 0.
                            i32::from((sum * 32768.0).round() as i16)
                        })
                        .collect()
                })
                .collect(),
        )
    }
}

/// The speakers a layout names, in order; `None` for one that has others, or
/// none.
fn speakers(layout: u32) -> Option<Vec<Speaker>> {
    use Speaker::*;
    let found: Vec<_> = [
        FrontLeft,
        FrontRight,
        FrontCentre,
        LowFrequency,
        BackLeft,
        BackRight,
        BackCentre,
        SideLeft,
        SideRight,
    ]
    .into_iter()
    .filter(|&speaker| layout & speaker as u32 != 0)
    .collect();
    (layout != 0 && found.len() == layout.count_ones() as usize).then_some(found)
}

/// Packs bits from the most significant down, faster than
/// [`super::bits::pack_bits`], which is for a header.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl BitWriter {
    /// Write the low `width` bits of `value`, at most 32.
    fn put(&mut self, value: u32, width: u32) {
        let kept = u64::from(value) & ((1 << width) - 1);
        self.held = self.held << width | kept;
        self.count += width;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.held >> self.count) as u8);
        }
    }

    /// Write `count` zeros and a one.
    fn put_unary(&mut self, mut count: u32) {
        while count >= 32 {
            self.put(0, 32);
            count -= 32;
        }
        self.put(1, count + 1);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.put(0, 8 - self.count);
        }
        self.bytes
    }
}

const SAMPLE_BITS: u32 = 16;

/// One FLAC frame (RFC 9639, 9) of these channels, each as long as the others.
fn flac_frame(channels: &[Vec<i32>]) -> Vec<u8> {
    let samples = channels.first().map_or(0, Vec::len);
    let mut header = BitWriter::default();
    header.put(0xFFF8, 16); // the sync code, and that blocks are of one size
    header.put(0b0111, 4); // the size follows, in sixteen bits
    header.put(0, 4); // the rate is the one the track states
    header.put(channels.len() as u32 - 1, 4); // each channel by itself
    header.put(0b100, 3); // sixteen bits to a sample
    header.put(0, 1);
    header.put(0, 8); // the frame's number: MP4 has the time
    header.put(samples as u32 - 1, 16);
    let checksum = crc8(&header.bytes);
    header.put(u32::from(checksum), 8);
    for channel in channels {
        put_subframe(&mut header, channel);
    }
    let mut frame = header.finish();
    let checksum = crc16(&frame);
    frame.extend(checksum.to_be_bytes());
    frame
}

/// Write one channel the shortest of three ways: as one value, as how far each
/// sample is from a fixed prediction, or as it is.
fn put_subframe(out: &mut BitWriter, samples: &[i32]) {
    const CONSTANT: u32 = 0b0000_0000;
    const VERBATIM: u32 = 0b0000_0010;
    const FIXED: u32 = 0b0001_0000;

    if samples.windows(2).all(|pair| pair[0] == pair[1]) {
        out.put(CONSTANT, 8);
        out.put(samples[0] as u32, SAMPLE_BITS);
        return;
    }
    let coded = (0..=4.min(samples.len() - 1))
        .map(|order| (order, residual(samples, order)))
        .map(|(order, residual)| (order, rice_parameter(&residual), residual))
        .min_by_key(|(order, (_, bits), _)| bits + *order as u64 * u64::from(SAMPLE_BITS))
        .filter(|(_, (_, bits), _)| *bits < samples.len() as u64 * u64::from(SAMPLE_BITS));
    let Some((order, (parameter, _), residual)) = coded else {
        out.put(VERBATIM, 8);
        for &sample in samples {
            out.put(sample as u32, SAMPLE_BITS);
        }
        return;
    };
    out.put(FIXED | (order as u32) << 1, 8);
    for &sample in &samples[..order] {
        out.put(sample as u32, SAMPLE_BITS);
    }
    out.put(0, 2 + 4); // four-bit parameters, and one of them
    out.put(parameter, 4);
    for value in residual {
        out.put_unary(value >> parameter);
        out.put(value, parameter);
    }
}

/// How far each sample is from what the `order` before it foretell, folded so
/// that small numbers of either sign are small.
fn residual(samples: &[i32], order: usize) -> Vec<u32> {
    let mut left = samples.to_vec();
    for _ in 0..order {
        left = left.windows(2).map(|pair| pair[1] - pair[0]).collect();
    }
    left.into_iter()
        .map(|value| (value << 1 ^ value >> 31) as u32)
        .collect()
}

/// The Rice parameter that writes these in the fewest bits, and how many.
fn rice_parameter(values: &[u32]) -> (u32, u64) {
    /// Fifteen says something else.
    const LARGEST: u32 = 14;
    (0..=LARGEST)
        .map(|parameter| {
            let unary: u64 = values.iter().map(|&v| u64::from(v >> parameter)).sum();
            (
                parameter,
                unary + values.len() as u64 * u64::from(parameter + 1),
            )
        })
        .min_by_key(|&(_, bits)| bits)
        .unwrap_or_default()
}

/// The checksum of a FLAC frame's header: polynomial 0x07, from zero.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ byte, |crc, _| {
            crc << 1 ^ if crc & 0x80 == 0 { 0 } else { 0x07 }
        })
    })
}

#[cfg(test)]
mod tests;
