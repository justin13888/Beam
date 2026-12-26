//! Skip-marker detection and trickplay hold one demuxed packet at a time, so
//! reading a file costs no memory in proportion to its size (issue #649).
//!
//! FFmpeg allocates packets itself, out of sight of a Rust allocator, so this
//! measures the process: a test binary of its own, whose tests take turns
//! under [`MEASURING`]. Linux only, because `/proc` is where the numbers are.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use beam_index::library_file::LibraryFile;
use beam_index::probe::fingerprint::FingerprintSpec;
use beam_index::probe::markers::fingerprint_file;
use beam_index::probe::trickplay::{TrickplaySpec, generate_sheets};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;

/// Held for the whole of each test: both numbers are the whole process's.
static MEASURING: Mutex<()> = Mutex::new(());

const MIB: u64 = 1024 * 1024;

/// What a measured call must read for its memory to say anything.
const MIN_READ: u64 = 60 * MIB;

/// What it may leave allocated: codec tables and allocator slack, far below
/// [`MIN_READ`].
const MAX_GROWTH: u64 = 16 * MIB;

const VIDEO: usize = 0;
const AUDIO: usize = 1;

const WIDTH: i32 = 640;
const HEIGHT: i32 = 480;
/// One raw 4:2:0 picture.
const PICTURE_BYTES: usize = (WIDTH * HEIGHT * 3 / 2) as usize;

/// The number after `field` in the `/proc/self` file `name`.
fn proc_self(name: &str, field: &str) -> u64 {
    let text = std::fs::read_to_string(Path::new("/proc/self").join(name)).expect("read /proc");
    text.lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("no {field} in /proc/self/{name}"))
}

/// Run `work`, which must read at least [`MIN_READ`] from its file and leave
/// the process no more than [`MAX_GROWTH`] larger.
fn assert_memory_is_bounded<T>(work: impl FnOnce() -> T) -> T {
    let resident = || proc_self("status", "RssAnon:") * 1024;
    let read = || proc_self("io", "rchar:");

    let (resident_before, read_before) = (resident(), read());
    let result = work();
    let bytes_read = read() - read_before;
    let growth = resident().saturating_sub(resident_before);

    assert!(bytes_read >= MIN_READ, "only {bytes_read} bytes were read");
    assert!(
        growth <= MAX_GROWTH,
        "reading {bytes_read} bytes left {growth} more allocated"
    );
    result
}

/// One packet of a file to write.
struct Block {
    stream: usize,
    at_ms: i64,
    bytes: usize,
}

/// Write `blocks`, all zeros, in order as a Matroska file of raw video and
/// 16-bit PCM audio at `audio_rate` in `audio_channels`. Uncompressed, so it
/// needs no encoder and a packet is as large as the test wants.
fn write_matroska(
    path: &Path,
    audio_rate: i32,
    audio_channels: i32,
    blocks: impl Iterator<Item = Block>,
) {
    let mut output = ffmpeg::format::output(path).expect("create the file");
    for _ in [VIDEO, AUDIO] {
        output
            .add_stream(None::<ffmpeg::Codec>)
            .expect("add a stream");
    }
    // SAFETY: `output` owns a live `AVFormatContext` holding the two streams
    // just added, each with the `codecpar` FFmpeg allocated for it; only plain
    // fields of those are written.
    unsafe {
        let streams = (*output.as_mut_ptr()).streams;
        let video = (**streams.add(VIDEO)).codecpar;
        (*video).codec_type = ffi::AVMediaType::AVMEDIA_TYPE_VIDEO;
        (*video).codec_id = ffi::AVCodecID::AV_CODEC_ID_RAWVIDEO;
        (*video).codec_tag = u32::from_le_bytes(*b"I420");
        (*video).format = ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
        (*video).width = WIDTH;
        (*video).height = HEIGHT;
        let audio = (**streams.add(AUDIO)).codecpar;
        (*audio).codec_type = ffi::AVMediaType::AVMEDIA_TYPE_AUDIO;
        (*audio).codec_id = ffi::AVCodecID::AV_CODEC_ID_PCM_S16LE;
        (*audio).format = ffi::AVSampleFormat::AV_SAMPLE_FMT_S16 as i32;
        (*audio).bits_per_coded_sample = 16;
        (*audio).sample_rate = audio_rate;
        ffi::av_channel_layout_default(&mut (*audio).ch_layout, audio_channels);
    }
    output.write_header().expect("write the header");
    for Block {
        stream,
        at_ms,
        bytes,
    } in blocks
    {
        let time_base = output.stream(stream).expect("the stream").time_base();
        let mut packet = ffmpeg::Packet::copy(&vec![0; bytes]);
        packet.set_stream(stream);
        packet.set_flags(ffmpeg::codec::packet::Flags::KEY);
        packet.set_pts(Some(at_ms));
        packet.set_dts(Some(at_ms));
        packet.rescale_ts((1, 1_000), time_base);
        packet.write(&mut output).expect("write a packet");
    }
    output.write_trailer().expect("write the trailer");
}

/// A folder on the build's disk rather than in `/tmp`, which is often memory.
fn workspace() -> (tempfile::TempDir, PathBuf) {
    ffmpeg_init();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("create a folder");
    let path = dir.path().join("episode.mkv");
    (dir, path)
}

fn ffmpeg_init() {
    beam_index::probe::init().expect("ffmpeg init");
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
}

/// A minute of quiet audio among large pictures: nearly all that is read is
/// the video the detector skips.
#[test]
fn listening_for_skip_markers_frees_the_packets_it_reads() {
    let _measuring = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let (dir, path) = workspace();
    const STEP_MS: i64 = 250;
    let blocks = (0..60_000 / STEP_MS).flat_map(|step| {
        let at_ms = step * STEP_MS;
        [
            Block {
                stream: VIDEO,
                at_ms,
                bytes: PICTURE_BYTES,
            },
            // A quarter second of 8 kHz mono.
            Block {
                stream: AUDIO,
                at_ms,
                bytes: 4_000,
            },
        ]
    });
    write_matroska(&path, 8_000, 1, blocks);
    let file = LibraryFile::open(dir.path(), &path).expect("open the file");

    let print = assert_memory_is_bounded(|| {
        fingerprint_file(file, &FingerprintSpec::default(), &AtomicBool::new(false))
    })
    .expect("listen to the file")
    .expect("the file has audio");

    assert!(!print.head.is_empty() && !print.tail.is_empty());
}

/// A broken picture where the first tile's seek lands, and the next only after
/// minutes of audio: the tile is found by reading past every packet between.
#[test]
fn making_trickplay_sheets_frees_the_packets_it_reads() {
    let _measuring = MEASURING.lock().unwrap_or_else(PoisonError::into_inner);
    let (dir, path) = workspace();
    // A third of a second of 48 kHz stereo to a packet, and fewer packets
    // than a tile may read.
    const STEP_MS: i64 = 341;
    const PACKETS: i64 = 1_000;
    let picture = |at_ms, bytes| Block {
        stream: VIDEO,
        at_ms,
        bytes,
    };
    let audio = (0..PACKETS).map(|step| Block {
        stream: AUDIO,
        at_ms: step * STEP_MS,
        bytes: 65_536,
    });
    let blocks = std::iter::once(picture(0, 1))
        .chain(audio)
        .chain([picture(PACKETS * STEP_MS, PICTURE_BYTES)]);
    write_matroska(&path, 48_000, 2, blocks);
    let file = LibraryFile::open(dir.path(), &path).expect("open the file");
    let spec = TrickplaySpec {
        max_tiles: 1,
        ..TrickplaySpec::default()
    };

    let layout = assert_memory_is_bounded(|| {
        generate_sheets(file, dir.path(), &spec, &AtomicBool::new(false))
    })
    .expect("make the sheets")
    .expect("the picture decodes");

    assert_eq!(layout.tile_count, 1);
}
