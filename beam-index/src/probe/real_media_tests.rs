//! Real-media coverage for [`VideoFileMetadata::from_library_file`].
//!
//! The rest of the probe suite only exercises enum conversions
//! ([`super::color`], [`super::format`]). This module drives `from_library_file`
//! against *actual demuxed containers* so the FFmpeg-facing metadata path
//! (stream enumeration, decoder-context opening, codec/color/duration
//! extraction) is covered end-to-end without any external service. See
//! GitHub issue #92.
//!
//! Every fixture is a committed file under `tests/fixtures/`, because the
//! FFmpeg the server image ships, which CI runs these tests against, can read
//! media and not write it (`scripts/build-ffmpeg.sh`). See that directory's
//! `README.md`.

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::AtomicBool;

use ffmpeg_next as ffmpeg;

use crate::library_file::LibraryFile;
use crate::probe::color::PixelFormat;
use crate::probe::media::CodecId;
use crate::probe::metadata::{MetadataError, StreamMetadata, VideoFileMetadata};

static FFMPEG_INIT: Once = Once::new();

/// Idempotently initialise the FFmpeg bindings. Production wires this via
/// [`crate::probe::init`] (see `beam-server` startup); tests must do the same
/// before touching any probing API.
fn init_ffmpeg() {
    FFMPEG_INIT.call_once(|| {
        crate::probe::init().expect("ffmpeg init failed");
        // The corrupt/truncated cases intentionally feed FFmpeg garbage; keep
        // its internal logging off the test output.
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
    });
}

// ---------------------------------------------------------------------------
// Fixture plumbing
// ---------------------------------------------------------------------------

/// Path to a committed fixture under `beam-index/tests/fixtures/`.
fn committed_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

// ---------------------------------------------------------------------------
// Assertion helpers
// ---------------------------------------------------------------------------

/// Assert the best video stream is 64x64 with the expected codec and a
/// positive duration.
fn assert_video_fixture(meta: &VideoFileMetadata, expected: CodecId) {
    let idx = meta.best_video_stream.expect("fixture has a video stream");
    match &meta.streams[idx] {
        StreamMetadata::Video(v) => {
            assert_eq!(v.video.width, 64, "width");
            assert_eq!(v.video.height, 64, "height");
            assert_eq!(v.codec_id, expected, "video codec");
        }
        other => panic!("best video stream index resolved to {other:?}"),
    }
    assert!(
        meta.duration_seconds().is_some_and(|seconds| seconds > 0.0),
        "file duration should be positive, got {:?}",
        meta.duration_seconds()
    );
}

/// Assert the best audio stream carries the expected codec.
fn assert_audio_fixture(meta: &VideoFileMetadata, expected: CodecId) {
    let idx = meta.best_audio_stream.expect("fixture has an audio stream");
    match &meta.streams[idx] {
        StreamMetadata::Audio(a) => assert_eq!(a.codec_id, expected, "audio codec"),
        other => panic!("best audio stream index resolved to {other:?}"),
    }
}

/// Probe `path` as the indexer does: opened beneath its folder with no link
/// followed, and read from that handle alone.
fn probe(path: &Path) -> Result<VideoFileMetadata, MetadataError> {
    let root = path.parent().expect("a file has a folder");
    let file = LibraryFile::open(root, path).expect("open the file to probe");
    VideoFileMetadata::from_library_file(file)
}

fn probe_committed(name: &str) -> VideoFileMetadata {
    init_ffmpeg();
    probe(&committed_fixture(name))
        .unwrap_or_else(|e| panic!("probing committed fixture {name} failed: {e}"))
}

// ---------------------------------------------------------------------------
// Every format Beam indexes
// ---------------------------------------------------------------------------

/// The codecs of each committed `formats/sample.<extension>`, by the name FFmpeg
/// gives them.
const SAMPLES: &[(&str, &str, &str)] = &[
    ("mp4", "h264", "aac"),
    ("m4v", "mpeg4", "aac"),
    ("f4v", "h264", "mp3"),
    ("3gp", "h263", "aac"),
    ("mov", "prores", "pcm_s16le"),
    ("mkv", "hevc", "eac3"),
    ("webm", "vp8", "vorbis"),
    ("avi", "msmpeg4v3", "mp3"),
    ("divx", "mpeg4", "ac3"),
    ("ts", "h264", "ac3"),
    ("m2ts", "hevc", "ac3"),
    ("mts", "h264", "mp2"),
    ("flv", "flv1", "mp3"),
    ("wmv", "wmv2", "wmav2"),
    ("asf", "wmv1", "wmav1"),
    ("ogv", "theora", "vorbis"),
    ("mpg", "mpeg2video", "mp2"),
    ("mpeg", "mpeg1video", "mp2"),
];

/// A file of each extension the indexer takes is probed, has previews made of
/// its picture, and has its sound listened to. An extension added without a
/// sample fails here, as does an FFmpeg built without what one needs.
#[test]
fn every_indexed_format_is_probed_previewed_and_heard() {
    use crate::probe::fingerprint::FingerprintSpec;
    use crate::probe::markers::fingerprint_file;
    use crate::probe::trickplay::{TrickplaySpec, generate_sheets};
    use beam_domain::utils::path_policy::VIDEO_EXTENSIONS;

    // More than one tile: not every container can be sought back to its start
    // once it has been probed.
    let spec = TrickplaySpec {
        interval_ms: 300,
        ..TrickplaySpec::default()
    };
    for extension in VIDEO_EXTENSIONS {
        let (_, video, audio) = SAMPLES
            .iter()
            .find(|(sampled, ..)| sampled == extension)
            .unwrap_or_else(|| panic!("no sample of .{extension}"));
        let name = format!("formats/sample.{extension}");
        let meta = probe_committed(&name);

        let best = |index: Option<usize>| {
            let index = index.unwrap_or_else(|| panic!("{name} lacks a stream: {meta:?}"));
            &meta.streams[index]
        };
        match (best(meta.best_video_stream), best(meta.best_audio_stream)) {
            (StreamMetadata::Video(v), StreamMetadata::Audio(a)) => {
                assert_eq!(v.video.codec_name, *video, "{name}");
                assert_eq!((v.video.width, v.video.height), (128, 96), "{name}");
                assert_eq!(a.audio.codec_name, *audio, "{name}");
            }
            other => panic!("{name}: {other:?}"),
        }
        let seconds = meta.duration_seconds().expect("a duration");
        assert!((1.3..=2.1).contains(&seconds), "{name}: {seconds}s");

        let path = committed_fixture(&name);
        let open = || LibraryFile::open(path.parent().unwrap(), &path).expect("open the sample");
        let running = AtomicBool::new(false);
        let out = tempfile::tempdir().expect("an output directory");
        let layout = generate_sheets(open(), out.path(), &spec, &running)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(layout.is_some(), "{name}: no picture decoded");

        let print = fingerprint_file(open(), &FingerprintSpec::default(), &running)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .expect("a sample has sound");
        assert!(
            print.head.iter().any(Option::is_some),
            "{name}: no sound decoded"
        );
    }
}

/// The chapters of the three-second fixture below, as written: start and end
/// in milliseconds, and the title.
const CHAPTERS: &[(u64, u64, &str)] = &[
    (0, 1_000, "Opening"),
    (1_000, 2_500, "Part A"),
    (2_500, 3_000, "Ending"),
];

/// Three seconds of MPEG-2 in Matroska, with [`CHAPTERS`].
const CHAPTERED: &str = "mpeg2video_chapters.mkv";

#[test]
fn chapters_are_read_from_the_container_in_milliseconds() {
    use crate::probe::metadata::ChapterMetadata;

    let meta = probe_committed(CHAPTERED);
    assert_eq!(
        meta.chapters,
        CHAPTERS
            .iter()
            .map(|(start_ms, end_ms, title)| ChapterMetadata {
                start_ms: *start_ms,
                end_ms: *end_ms,
                title: Some((*title).to_owned()),
            })
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_file_without_chapters_reads_none() {
    assert!(probe_committed("h264.mkv").chapters.is_empty());
}

/// The sheets are written to their own folder and nowhere else: the
/// library the file is read from is left byte for byte as it was (FR-202).
#[test]
fn trickplay_sheets_tile_the_files_frames_into_jpegs() {
    use crate::library_file::test_support::snapshot;
    use crate::probe::trickplay::{TrickplaySpec, generate_sheets};

    init_ffmpeg();
    let library = tempfile::tempdir().expect("a library");
    let path = library.path().join("Clip (2020).mkv");
    std::fs::copy(committed_fixture(CHAPTERED), &path).expect("copy the fixture into the library");
    let out = tempfile::tempdir().expect("an output directory");
    let file = LibraryFile::open(library.path(), &path).expect("open the fixture");
    // A tile every 1.2 seconds: the fixture's 75 frames at 25 fps last
    // 2.96 seconds to its last frame's start and 3 to its end, so whichever
    // a muxer records as its duration it starts exactly three intervals.
    let spec = TrickplaySpec {
        interval_ms: 1_200,
        tile_width: 32,
        columns: 2,
        rows: 1,
        max_tiles: 100,
    };
    let before = snapshot(library.path());

    let layout = generate_sheets(file, out.path(), &spec, &AtomicBool::new(false))
        .expect("sheets are made")
        .expect("a video file has a layout");

    // A 64x64 picture is a square tile; three tiles, two to a sheet.
    assert_eq!((layout.tile_width, layout.tile_height), (32, 32));
    assert_eq!(layout.tile_count, 3);
    assert_eq!(layout.sheet_count(), 2);
    let mut written: Vec<String> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["0.jpg", "1.jpg"]);
    assert_eq!(snapshot(library.path()), before, "the library is unchanged");

    // Each sheet is a JPEG of the whole grid: two tiles across, one down.
    for name in &written {
        let (width, height, _) = decode_luma(&out.path().join(name));
        assert_eq!((width, height), (64, 32), "{name}");
    }
}

#[test]
fn trickplay_of_a_file_that_is_not_media_is_an_error_and_writes_nothing() {
    use crate::probe::trickplay::{TrickplaySpec, generate_sheets};

    init_ffmpeg();
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("noise.mkv");
    std::fs::write(&path, [0x5a_u8; 4096]).unwrap();
    let out = tempfile::tempdir().expect("an output directory");
    let file = LibraryFile::open(dir.path(), &path).expect("open the file");

    let error = generate_sheets(
        file,
        out.path(),
        &TrickplaySpec::default(),
        &AtomicBool::new(false),
    )
    .expect_err("noise is not media");
    // Recorded as giving no sheets, rather than retried every pass.
    assert!(error.is_content_fault(), "{error:?}");
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}

#[test]
fn trickplay_cancelled_before_a_tile_stops_and_writes_nothing() {
    use crate::probe::trickplay::{TrickplayError, TrickplaySpec, generate_sheets};

    init_ffmpeg();
    let path = committed_fixture(CHAPTERED);
    let out = tempfile::tempdir().expect("an output directory");
    let root = path.parent().expect("a file has a folder");
    let file = LibraryFile::open(root, &path).expect("open the fixture");

    let error = generate_sheets(
        file,
        out.path(),
        &TrickplaySpec::default(),
        &AtomicBool::new(true),
    )
    .expect_err("cancelled");

    assert!(matches!(error, TrickplayError::Cancelled), "{error:?}");
    // A cancellation says nothing about the file: it is tried again.
    assert!(!error.is_content_fault());
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}

/// Six seconds of MPEG-2 in MPEG-TS whose timestamps start at ten seconds,
/// as a broadcast recording's do; frame `i` is a flat grey of limited-range
/// luma `16 + i`, so a tile's brightness says which frame it shows.
const FROM_TEN_SECONDS: &str = "mpeg2video_from_10s.ts";

/// The luma plane of the JPEG at `path`, decoded: its width, height and
/// rows of `width` bytes.
fn decode_luma(path: &Path) -> (usize, usize, Vec<u8>) {
    let jpeg = std::fs::read(path).expect("read the sheet");
    let codec = ffmpeg::decoder::find(ffmpeg::codec::Id::MJPEG).expect("a JPEG decoder");
    let mut decoder = ffmpeg::codec::context::Context::new_with_codec(codec)
        .decoder()
        .video()
        .unwrap();
    let mut frame = ffmpeg::frame::Video::empty();
    decoder
        .send_packet(&ffmpeg::Packet::copy(&jpeg))
        .and_then(|()| decoder.send_eof())
        .and_then(|()| decoder.receive_frame(&mut frame))
        .expect("a sheet decodes");
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    let stride = frame.stride(0);
    let plane = frame.data(0);
    let rows = (0..height)
        .flat_map(|row| plane[row * stride..row * stride + width].iter().copied())
        .collect();
    (width, height, rows)
}

#[test]
fn trickplay_tiles_are_timed_from_the_files_start_not_timestamp_zero() {
    use crate::probe::trickplay::{TrickplaySpec, generate_sheets};

    init_ffmpeg();
    let path = committed_fixture(FROM_TEN_SECONDS);
    // The fixture really does start late: its video's first timestamp is
    // ten seconds in.
    let meta = probe(&path).expect("probe the offset fixture");
    match &meta.streams[meta.best_video_stream.expect("a video stream")] {
        StreamMetadata::Video(v) => {
            let start_s = v.start_time as f64 * f64::from(*v.time_base.numer())
                / f64::from(*v.time_base.denom());
            assert!(start_s >= 9.9, "the fixture starts at {start_s}s");
        }
        other => panic!("{other:?}"),
    }

    let out = tempfile::tempdir().expect("an output directory");
    let root = path.parent().expect("a file has a folder");
    let file = LibraryFile::open(root, &path).expect("open the fixture");
    let spec = TrickplaySpec {
        interval_ms: 2_000,
        tile_width: 32,
        columns: 3,
        rows: 1,
        max_tiles: 3,
    };
    let layout = generate_sheets(file, out.path(), &spec, &AtomicBool::new(false))
        .expect("sheets are made")
        .expect("a video file has a layout");
    assert_eq!(layout.tile_count, 3);

    let (width, height, luma) = decode_luma(&out.path().join("0.jpg"));
    assert_eq!((width, height), (96, 32));
    // The sheet is full-range: limited-range luma `16 + i` reads `i * 255 / 219`.
    let full_range = |frame: i64| frame as f64 * 255.0 / 219.0;
    for tile in 0..3_usize {
        let pixels: Vec<u8> = (0..height)
            .flat_map(|row| {
                let from = row * width + tile * 32;
                luma[from..from + 32].iter().copied()
            })
            .collect();
        let mean = pixels.iter().map(|&p| f64::from(p)).sum::<f64>() / pixels.len() as f64;
        // Tile `n` is two seconds -- fifty frames -- into the file. The frame
        // shown is the keyframe at or before that, within one group of
        // pictures (12 frames); a tile timed from timestamp zero instead
        // fails every seek and shows one of the first frames read.
        let at = 50 * tile as i64;
        let (low, high) = (
            full_range((at - 12).max(0)) - 8.0,
            full_range(at + 12) + 8.0,
        );
        assert!(
            (low..=high).contains(&mean),
            "tile {tile}: mean luma {mean:.1}, wanted {low:.1}..={high:.1}"
        );
    }
}

// ---------------------------------------------------------------------------
// One file of each modern codec
// ---------------------------------------------------------------------------

#[test]
fn committed_h264_aac_mp4() {
    let meta = probe_committed("h264_aac.mp4");
    assert_video_fixture(&meta, CodecId::H264);
    assert_audio_fixture(&meta, CodecId::AAC);

    // Exercise the raw ffmpeg codec-name string path on at least one fixture.
    let idx = meta.best_video_stream.unwrap();
    if let StreamMetadata::Video(v) = &meta.streams[idx] {
        assert_eq!(v.video.codec_name, "h264");
    }
}

#[test]
fn committed_h264_mkv() {
    assert_video_fixture(&probe_committed("h264.mkv"), CodecId::H264);
}

// Real HEVC streams arrive from ffmpeg-next as `Id::HEVC` (never the
// `Id::H265` alias); these tests guard the mapping in `probe::media` that
// folds both into `CodecId::H265`.
#[test]
fn committed_hevc_mp4() {
    let meta = probe_committed("hevc.mp4");
    assert_video_fixture(&meta, CodecId::H265);
    // The recorded codec name is FFmpeg's own, "hevc" (issue #189).
    let idx = meta.best_video_stream.unwrap();
    if let StreamMetadata::Video(v) = &meta.streams[idx] {
        assert_eq!(v.video.codec_name, "hevc");
    }
}

#[test]
fn committed_hevc_mkv() {
    assert_video_fixture(&probe_committed("hevc.mkv"), CodecId::H265);
}

#[test]
fn committed_av1_mp4() {
    assert_video_fixture(&probe_committed("av1.mp4"), CodecId::AV1);
}

#[test]
fn committed_av1_mkv() {
    assert_video_fixture(&probe_committed("av1.mkv"), CodecId::AV1);
}

#[test]
fn committed_av1_webm() {
    let meta = probe_committed("av1.webm");
    assert_video_fixture(&meta, CodecId::AV1);
    assert!(meta.format_name.contains("webm") || meta.format_name.contains("matroska"));
}

#[test]
fn committed_vp9_opus_webm() {
    let meta = probe_committed("vp9_opus.webm");
    assert_video_fixture(&meta, CodecId::VP9);
    assert_audio_fixture(&meta, CodecId::OPUS);
}

// ---------------------------------------------------------------------------
// Color / pixel-format extraction on real streams
// ---------------------------------------------------------------------------

#[test]
fn real_pixel_format_and_color_fields() {
    // Every fixture is encoded as YUV420P (8-bit). Assert the color/format
    // conversion path produces real values from an actual decoded header.
    let meta = probe_committed("h264.mkv");
    let idx = meta.best_video_stream.unwrap();
    let StreamMetadata::Video(v) = &meta.streams[idx] else {
        panic!("expected video stream");
    };
    assert_eq!(v.video.format, PixelFormat::YUV420P);
    assert_eq!(v.video.bit_depth(), Some(8));
    // aspect_ratio came through the ffmpeg Rational conversion without error.
    assert_eq!(v.video.width, 64);
}

// ---------------------------------------------------------------------------
// Corrupt / truncated inputs must fail gracefully (never panic/abort)
// ---------------------------------------------------------------------------

#[test]
fn corrupt_random_bytes_mkv_returns_err() {
    init_ffmpeg();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("garbage.mkv");
    // Non-container random bytes: ffmpeg cannot identify a demuxer.
    std::fs::write(&path, [0x00, 0x11, 0x22, 0xde, 0xad, 0xbe, 0xef].repeat(64)).unwrap();

    let result = probe(&path);
    assert!(
        result.is_err(),
        "random bytes must not parse as a container"
    );
}

#[test]
fn truncated_fixture_does_not_panic() {
    init_ffmpeg();
    // Copy the first ~40% of a valid MP4 to simulate an interrupted download.
    let full = std::fs::read(committed_fixture("h264_aac.mp4")).unwrap();
    let cut = (full.len() * 2) / 5;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("truncated.mp4");
    std::fs::write(&path, &full[..cut]).unwrap();

    // The contract is only "no panic / process stays healthy"; a truncated
    // moov-less MP4 may either error or return degraded-but-Ok metadata.
    let outcome = probe(&path);
    // Reaching here at all proves it did not panic/abort. In practice a
    // truncated MP4 parses Ok with degraded metadata (container recognised,
    // stream parameters incomplete); an Err is equally acceptable.
    if let Ok(meta) = outcome {
        // If it parsed, the header we kept should still describe MP4.
        assert!(meta.format_name.contains("mp4") || meta.format_name.contains("mov"));
    }
}

// ---------------------------------------------------------------------------
// Probing a handle reads what probing the path did (issue #238)
// ---------------------------------------------------------------------------

/// What each committed fixture probed as when FFmpeg still opened the path
/// itself (`ffmpeg::format::input`), recorded from that build before the
/// probe moved to reading the opened handle: container, duration, overall
/// bitrate, probe score, size and stream count. Reading the handle through a
/// custom I/O context must change none of it -- a file indexed before would
/// otherwise read as reprobed with different metadata.
#[test]
fn a_handle_probes_as_its_path_did() {
    let before: [(&str, &str, i64, i64, i32, u64, usize); 8] = [
        ("av1.mkv", "matroska,webm", 600_000, 30_040, 100, 2_253, 1),
        (
            "av1.mp4",
            "mov,mp4,m4a,3gp,3g2,mj2",
            600_000,
            26_666,
            100,
            2_000,
            1,
        ),
        ("av1.webm", "matroska,webm", 600_000, 29_133, 100, 2_185, 1),
        (
            "h264_aac.mp4",
            "mov,mp4,m4a,3gp,3g2,mj2",
            600_000,
            82_506,
            100,
            6_188,
            2,
        ),
        ("h264.mkv", "matroska,webm", 600_000, 45_973, 100, 3_448, 1),
        ("hevc.mkv", "matroska,webm", 600_000, 53_226, 100, 3_992, 1),
        (
            "hevc.mp4",
            "mov,mp4,m4a,3gp,3g2,mj2",
            600_000,
            57_493,
            100,
            4_312,
            1,
        ),
        (
            "vp9_opus.webm",
            "matroska,webm",
            608_000,
            62_973,
            100,
            4_786,
            2,
        ),
    ];
    for (name, format_name, duration, bit_rate, probe_score, file_size, streams) in before {
        let meta = probe_committed(name);
        assert_eq!(meta.format_name, format_name, "{name}");
        assert_eq!(meta.duration, duration, "{name}");
        assert_eq!(meta.bit_rate, bit_rate, "{name}");
        assert_eq!(meta.probe_score, probe_score, "{name}");
        assert_eq!(meta.file_size, file_size, "{name}");
        assert_eq!(meta.streams.len(), streams, "{name}");
        assert_eq!(meta.file_path, committed_fixture(name), "{name}");
    }
}

/// A container whose index comes after its media -- an MP4 written without
/// `faststart`, its `moov` beyond the probe's 32 KiB I/O buffer -- is probed
/// through the handle as FFmpeg probed the path. FFmpeg seeks the handle:
/// past the buffer to the index and back, and to its end for its size, from
/// which it reckons the overall bitrate. Through a handle it could only read
/// forward it would find the streams all the same, by reading through the
/// media, but not the size -- the bitrate would read as zero.
#[test]
fn a_container_indexed_at_its_end_is_probed_by_seeking_the_handle() {
    let name = "h264_aac_moov_at_end.mp4";
    let fixture = std::fs::read(committed_fixture(name)).unwrap();
    let moov = fixture
        .windows(4)
        .position(|window| window == b"moov")
        .expect("the fixture has a moov box");
    assert!(
        moov > 32 * 1024,
        "the index lies beyond the I/O buffer, at {moov}"
    );

    let meta = probe_committed(name);
    assert_eq!(meta.format_name, "mov,mp4,m4a,3gp,3g2,mj2");
    assert_eq!(meta.file_size, fixture.len() as u64);
    assert_eq!(meta.streams.len(), 2);
    match &meta.streams[meta.best_video_stream.expect("a video stream")] {
        StreamMetadata::Video(v) => {
            assert_eq!((v.video.width, v.video.height), (160, 120));
            assert_eq!(v.codec_id, CodecId::H264);
        }
        other => panic!("best video stream index resolved to {other:?}"),
    }
    assert_audio_fixture(&meta, CodecId::AAC);
    assert!(
        meta.duration_seconds()
            .is_some_and(|seconds| (3.9..=4.1).contains(&seconds)),
        "duration {:?}",
        meta.duration_seconds()
    );
    // FFmpeg's overall bitrate: the size it sought to, over the duration.
    let size_bits = fixture.len() as i64 * 8;
    assert_eq!(meta.bit_rate, size_bits * 1_000_000 / meta.duration);
}

/// A Matroska file written as a live stream, which is what one written to a
/// pipe amounts to: the muxer never goes back to fill in a duration, and the
/// probe reports none rather than FFmpeg's stand-in for it (issue #629).
#[test]
fn a_matroska_file_that_states_no_duration_is_probed_without_one() {
    let meta = probe_committed("mpeg4_live.mkv");

    assert_eq!(meta.duration_seconds(), None);
    assert_eq!(meta.format_name, "matroska,webm");
    assert!(meta.best_video_stream.is_some(), "the rest is read");
}

/// The probe reads from wherever the handle stands: a handle the hash has
/// just read to its end is probed from its start, as the indexer hands it
/// over.
#[test]
fn a_handle_read_to_its_end_is_probed_from_its_start() {
    init_ffmpeg();
    let path = committed_fixture("h264_aac.mp4");
    let file = LibraryFile::open(path.parent().unwrap(), &path).unwrap();
    let mut hashed = file.try_clone_file().unwrap();
    std::io::copy(&mut hashed, &mut std::io::sink()).unwrap();

    let meta = VideoFileMetadata::from_library_file(file).expect("probe after a hash");
    assert_video_fixture(&meta, CodecId::H264);
    assert_audio_fixture(&meta, CodecId::AAC);
}

/// A file that names another by URL -- here an HLS playlist naming a video
/// segment outside its folder -- is probed from its own bytes only (issue
/// #246): FFmpeg opens nothing the handle does not hold, so the segment's
/// stream is never read into the playlist's metadata. The same segment
/// probed directly has the stream, so its absence is the refusal.
#[test]
fn a_file_naming_another_by_url_is_probed_from_its_own_bytes_only() {
    let name = "formats/sample.ts";
    assert!(probe_committed(name).best_video_stream.is_some());
    let segment = committed_fixture(name);
    let dir = tempfile::TempDir::new().unwrap();
    let playlist = dir.path().join("playlist.m3u8");
    std::fs::write(
        &playlist,
        format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXTINF:1.0,\n{}\n#EXT-X-ENDLIST\n",
            segment.display()
        ),
    )
    .unwrap();

    // A playlist with no segment to read may fail to probe at all; one that
    // probes has no stream.
    if let Ok(meta) = probe(&playlist) {
        assert!(
            meta.best_video_stream.is_none() && meta.streams.is_empty(),
            "nothing of the segment is read: {:?}",
            meta.streams
        );
    }
}
