use super::super::bits::BitReader;
use super::*;
use crate::error::ExtractorError;
use crate::fmp4::{DECODED_FRAMES, Output, Remuxer, TrackOutput};
use crate::test_media::{H264_AC3_EAC3_FLAC, TrackSpec, block, matroska, remuxer};
use proptest::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Read a frame back as a decoder does, from the format's description alone.
fn read_frame(frame: &[u8]) -> Vec<Vec<i32>> {
    fn signed(bits: &mut BitReader) -> i32 {
        i32::from(bits.read(16).unwrap() as u16 as i16)
    }
    assert_eq!(crc16(frame), 0, "a frame and its checksum cancel");
    assert_eq!(crc8(&frame[..8]), 0, "as a header and its do");
    assert_eq!(frame[..2], [0xFF, 0xF8]);
    let mut bits = BitReader::new(frame);
    bits.read(24).unwrap();
    let channels = (frame[3] >> 4) + 1;
    bits.read(16).unwrap();
    let samples = bits.read(16).unwrap() as usize + 1;
    bits.read(8).unwrap();
    (0..channels)
        .map(|_| match bits.read(8).unwrap() >> 1 {
            0 => vec![signed(&mut bits); samples],
            1 => (0..samples).map(|_| signed(&mut bits)).collect(),
            fixed => {
                let order = (fixed - 8) as usize;
                let mut out: Vec<i32> = (0..order).map(|_| signed(&mut bits)).collect();
                assert_eq!(bits.read(6), Some(0));
                let parameter = bits.read(4).unwrap() as usize;
                while out.len() < samples {
                    let mut high = 0;
                    while !bits.flag().unwrap() {
                        high += 1;
                    }
                    let folded = high << parameter | bits.read(parameter).unwrap();
                    let error = (folded >> 1) as i32 ^ -((folded & 1) as i32);
                    let before = |back: usize| out[out.len() - back];
                    out.push(
                        error
                            + match order {
                                0 => 0,
                                1 => before(1),
                                2 => 2 * before(1) - before(2),
                                3 => 3 * before(1) - 3 * before(2) + before(3),
                                _ => 4 * before(1) - 6 * before(2) + 4 * before(3) - before(4),
                            },
                    );
                }
                out
            }
        })
        .collect()
}

proptest! {
    #[test]
    fn a_flac_frame_reads_back_as_what_was_written(
        channels in prop::collection::vec(any::<i16>(), 1..200),
        count in 1_usize..=8,
    ) {
        let channels: Vec<Vec<i32>> = (0..count)
            .map(|shift| channels.iter().map(|&it| i32::from(it) >> shift).collect())
            .collect();
        prop_assert_eq!(read_frame(&flac_frame(&channels)), channels);
    }
}

#[test]
fn a_tone_and_silence_take_less_room_than_their_samples() {
    let tone: Vec<i32> = (0..1536)
        .map(|at| ((at as f32 * 0.0576).sin() * 8000.0) as i32)
        .collect();
    let frame = flac_frame(&[tone.clone(), vec![0; 1536]]);
    assert_eq!(read_frame(&frame), [tone, vec![0; 1536]]);
    assert!(frame.len() < 1536, "{} bytes", frame.len());
}

/// Gives back what is queued for it, whatever it is asked to decode.
#[derive(Debug)]
struct Scripted {
    first: Pcm,
    then: Vec<Option<Pcm>>,
    is_first: bool,
}

impl AudioDecoder for Scripted {
    fn decode(&mut self, _: &[u8]) -> Option<Pcm> {
        if std::mem::take(&mut self.is_first) {
            return Some(self.first.clone());
        }
        self.then.remove(0)
    }
    fn reset(&mut self) {}
}

fn pcm(layout: u32, moment: &[f32]) -> Pcm {
    Pcm {
        rate: 48_000,
        layout,
        samples: moment.repeat(512),
    }
}

/// What each channel holds of sound decoded for a track of `channels`.
fn heard(channels: u16, sound: Pcm) -> Vec<f32> {
    let mut track = remuxer(H264_AC3_EAC3_FLAC).tracks()[1].track.clone();
    track.channels = channels;
    let decoder = Scripted {
        first: pcm(0x3, &[0.0, 0.0]),
        then: vec![Some(sound)],
        is_first: true,
    };
    let mut decoder: Box<dyn AudioDecoder> = Box::new(decoder);
    let shape = FrameShape::of(decoder.as_mut(), &[]).expect("decodes");
    let mut decoded = DecodedSound::new(&track, shape, decoder);
    let channels = read_frame(&decoded.transcode(&[]));
    let first = |channel: &Vec<i32>| (channel[0] as f32 / 32.768).round() / 1000.0;
    channels.iter().map(first).collect()
}

/// The layouts are FFmpeg's for AC-3 and DTS, whose surrounds are at the sides.
#[test]
fn every_channel_is_heard_where_it_belongs() {
    let surround = pcm(0x60F, &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
    assert_eq!(heard(6, surround), [0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
    // A film's logo in stereo, before its surround.
    let stereo = pcm(0x3, &[0.1, 0.2]);
    assert_eq!(heard(6, stereo.clone()), [0.1, 0.2, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(heard(2, stereo), [0.1, 0.2]);
    assert_eq!(heard(1, pcm(0x4, &[0.5])), [0.5, 0.5]);
    let back = pcm(0x107, &[0.0, 0.0, 0.0, 0.5]);
    assert_eq!(heard(4, back), [0.0, 0.0, 0.0, 0.0, 0.354, 0.354]);
    let loud = pcm(0x7, &[1.0, -1.0, 1.0]);
    assert_eq!(heard(2, loud), [1.0, -0.293]);
}

#[test]
fn sound_that_cannot_be_used_is_silent_and_keeps_its_length() {
    let other_rate = Pcm {
        rate: 44_100,
        ..pcm(0x3, &[0.5, 0.5])
    };
    let too_long = Pcm {
        samples: vec![0.5; 2 * 513],
        ..pcm(0x3, &[])
    };
    for bad in [
        other_rate,
        too_long,
        pcm(0, &[0.5]),
        pcm(0x8000_0003, &[0.5; 3]),
    ] {
        assert_eq!(heard(2, bad), [0.0, 0.0]);
    }
}

fn drain(remuxer: &mut Remuxer) -> Vec<Output> {
    std::iter::from_fn(|| match remuxer.next_output().expect("reads") {
        Output::End => None,
        output => Some(output),
    })
    .collect()
}

/// A film with sound no browser takes, from its container to the page.
#[test]
fn dts_comes_out_as_flac_with_its_holes_filled() {
    const CORE: &[u8] = &[0x7F, 0xFE, 0x80, 0x01, 0xFC];
    let mut dts = TrackSpec::aac(2);
    dts.codec_id = "A_DTS";
    dts.private = Vec::new();
    let mut blocks: Vec<_> = (0..8)
        .map(|at| block(1, at * 500, true, b"picture"))
        .collect();
    blocks.extend((0..20).map(|at| block(2, 1000 + at * 10, true, CORE)));
    blocks.sort_by_key(|block| block.at_ms);
    let mut remuxer = remuxer(&matroska(Some(4000), &[TrackSpec::h264(1), dts], &blocks));
    let sound = &remuxer.tracks()[1];
    assert!(sound.is_decodable);
    assert!(matches!(sound.output, TrackOutput::Unplayable(_)));

    let tone = pcm(0x3, &[0.25, -0.25]);
    let decoder = Scripted {
        first: tone.clone(),
        then: vec![Some(tone); 20],
        is_first: true,
    };
    remuxer
        .select_decoded(1, 2, Box::new(decoder))
        .expect("selects");
    let init = remuxer.init_segment(2).expect("a description");
    assert!(init.windows(4).any(|window| window == b"dfLa"));
    remuxer.seek(0.0).expect("seeks");
    let outputs = drain(&mut remuxer);
    let sound: Vec<_> = outputs
        .iter()
        .filter_map(|output| match output {
            Output::Segment {
                track: 2,
                keyframes,
                ..
            } => Some(keyframes),
            _ => None,
        })
        .flatten()
        .collect();
    // From the start, though the file's own begins a second in.
    assert_eq!(*sound[0], 0.0);
    assert!(*sound[sound.len() - 1] > 3.4, "{sound:?}");
    assert!(
        sound.windows(2).all(|pair| pair[1] - pair[0] < 0.03),
        "{sound:?}"
    );
}

/// Decodes every frame but those that end in a zero, and counts them all.
#[derive(Debug)]
struct Choosy(Arc<AtomicUsize>);

impl AudioDecoder for Choosy {
    fn decode(&mut self, frame: &[u8]) -> Option<Pcm> {
        self.0.fetch_add(1, Ordering::Relaxed);
        (frame.last() != Some(&0)).then(|| pcm(0x3, &[0.25, -0.25]))
    }
    fn reset(&mut self) {}
}

/// A film of `count` frames of DTS, the first `damaged` of which do not decode.
fn damaged_film(damaged: u64, count: u64) -> Remuxer {
    let mut dts = TrackSpec::aac(2);
    dts.codec_id = "A_DTS";
    dts.private = Vec::new();
    let mut blocks = vec![block(1, 0, true, b"picture")];
    blocks.extend((0..count).map(|at| {
        let frame = [0x7F, 0xFE, 0x80, 0x01, u8::from(at >= damaged)];
        block(2, at * 10, true, &frame)
    }));
    remuxer(&matroska(Some(4000), &[TrackSpec::h264(1), dts], &blocks))
}

#[test]
fn a_damaged_first_frame_does_not_cost_a_film_its_sound() {
    let mut remuxer = damaged_film(3, 20);
    let tried = Arc::new(AtomicUsize::new(0));
    let select = |remuxer: &mut Remuxer| {
        let decoder = Box::new(Choosy(Arc::clone(&tried)));
        remuxer.select_decoded(1, 2, decoder).expect("selects");
        tried.swap(0, Ordering::Relaxed)
    };
    assert!(select(&mut remuxer) > 1);
    assert_eq!(select(&mut remuxer), 1, "the one that decodes is kept");
    // Nothing is lost by having looked ahead.
    remuxer.seek(0.0).expect("seeks");
    let outputs = drain(&mut remuxer);
    let starts_with = |number: u64| {
        outputs.iter().find_map(|output| match output {
            Output::Segment {
                track, keyframes, ..
            } if *track == number => keyframes.first().copied(),
            _ => None,
        })
    };
    assert_eq!(starts_with(1), Some(0.0));
    assert_eq!(starts_with(2), Some(0.0));
}

#[test]
fn a_track_that_never_decodes_is_given_up_after_a_few_seconds() {
    let tried = Arc::new(AtomicUsize::new(0));
    let decoder = Box::new(Choosy(Arc::clone(&tried)));
    let count = 2 * DECODED_FRAMES as u64;
    let selected = damaged_film(count, count).select_decoded(1, 2, decoder);
    assert!(matches!(selected, Err(ExtractorError::Unsupported { .. })));
    assert_eq!(tried.load(Ordering::Relaxed), 1 + DECODED_FRAMES);
}

#[test]
fn only_ac3_and_the_core_of_dts_are_decoded() {
    let file = remuxer(H264_AC3_EAC3_FLAC);
    let decodable: Vec<_> = file.tracks().iter().map(|it| it.is_decodable).collect();
    assert_eq!(decodable, [false, true, false, false]);

    let mut track = file.tracks()[1].track.clone();
    let is_decodable = |track: &ExtractorTrack, frame: &[u8]| is_decodable(track, Some(frame));
    // E-AC-3 a muxer called AC-3.
    assert!(!is_decodable(&track, &[0x0B, 0x77, 0, 0, 0, 16 << 3]));
    track.audio_codec = Some(AudioCodec::Dts);
    assert!(is_decodable(&track, &[0x7F, 0xFE, 0x80, 0x01]));
    // DTS Express and lossless without a core begin with an extension.
    assert!(!is_decodable(&track, &[0x64, 0x58, 0x20, 0x25]));
    track.audio_codec = Some(AudioCodec::TrueHd);
    assert!(!is_decodable(&track, &[0x7F, 0xFE, 0x80, 0x01]));
}
