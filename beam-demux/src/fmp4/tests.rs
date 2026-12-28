use super::*;
use crate::byte_source::InMemoryByteSource;
use crate::test_media::{
    Block, H264_AAC, H264_BFRAMES, H264_BFRAMES_PACKETS, H264_GOP3, H264_SRT, TrackSpec, VP9_OPUS,
    attachments, block, compression, indexed_matroska, matroska, remuxer, subtitles, with_element,
};
use proptest::prelude::*;

/// What a media segment says of one sample.
#[derive(Debug, Clone, PartialEq)]
struct Written {
    decoded_at: u64,
    presented_at: u64,
    duration: u64,
    is_keyframe: bool,
    data: Vec<u8>,
}

/// The boxes directly inside `bytes`.
fn boxes(mut bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        found.push((bytes[4..8].try_into().unwrap(), &bytes[8..size]));
        bytes = &bytes[size..];
    }
    found
}

fn child<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
    let found = boxes(bytes).into_iter().find(|(name, _)| name == kind);
    found
        .unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(kind)))
        .1
}

/// Read a segment back as a player does, from its boxes alone.
fn read_segment(segment: &[u8]) -> Vec<Written> {
    let traf = child(child(segment, b"moof"), b"traf");
    let mut decoded_at = u64::from_be_bytes(child(traf, b"tfdt")[4..12].try_into().unwrap());
    let run = child(traf, b"trun");
    let word = |at: usize| u32::from_be_bytes(run[at..at + 4].try_into().unwrap());
    let mut data = &segment[word(8) as usize..];
    let mut samples = Vec::new();
    for index in 0..word(4) as usize {
        let entry = 12 + index * 16;
        let offset = word(entry + 12) as i32;
        let (sample, rest) = data.split_at(word(entry + 4) as usize);
        data = rest;
        samples.push(Written {
            decoded_at,
            presented_at: decoded_at.checked_add_signed(i64::from(offset)).unwrap(),
            duration: u64::from(word(entry)),
            is_keyframe: word(entry + 8) & 0x0001_0000 == 0,
            data: sample.to_vec(),
        });
        decoded_at += u64::from(word(entry));
    }
    assert!(data.is_empty(), "bytes belong to no sample");
    samples
}

/// Everything read up to the end of the file.
fn drain(remuxer: &mut Remuxer) -> Vec<Output> {
    std::iter::from_fn(|| match remuxer.next_output().expect("reads") {
        Output::End => None,
        output => Some(output),
    })
    .collect()
}

fn samples_of(outputs: &[Output], number: u64) -> Vec<Written> {
    outputs
        .iter()
        .filter_map(|output| match output {
            Output::Segment { track, bytes, .. } if *track == number => Some(read_segment(bytes)),
            _ => None,
        })
        .flatten()
        .collect()
}

fn millis(ticks: u64) -> u64 {
    ticks / u64::from(TIMESCALE / 1000)
}

/// The issue's own acceptance: each packet of a file with B-frames is shown
/// when FFprobe says it is, and decode times never run backwards.
#[test]
fn a_file_with_reordered_frames_keeps_the_times_ffprobe_reads() {
    let expected: Vec<(u64, bool)> = H264_BFRAMES_PACKETS
        .lines()
        .map(|line| {
            let (time, flags) = line.split_once(',').expect("two columns");
            let time: f64 = time.parse().expect("a time");
            ((time * 1000.0).round() as u64, flags.starts_with('K'))
        })
        .collect();
    assert!(expected.windows(2).any(|pair| pair[1].0 < pair[0].0));

    let mut remuxer = remuxer(H264_BFRAMES);
    remuxer.select(&[1, 2]);
    let video = samples_of(&drain(&mut remuxer), 1);

    let written: Vec<(u64, bool)> = video
        .iter()
        .map(|sample| (millis(sample.presented_at), sample.is_keyframe))
        .collect();
    assert_eq!(written, expected);
    assert!(
        video
            .windows(2)
            .all(|pair| pair[0].decoded_at < pair[1].decoded_at)
    );
}

/// Repackaging is not re-encoding: every byte of every sample is the file's.
#[test]
fn every_sample_comes_through_unchanged() {
    for file in [H264_AAC, VP9_OPUS, H264_BFRAMES] {
        let extractor =
            MatroskaExtractor::open(Arc::new(InMemoryByteSource::new(file.to_vec()))).unwrap();
        let mut stored: HashMap<u64, Vec<Vec<u8>>> = HashMap::new();
        while let Some(sample) = extractor.next_sample().unwrap() {
            stored.entry(sample.track).or_default().push(sample.data);
        }

        let mut remuxer = remuxer(file);
        remuxer.select(&[1, 2]);
        let outputs = drain(&mut remuxer);
        for (track, samples) in stored {
            let written: Vec<Vec<u8>> = samples_of(&outputs, track)
                .into_iter()
                .map(|sample| sample.data)
                .collect();
            assert_eq!(written, samples, "track {track}");
        }
    }
}

#[test]
fn an_initialisation_segment_describes_its_one_track() {
    let remuxer = remuxer(H264_AAC);
    for (track, handler, entry) in [(1, b"vide", b"avc1"), (2, b"soun", b"mp4a")] {
        let init = remuxer.init_segment(track).expect("a media track");
        let media = child(child(child(&init, b"moov"), b"trak"), b"mdia");
        assert_eq!(&child(media, b"hdlr")[8..12], handler);
        let table = child(child(media, b"minf"), b"stbl");
        assert_eq!(&child(table, b"stsd")[12..16], entry);
    }
    assert_eq!(remuxer.init_segment(9), None);
}

#[test]
fn a_seek_reads_on_from_the_keyframe_before_it() {
    let mut remuxer = remuxer(H264_GOP3);
    remuxer.select(&[1]);
    // Keyframes at 0, 0.2 and 0.4 seconds.
    let landed = remuxer.seek(0.35).expect("seeks");
    let outputs = drain(&mut remuxer);
    let first = &samples_of(&outputs, 1)[0];

    assert_eq!(millis(first.presented_at), 200);
    assert!((landed - 0.2).abs() < 1e-9);
    assert!(first.is_keyframe);
    let keyframes: Vec<f64> = outputs
        .iter()
        .flat_map(|output| match output {
            Output::Segment { keyframes, .. } => keyframes.clone(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(keyframes, [0.2, 0.4]);

    // And back, over what has been read.
    assert_eq!(remuxer.seek(0.0).expect("seeks"), 0.0);
    assert_eq!(samples_of(&drain(&mut remuxer), 1).len(), 9);
}

/// Frames shown before the keyframe reading began on refer to frames that were
/// never read, and show as garbage.
#[test]
fn frames_that_lead_a_keyframe_are_dropped_when_reading_begins_there() {
    let file = matroska(
        Some(300),
        &[TrackSpec::h264(1)],
        &[
            block(1, 0, true, b"key"),
            block(1, 100, false, b"p"),
            block(1, 200, true, b"open"),
            block(1, 150, false, b"leading"),
            block(1, 250, false, b"after"),
        ],
    );
    let mut remuxer = remuxer(&file);
    remuxer.select(&[1]);
    assert_eq!(samples_of(&drain(&mut remuxer), 1).len(), 5);

    remuxer.seek(0.22).expect("seeks");
    let data: Vec<Vec<u8>> = samples_of(&drain(&mut remuxer), 1)
        .into_iter()
        .map(|sample| sample.data)
        .collect();
    assert_eq!(data, [b"open".to_vec(), b"after".to_vec()]);
}

#[test]
fn text_subtitles_come_out_beside_the_tracks_selected() {
    let mut remuxer = remuxer(H264_SRT);
    let text = remuxer
        .tracks()
        .iter()
        .find(|track| track.output == TrackOutput::Text(SubtitleFormat::SubRip))
        .expect("the SubRip track")
        .track
        .number;
    remuxer.select(&[1]);

    let captions: Vec<Output> = drain(&mut remuxer)
        .into_iter()
        .filter(|output| matches!(output, Output::Caption { .. }))
        .collect();
    assert_eq!(
        captions,
        [Output::Caption {
            track: text,
            is_deflated: false,
            data: b"Hello".to_vec(),
            start: 0.0,
            end: Some(0.5),
        }]
    );
}

fn frames(track: u8, every_ms: u64, times: std::ops::Range<u64>) -> Vec<Block> {
    times
        .map(|index| block(track, index * every_ms, true, b"frame"))
        .collect()
}

/// By time, as a muxer interleaves them.
fn interleave(mut blocks: Vec<Block>) -> Vec<Block> {
    blocks.sort_by_key(|block| block.at_ms);
    blocks
}

/// Whether a decoder has sound for every moment of `samples` from `from_ms` to
/// `to_ms`. An AAC frame decodes to 1024 samples however long it is said to
/// last, so one made to last longer leaves a player waiting; it may only be
/// late by less than another frame.
fn is_heard(samples: &[Written], from_ms: u64, to_ms: u64) -> bool {
    const FRAME_TICKS: u64 = 1024 * TIMESCALE as u64 / 48_000;
    let ends = |sample: &Written| sample.presented_at + sample.duration;
    millis(samples[0].presented_at) <= from_ms
        && samples.windows(2).all(|pair| {
            ends(&pair[0]) == pair[1].presented_at && pair[0].duration < 2 * FRAME_TICKS
        })
        && millis(ends(&samples[samples.len() - 1])) + 2 * millis(FRAME_TICKS) >= to_ms
}

/// A film of `film_ms` with two pictures a second, and sound at these times.
fn film(film_ms: u64, sound_ms: &[(u64, u64)]) -> Remuxer {
    let mut blocks = frames(1, 500, 0..film_ms / 500);
    for (from, to) in sound_ms {
        blocks.extend(frames(2, 20, from / 20..to / 20));
    }
    let tracks = [TrackSpec::h264(1), TrackSpec::aac(2)];
    let mut remuxer = remuxer(&matroska(
        Some(film_ms as u32),
        &tracks,
        &interleave(blocks),
    ));
    remuxer.select(&[1, 2]);
    remuxer.seek(0.0).expect("seeks");
    remuxer
}

fn from_file(samples: &[Written]) -> usize {
    samples
        .iter()
        .filter(|sample| sample.data == b"frame")
        .count()
}

/// A browser plays only where both source buffers have something, so sound
/// that stops before the picture would stop the picture too.
#[test]
fn sound_that_ends_early_is_followed_by_silence() {
    let mut remuxer = film(60_000, &[(0, 10_000)]);

    // As the picture goes on, not at the end of the file: by then playback
    // would have stalled.
    let mut outputs = Vec::new();
    while samples_of(&outputs, 1).len() < 60 {
        outputs.push(remuxer.next_output().expect("reads"));
    }
    assert!(is_heard(&samples_of(&outputs, 2), 0, 22_000));
    outputs.extend(drain(&mut remuxer));
    let sound = samples_of(&outputs, 2);
    assert!(is_heard(&sound, 0, 59_500));
    assert_eq!(from_file(&sound), 500);

    // Reading may also begin where there is no more sound.
    remuxer.seek(30.0).expect("seeks");
    let sound = samples_of(&drain(&mut remuxer), 2);
    assert!(is_heard(&sound, 30_000, 59_500));
    assert_eq!(from_file(&sound), 0);
}

#[test]
fn sound_that_starts_late_does_not_hold_the_picture_back() {
    for starts in [100, 2_000, 9_000] {
        let sound = samples_of(&drain(&mut film(12_000, &[(starts, 12_000)])), 2);
        assert!(is_heard(&sound, 0, 12_000), "from {starts}");
        assert_eq!(from_file(&sound) as u64, (12_000 - starts) / 20);
    }
}

#[test]
fn sound_that_comes_back_after_a_hole_keeps_its_time() {
    let sound = samples_of(
        &drain(&mut film(30_000, &[(0, 2_000), (20_000, 30_000)])),
        2,
    );
    assert!(is_heard(&sound, 0, 30_000));
    assert_eq!(from_file(&sound), 600);
    let returns = sound
        .iter()
        .skip(100)
        .find(|sample| sample.data == b"frame")
        .expect("sound after the hole");
    assert_eq!(millis(returns.presented_at), 20_000);
}

/// The last picture is shown for as long as the sound goes on.
#[test]
fn a_picture_that_ends_early_is_held() {
    let blocks = interleave([frames(1, 500, 0..4), frames(2, 20, 0..1000)].concat());
    let tracks = [TrackSpec::h264(1), TrackSpec::aac(2)];
    let mut remuxer = remuxer(&matroska(Some(20_000), &tracks, &blocks));
    remuxer.select(&[1, 2]);
    let pictures = samples_of(&drain(&mut remuxer), 1);
    let last = &pictures[3];
    assert_eq!(pictures.len(), 4);
    assert_eq!(millis(last.presented_at + last.duration), 20_000);
}

#[test]
fn stripped_headers_are_put_back_and_other_encodings_refused() {
    const HEADER_STRIPPING: u64 = 3;
    const ZLIB: u64 = 0;
    let mut stripped = TrackSpec::h264(1);
    stripped.extra = compression(HEADER_STRIPPING, b"\x00\x00");
    let mut zipped = TrackSpec::aac(2);
    zipped.extra = compression(ZLIB, b"");
    let file = matroska(None, &[stripped, zipped], &[block(1, 0, true, b"rest")]);

    let mut remuxer = remuxer(&file);
    match &remuxer.tracks()[1].output {
        TrackOutput::Unplayable(reason) => assert!(reason.contains("compressed"), "{reason}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    remuxer.select(&[1, 2]);
    let samples = samples_of(&drain(&mut remuxer), 1);
    assert_eq!(samples[0].data, b"\x00\x00rest");
}

#[test]
fn frames_laced_into_one_block_are_timed_apart() {
    let lace = |at_ms| Block {
        track: 1,
        at_ms,
        is_keyframe: true,
        frames: vec![b"abcd".to_vec(); 4],
    };
    let file = matroska(None, &[TrackSpec::aac(1)], &[lace(0), lace(80)]);
    let mut remuxer = remuxer(&file);
    remuxer.select(&[1]);

    let times: Vec<u64> = samples_of(&drain(&mut remuxer), 1)
        .iter()
        .map(|sample| millis(sample.presented_at))
        .collect();
    assert_eq!(times, [0, 20, 40, 60, 80, 100, 120, 140]);
}

/// Bounded memory: what is held never depends on how long the file is.
#[test]
fn a_segment_holds_a_second_or_a_few_megabytes() {
    let blocks: Vec<Block> = (0..200)
        .map(|index| block(1, index * 40, index == 0, &[7; 500_000]))
        .collect();
    let file = matroska(None, &[TrackSpec::h264(1)], &blocks);
    let mut remuxer = remuxer(&file);
    remuxer.select(&[1]);
    let sizes: Vec<usize> = drain(&mut remuxer)
        .iter()
        .map(|output| match output {
            Output::Segment { bytes, .. } => bytes.len(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    // 200 frames of 25 to the second is 12.5 MB of every second.
    assert!(sizes.iter().all(|&size| size < SEGMENT_BYTES + 600_000));

    let mut remuxer = super::tests::remuxer(H264_BFRAMES);
    remuxer.select(&[1, 2]);
    for output in drain(&mut remuxer) {
        let Output::Segment { bytes, .. } = output else {
            panic!("unexpected {output:?}");
        };
        let ticks: u64 = read_segment(&bytes)
            .iter()
            .map(|sample| sample.duration)
            .sum();
        assert!(ticks < SEGMENT_TICKS + u64::from(TIMESCALE) / 10);
    }
}

/// Wherever a copy stopped, playing it ends in an error rather than as if the
/// film were over.
#[test]
fn a_file_cut_short_anywhere_ends_in_an_error() {
    for cut in 0..H264_AAC.len() {
        let source = Arc::new(InMemoryByteSource::new(H264_AAC[..cut].to_vec()));
        let outcome = Remuxer::open(source, None).and_then(|mut remuxer| {
            remuxer.select(&[1, 2]);
            while remuxer.next_output()? != Output::End {}
            Ok(())
        });
        assert!(
            matches!(outcome, Err(ExtractorError::Malformed { .. })),
            "cut at {cut}: {outcome:?}"
        );
    }
}

/// A connection lost mid-file is worth retrying, so it must not read as the
/// end of the film -- and once it is back, reading goes on.
#[test]
fn a_lost_connection_is_not_the_end_of_the_film() {
    let blocks: Vec<Block> = (0..40)
        .map(|index| block(1, index * 500, true, &[1; 100_000]))
        .collect();
    let file = indexed_matroska(&[TrackSpec::h264(1)], &blocks);
    // Opening it takes a few reads, and each after that holds one block.
    let source = Arc::new(InMemoryByteSource::failing_between(file, 12..14));
    let mut remuxer = Remuxer::open(source, None).expect("opens");
    remuxer.select(&[1]);

    let mut samples = Vec::new();
    let error = loop {
        match remuxer.next_output() {
            Ok(Output::End) => panic!("read as the end after {} samples", samples.len()),
            Ok(output) => samples.push(output),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, ExtractorError::Source { .. }), "{error:?}");

    let error = remuxer.seek(10.0).expect_err("still down");
    assert!(matches!(error, ExtractorError::Source { .. }), "{error:?}");
    assert_eq!(remuxer.seek(10.0).expect("back up"), 10.0);
    assert_eq!(samples_of(&drain(&mut remuxer), 1).len(), 20);
}

proptest! {
    /// A panic in the browser takes the worker with it, so a damaged file has
    /// to come out as an error or as samples, never as a panic or a hang.
    #[test]
    fn a_corrupted_file_never_panics(
        file in prop_oneof![Just(H264_AAC), Just(VP9_OPUS), Just(H264_SRT), Just(H264_BFRAMES)],
        flips in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 1..16),
        seek in 0.0..3.0_f64,
    ) {
        let mut bytes = file.to_vec();
        for (at, value) in flips {
            let index = at.index(bytes.len());
            bytes[index] = value;
        }
        let Ok(mut remuxer) =
            Remuxer::open(Arc::new(InMemoryByteSource::new(bytes)), Some(2.0))
        else {
            return Ok(());
        };
        let numbers: Vec<u64> =
            remuxer.tracks().iter().map(|track| track.track.number).collect();
        for &number in &numbers {
            let _ = remuxer.init_segment(number);
        }
        remuxer.select(&numbers);
        let mut is_over = false;
        for _ in 0..10_000 {
            if matches!(remuxer.next_output(), Ok(Output::End) | Err(_)) {
                is_over = true;
                break;
            }
        }
        prop_assert!(is_over, "the remuxer never reached an end");
        let _ = remuxer.seek(seek);
        let _ = remuxer.next_output();
    }
}

/// A film with these subtitle tracks, each of whose blocks is its number.
fn subtitled(entries: &[(u8, &str, Vec<u8>)]) -> Remuxer {
    let mut blocks = frames(1, 500, 0..4);
    for (number, ..) in entries {
        blocks.push(block(*number, 750, true, &[*number]));
    }
    let mut file = matroska(Some(2000), &[TrackSpec::h264(1)], &interleave(blocks));
    for (number, codec_id, extra) in entries {
        file = with_element(&file, &subtitles(*number, codec_id, b"styles", extra));
    }
    remuxer(&file)
}

#[test]
fn picture_subtitles_and_deflated_ones_are_handed_over_as_stored() {
    const ZLIB: u64 = 0;
    let mut remuxer = subtitled(&[
        (2, "S_HDMV/PGS", compression(ZLIB, &[])),
        (3, "S_VOBSUB", Vec::new()),
        (4, "S_TEXT/ASS", compression(ZLIB, &[])),
        (5, "S_DVBSUB", Vec::new()),
    ]);
    let outputs: Vec<_> = remuxer
        .tracks()
        .iter()
        .map(|it| it.output.clone())
        .collect();
    assert_eq!(outputs[1], TrackOutput::Pictures(SubtitleFormat::Pgs));
    assert_eq!(outputs[2], TrackOutput::Pictures(SubtitleFormat::VobSub));
    assert_eq!(outputs[3], TrackOutput::Text(SubtitleFormat::Ass));
    assert!(matches!(outputs[4], TrackOutput::Unplayable(_)));
    assert_eq!(remuxer.codec_private(4), Some(b"styles".as_slice()));
    assert_eq!(remuxer.codec_private(9), None);

    remuxer.select(&[1]);
    remuxer.seek(0.0).expect("seeks");
    let captions: Vec<_> = drain(&mut remuxer)
        .into_iter()
        .filter(|output| matches!(output, Output::Caption { .. }))
        .collect();
    let caption = |track: u64, end, is_deflated| Output::Caption {
        track,
        data: vec![track as u8],
        is_deflated,
        start: 0.75,
        end,
    };
    // Only text is given an end the file does not state.
    assert_eq!(
        captions,
        [
            caption(2, None, true),
            caption(3, None, false),
            caption(4, Some(5.75), true),
        ]
    );
}

#[test]
fn attached_fonts_are_found_by_what_they_are() {
    let film = matroska(None, &[TrackSpec::h264(1)], &frames(1, 500, 0..2));
    let true_type = [&[0, 1, 0, 0][..], b"glyphs"].concat();
    let files: [&[u8]; 5] = [b"\x89PNG picture", &true_type, b"", b"OTTO", b"ttcf more"];
    let file = with_element(&film, &attachments(&files));
    let fonts = remuxer(&file).fonts().expect("reads");
    let found: Vec<_> = fonts
        .iter()
        .map(|font| &file[font.offset as usize..][..font.length as usize])
        .collect();
    assert_eq!(found, [&true_type[..], b"OTTO", b"ttcf more"]);

    assert_eq!(remuxer(&film).fonts(), Ok(Vec::new()));
}

#[test]
fn no_more_fonts_are_taken_than_a_film_needs() {
    let film = matroska(None, &[TrackSpec::h264(1)], &frames(1, 500, 0..2));
    let many = with_element(&film, &attachments(&[b"OTTO".as_slice(); 70]));
    assert_eq!(remuxer(&many).fonts().expect("reads").len(), 64);

    let mut large = b"OTTO".to_vec();
    large.resize(30 << 20, 0);
    let huge = [&large[..], &[0; 3 << 20]].concat();
    let file = with_element(
        &film,
        &attachments(&[&huge, &large, &large, &large, b"OTTO"]),
    );
    let lengths: Vec<_> = remuxer(&file)
        .fonts()
        .expect("reads")
        .iter()
        .map(|font| font.length)
        .collect();
    assert_eq!(lengths, [30 << 20, 30 << 20, 4]);
}
