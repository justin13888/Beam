//! A Blu-ray playlist over any bytes, with and without the header the parser
//! looks for: no panic, no hang, and what it reads bounded by the file --
//! each clip five digits, and at most one per two bytes.
#![no_main]

use beam_index::fuzzing::blu_ray_playlist;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let mut mpls = b"MPLS".to_vec();
    mpls.extend_from_slice(bytes);
    for input in [bytes, mpls.as_slice()] {
        if let Some(playlist) = blu_ray_playlist(input) {
            assert!(!playlist.clips.is_empty());
            assert!(playlist.clips.len() <= input.len() / 2);
            for clip in &playlist.clips {
                assert!(clip.len() == 5 && clip.bytes().all(|b| b.is_ascii_digit()));
            }
        }
    }
});
