//! [`fingerprint_file`] against real files, demuxed and decoded by the
//! linked FFmpeg: files of uncompressed sound written here, so a test can say
//! exactly where each episode's theme lies.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use beam_domain::models::chapter::MarkerKind;

use super::*;
#[path = "../../tests/support/matroska.rs"]
mod matroska;
use crate::probe::fingerprint::detect_markers;
use crate::probe::fingerprint::fingerprint_tests::programme;
use matroska::{AUDIO, Block, Tracks};

/// Write `audio` as a stereo Matroska file of 16-bit PCM at `rate`, the same
/// in both channels, a tenth of a second to a packet.
fn write_pcm(path: &Path, rate: u32, audio: &[f32]) {
    let pcm = |sample: &f32| ((sample.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes();
    let blocks = (0..)
        .zip(audio.chunks(rate as usize / 10))
        .map(|(tenth, chunk)| Block {
            track: AUDIO,
            at_ms: tenth * 100,
            data: chunk
                .iter()
                .flat_map(|sample| [pcm(sample), pcm(sample)].concat())
                .collect(),
        });
    let tracks = Tracks {
        video: None,
        audio_rate: rate,
        audio_channels: 2,
    };
    let duration_ms = audio.len() as u64 * 1_000 / u64::from(rate);
    matroska::write(path, &tracks, duration_ms, blocks);
}

/// `seconds` of `signal` -- made at [`SAMPLE_RATE`] -- at `rate`, each
/// sample held for its period: enough to resample it back.
fn at_rate(signal: &[f32], rate: u32) -> Vec<f32> {
    let len = signal.len() * rate as usize / SAMPLE_RATE as usize;
    (0..len)
        .map(|i| signal[i * SAMPLE_RATE as usize / rate as usize])
        .collect()
}

/// An episode of `seconds`: its own programme throughout, with `theme`
/// laid over it at `theme_at` and `credits` at `credits_at` (seconds).
fn episode(seed: u64, seconds: f32, theme: (&[f32], f32), credits: (&[f32], f32)) -> Vec<f32> {
    let mut audio: Vec<f32> = programme(seed, seconds).iter().map(|s| s * 0.3).collect();
    for (part, at) in [theme, credits] {
        let at = (at * SAMPLE_RATE as f32) as usize;
        audio[at..at + part.len()].copy_from_slice(part);
    }
    audio
}

fn init() {
    crate::probe::init().expect("ffmpeg init");
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
}

/// Two episodes, in stereo at a rate that is not the fingerprint's,
/// sharing a twenty-second theme near their start and twenty seconds of
/// credits near their end, each at its own place: each is given the intro
/// and credits where its own copy lies.
#[test]
fn two_episodes_are_given_the_intro_and_credits_they_share() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let theme = programme(500, 20.0);
    let credits = programme(600, 20.0);
    let rate = 16_000;
    let write = |name: &str, audio: &[f32]| {
        let audio = at_rate(audio, rate);
        let path = dir.path().join(name);
        write_pcm(&path, rate, &audio);
        path
    };
    let a = write(
        "a.mkv",
        &episode(1, 150.0, (&theme, 5.0), (&credits, 120.0)),
    );
    let b = write(
        "b.mkv",
        &episode(2, 150.0, (&theme, 15.0), (&credits, 125.0)),
    );
    let cancel = AtomicBool::new(false);
    let print = |path: &Path| {
        fingerprint_file(
            LibraryFile::open(dir.path(), path).unwrap(),
            &FingerprintSpec::default(),
            &cancel,
        )
        .unwrap()
        .expect("an episode has audio")
    };
    let (a, b) = (print(&a), print(&b));

    // 150 s: the first 50 heard, and the last 37.5.
    assert_eq!(a.tail_start_ms, 112_500);

    let markers = detect_markers(&a, &[&b]);
    let near = |got: u64, want: u64| got.abs_diff(want) <= 500;
    assert_eq!(markers.len(), 2, "{markers:?}");
    assert_eq!(markers[0].kind, MarkerKind::Intro);
    assert!(
        near(markers[0].start_ms, 5_000) && near(markers[0].end_ms, 25_000),
        "{markers:?}"
    );
    assert_eq!(markers[1].kind, MarkerKind::Credits);
    assert!(
        near(markers[1].start_ms, 120_000) && near(markers[1].end_ms, 140_000),
        "{markers:?}"
    );
}

#[test]
fn a_file_that_is_not_media_is_a_content_fault() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("noise.mkv");
    std::fs::write(&path, b"this is not a media file at all").unwrap();

    let error = fingerprint_file(
        LibraryFile::open(dir.path(), &path).unwrap(),
        &FingerprintSpec::default(),
        &AtomicBool::new(false),
    )
    .expect_err("nothing to demux");

    assert!(error.is_content_fault(), "{error}");
}

#[test]
fn listening_cancelled_stops_before_the_first_packet() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mkv");
    let audio = programme(1, 10.0);
    write_pcm(&path, SAMPLE_RATE, &audio);

    let error = fingerprint_file(
        LibraryFile::open(dir.path(), &path).unwrap(),
        &FingerprintSpec::default(),
        &AtomicBool::new(true),
    )
    .expect_err("cancelled");

    assert!(matches!(error, FingerprintError::Cancelled), "{error}");
    assert!(!error.is_content_fault());
}
