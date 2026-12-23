//! The subtitle converters over any bytes: no panic, no hang, WebVTT out, and
//! at most six bytes written per byte read past the header (a byte decodes to
//! at most three of UTF-8, and an escaped `&` with its newline is the largest
//! growth after that).
#![no_main]

use beam_domain::utils::subtitle::{SrtConversion, normalize_webvtt, srt_to_webvtt};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let bound = "WEBVTT\n\n".len() + 6 * bytes.len();
    let SrtConversion { vtt, cues, skipped } = srt_to_webvtt(bytes);
    assert!(vtt.starts_with("WEBVTT\n") && vtt.ends_with('\n'));
    assert!(vtt.len() <= bound);
    assert!(cues + skipped <= bytes.len());
    let normalized = normalize_webvtt(bytes);
    assert!(normalized.starts_with("WEBVTT") && normalized.ends_with('\n'));
    assert!(normalized.len() <= bound);
});
