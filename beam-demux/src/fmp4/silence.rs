//! Frames of silence, to cover a hole in a track's sound.
//!
//! A decoder gives back as much sound as a frame holds, whatever duration the
//! container states for it, so a hole has to be filled with frames one after
//! another. Most codecs have a silent frame that is a few fixed bits. AC-3 and
//! E-AC-3 do not, and repeat the track's own first frame, which in a film is
//! nearly always silent.

use super::bits::{BitReader, pack_bits};
use super::timing::TIMESCALE;
use crate::codec::AudioCodec;
use crate::mkv::ExtractorTrack;

/// The shortest a frame is believed to be, a millisecond. No codec here has
/// frames so short at a rate sound is recorded at, but a damaged file can state
/// a rate that makes them last no time at all, and no number of those covers a
/// hole.
const SHORTEST_FRAME_TICKS: u64 = TIMESCALE as u64 / 1000;

/// What covers a hole in one audio track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Silence {
    /// One encoded frame.
    pub(super) frame: Vec<u8>,
    /// How many samples it decodes to, and how many there are in a second.
    samples: u64,
    rate: u64,
}

impl Silence {
    /// Silence for `track`, whose first frame is `first_frame` where one was
    /// found.
    pub(super) fn of(track: &ExtractorTrack, first_frame: Option<&[u8]>) -> Option<Self> {
        const AAC_SAMPLES: u64 = 1024;
        const AC3_SAMPLES: u64 = 1536;

        let private = track.codec_private.as_slice();
        let track_rate = u64::from(track.sample_rate);
        let silent = match track.audio_codec? {
            AudioCodec::Aac => aac(private),
            AudioCodec::Opus => opus(private),
            AudioCodec::Mp3 => first_frame.and_then(|frame| mp3(frame, track_rate)),
            AudioCodec::Flac => first_frame.and_then(|frame| flac(frame, private, track_rate)),
            AudioCodec::Ac3 => first_frame.map(|frame| (frame.to_vec(), AC3_SAMPLES, track_rate)),
            AudioCodec::Eac3 => first_frame
                .and_then(eac3_samples)
                .zip(first_frame)
                .map(|(samples, frame)| (frame.to_vec(), samples, track_rate)),
            _ => None,
        };
        let (frame, samples, rate) =
            silent.or_else(|| Some((first_frame?.to_vec(), AAC_SAMPLES, track_rate)))?;
        let silence = Self {
            frame,
            samples,
            rate,
        };
        (rate > 0 && silence.ticks(1) >= SHORTEST_FRAME_TICKS).then_some(silence)
    }

    /// More frames than a hole of `ticks` can take.
    pub(super) fn most_frames(ticks: u64) -> u64 {
        ticks / SHORTEST_FRAME_TICKS + 1
    }

    /// How long `count` frames last. Counted together, since one frame is
    /// seldom a whole number of ticks.
    pub(super) fn ticks(&self, count: u64) -> u64 {
        let ticks = u128::from(count) * u128::from(self.samples) * u128::from(TIMESCALE);
        u64::try_from(ticks / u128::from(self.rate)).unwrap_or(u64::MAX)
    }
}

/// A `raw_data_block` whose every channel has no spectral bands (ISO/IEC
/// 14496-3, 4.4.2), for the layout an `AudioSpecificConfig` names.
fn aac(config: &[u8]) -> Option<(Vec<u8>, u64, u64)> {
    const RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    const EXPLICIT_RATE: u32 = 15;
    const SINGLE: u32 = 0;
    const PAIR: u32 = 1;
    const LOW_FREQUENCY: u32 = 3;
    const END: u32 = 7;

    let mut bits = BitReader::new(config);
    // Low complexity, alone or as the core of HE-AAC and HE-AAC v2, for which
    // the rate that follows is the core's.
    if !matches!(bits.read(5)?, 2 | 5 | 29) {
        return None;
    }
    let rate = match bits.read(4)? {
        EXPLICIT_RATE => bits.read(24)?,
        index => *RATES.get(index as usize)?,
    };
    let elements: &[u32] = match bits.read(4)? {
        1 => &[SINGLE],
        2 => &[PAIR],
        3 => &[SINGLE, PAIR],
        4 => &[SINGLE, PAIR, SINGLE],
        5 => &[SINGLE, PAIR, PAIR],
        6 => &[SINGLE, PAIR, PAIR, LOW_FREQUENCY],
        7 => &[SINGLE, PAIR, PAIR, PAIR, LOW_FREQUENCY],
        _ => return None,
    };

    // A long window with no bands: `ics_info`, eleven bits, all zero.
    const WINDOW: (u32, usize) = (0, 11);
    // No pulses, no noise shaping, no gain control.
    const NO_TOOLS: (u32, usize) = (0, 3);
    const GAIN: (u32, usize) = (0, 8);
    let mut fields = Vec::new();
    let mut tags = [0; 4];
    for &element in elements {
        fields.extend([(element, 3), (tags[element as usize], 4)]);
        tags[element as usize] += 1;
        if element == PAIR {
            // One window for both, and no mid/side coding.
            fields.extend([(1, 1), WINDOW, (0, 2), GAIN, NO_TOOLS, GAIN, NO_TOOLS]);
        } else {
            fields.extend([GAIN, WINDOW, NO_TOOLS]);
        }
    }
    fields.push((END, 3));
    Some((pack_bits(&fields), 1024, u64::from(rate)))
}

/// One silent twenty-millisecond packet in every stream (RFC 6716, and its
/// appendix B for how several are joined).
fn opus(head: &[u8]) -> Option<(Vec<u8>, u64, u64)> {
    const MONO: u8 = 0xF8;
    const STEREO: u8 = 0xFC;
    const SILENT: [u8; 2] = [0xFF, 0xFE];

    let fields = head.strip_prefix(b"OpusHead")?;
    let channels = *fields.get(1)?;
    let (streams, coupled) = match *fields.get(10)? {
        0 => (1, u8::from(channels == 2)),
        _ => (*fields.get(11)?, *fields.get(12)?),
    };
    let mut frame = Vec::new();
    for stream in 1..=streams {
        frame.push(if stream <= coupled { STEREO } else { MONO });
        if stream < streams {
            frame.push(SILENT.len() as u8); // all but the last say their length
        }
        frame.extend(SILENT);
    }
    (streams > 0).then_some((frame, 960, 48_000))
}

/// The track's own frame header over empty granules.
fn mp3(first_frame: &[u8], rate: u64) -> Option<(Vec<u8>, u64, u64)> {
    let &[sync, second, third, fourth] = first_frame.first_chunk::<4>()?;
    let is_layer_three = second & 0xE6 == 0xE2;
    if sync != 0xFF || !is_layer_three {
        return None;
    }
    const NO_CHECKSUM: u8 = 1;
    const IS_MPEG_1: u8 = 0x18;
    let mut frame = vec![0; first_frame.len()];
    frame[..4].copy_from_slice(&[0xFF, second | NO_CHECKSUM, third, fourth]);
    let samples = if second & IS_MPEG_1 == IS_MPEG_1 {
        1152
    } else {
        576
    };
    Some((frame, samples, rate))
}

/// The track's own frame header over channels that are a constant zero (RFC
/// 9639, section 9).
fn flac(first_frame: &[u8], private: &[u8], rate: u64) -> Option<(Vec<u8>, u64, u64)> {
    let &[sync, second, sizes, layout] = first_frame.first_chunk::<4>()?;
    if sync != 0xFF || second & 0xFC != 0xF8 {
        return None;
    }
    let (block_code, rate_code) = (sizes >> 4, sizes & 0x0F);
    let coded_number = match first_frame.get(4)?.leading_ones() {
        0 => 1,
        length => length as usize,
    };
    let after_number = 4 + coded_number;
    let stated = |bytes: usize| -> Option<u64> {
        let field = first_frame.get(after_number..after_number + bytes)?;
        Some(
            field
                .iter()
                .fold(0, |value, &byte| value << 8 | u64::from(byte))
                + 1,
        )
    };
    let (block_bytes, samples) = match block_code {
        0 => return None,
        1 => (0, 192),
        2..=5 => (0, 576 << (block_code - 2)),
        6 => (1, stated(1)?),
        7 => (2, stated(2)?),
        _ => (0, 256 << (block_code - 8)),
    };
    let rate_bytes = match rate_code {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    let bits_per_sample = match layout >> 1 & 0x07 {
        0 => {
            // As `STREAMINFO` says, past "fLaC", a block header, the sizes,
            // the rate and the channels.
            let mut bits = BitReader::new(private.get(4 + 4 + 10..)?);
            bits.read(20 + 3)?;
            bits.read(5)? as usize + 1
        }
        code => *[8, 12, 0, 16, 20, 24, 32].get(usize::from(code) - 1)?,
    };
    // Eight bits say "constant", and one value of that many bits follows. The
    // difference channel of a stereo pair has one bit more.
    let body_bits = match layout >> 4 {
        channels @ 0..=7 => (usize::from(channels) + 1) * (8 + bits_per_sample),
        8..=10 => 2 * (8 + bits_per_sample) + 1,
        _ => return None,
    };
    // The header ends in a checksum of itself, which still holds.
    let header = first_frame.get(..after_number + block_bytes + rate_bytes + 1)?;
    let mut frame = header.to_vec();
    frame.resize(header.len() + body_bits.div_ceil(8), 0);
    let checksum = crc16(&frame);
    frame.extend(checksum.to_be_bytes());
    Some((frame, samples, rate))
}

/// The checksum a FLAC frame ends in: polynomial 0x8005, from zero.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte) << 8, |crc, _| {
            let shifted = crc << 1;
            if crc & 0x8000 == 0 {
                shifted
            } else {
                shifted ^ 0x8005
            }
        })
    })
}

/// How many samples an E-AC-3 frame holds: its count of blocks, of 256 each.
fn eac3_samples(frame: &[u8]) -> Option<u64> {
    const REDUCED_RATE: u8 = 3;
    let fifth = *frame.get(4)?;
    let blocks = match (fifth >> 6, fifth >> 4 & 3) {
        (REDUCED_RATE, _) | (_, 3) => 6,
        (_, code) => u64::from(code) + 1,
    };
    Some(blocks * 256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_media::{H264_AC3_EAC3_FLAC, remuxer};

    /// The first frame of a fixture's track, with what the container says.
    fn track(number: u64) -> (ExtractorTrack, Vec<u8>) {
        use crate::byte_source::InMemoryByteSource;
        use crate::mkv::MatroskaExtractor;
        let source = std::sync::Arc::new(InMemoryByteSource::new(H264_AC3_EAC3_FLAC.to_vec()));
        let extractor = MatroskaExtractor::open(source).expect("opens");
        extractor.select_tracks(vec![number]);
        let frame = extractor.next_sample().expect("reads").expect("a frame");
        let tracks = remuxer(H264_AC3_EAC3_FLAC).tracks().to_vec();
        let found = tracks.into_iter().find(|it| it.track.number == number);
        (found.expect("the track").track, frame.data)
    }

    /// The file's own frame says what a right checksum is.
    #[test]
    fn a_silent_flac_frame_is_the_tracks_own_with_a_sound_checksum() {
        let (track, first) = track(4);
        let (body, checksum) = first.split_at(first.len() - 2);
        assert_eq!(crc16(body).to_be_bytes(), checksum);

        let silence = Silence::of(&track, Some(&first)).expect("silence");
        assert_eq!(silence.frame[..5], first[..5]);
        assert!(silence.frame.len() < 32);
        assert_eq!(crc16(&silence.frame), 0, "a frame and its checksum cancel");
    }

    #[test]
    fn dolby_tracks_repeat_their_first_frame() {
        for number in [2, 3] {
            let (track, first) = track(number);
            let silence = Silence::of(&track, Some(&first)).expect("silence");
            assert_eq!(silence.frame, first);
            assert_eq!(Silence::of(&track, None), None);
        }
    }

    /// A hole would otherwise be filled with frames until memory ran out.
    #[test]
    fn a_rate_that_leaves_a_frame_no_length_gives_no_silence() {
        let (mut track, first) = track(2);
        for rate in [0, 200_000_000, u32::MAX] {
            track.sample_rate = rate;
            assert_eq!(Silence::of(&track, Some(&first)), None, "at {rate} Hz");
        }
        track.sample_rate = 192_000;
        assert!(Silence::of(&track, Some(&first)).is_some());
    }

    #[test]
    fn frames_that_are_no_whole_number_of_ticks_do_not_drift() {
        let silence = Silence {
            frame: Vec::new(),
            samples: 1024,
            rate: 44_100,
        };
        // An hour of them, to the frame.
        let count = 44_100 * 3600 / 1024;
        let error = u64::from(TIMESCALE) * 3600 - silence.ticks(count);
        assert!(error < silence.ticks(1), "{error} ticks out");
    }
}
