//! A `Range` field as the stream route reads it -- Kynos's `Range::parse`,
//! then `select` against the file's length -- over any text and length: no
//! panic, no hang, and a selected part always inside the representation.
//!
//! The first eight bytes are the length (big-endian); the rest is the field.
//! The route's own answer to hostile fields is the property test in
//! beam-server's stream_tests.rs.
#![no_main]

use kynos::response::range::{Range, Selection};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Some((length, field)) = bytes.split_first_chunk::<8>() else {
        return;
    };
    let Ok(field) = std::str::from_utf8(field) else {
        return;
    };
    let length = u64::from_be_bytes(*length);
    let range = Range::<Vec<u8>>::parse(field);
    if let Ok(Selection::Part {
        first,
        last,
        complete_length,
    }) = range.select(length)
    {
        assert_eq!(complete_length, length);
        assert!(first <= last && last < length);
    }
});
