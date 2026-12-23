//! A DVD title set's IFO over any bytes, with and without the header the
//! parser looks for: no panic, no hang, and any duration one four BCD bytes
//! can spell.
#![no_main]

use std::time::Duration;

use beam_index::fuzzing::dvd_title_set_duration;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let mut ifo = b"DVDVIDEO-VTS".to_vec();
    ifo.extend_from_slice(bytes);
    for input in [bytes, ifo.as_slice()] {
        if let Some(longest) = dvd_title_set_duration(input) {
            assert!(!longest.is_zero());
            assert!(longest < Duration::from_secs(100 * 3600));
        }
    }
});
