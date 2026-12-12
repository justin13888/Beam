//! `parse_nfo` over any bytes: no panic, no hang, and what it says bounded by
//! what it read -- every string no longer than the input, no more episodes
//! than empty `<episodedetails/>` it could hold.
#![no_main]

use beam_domain::utils::nfo::{Nfo, parse_nfo};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(nfo) = parse_nfo(bytes) else {
        return;
    };
    let Nfo {
        kind: _,
        title,
        original_title,
        year: _,
        edition,
        show_title,
        episodes,
        ids,
    } = &nfo;
    let episode_titles = episodes.iter().map(|episode| &episode.title);
    for text in [title, original_title, edition, show_title, &ids.imdb]
        .into_iter()
        .chain(episode_titles)
        .flatten()
    {
        assert!(text.len() <= bytes.len());
    }
    assert!(episodes.len() <= bytes.len() / "<episodedetails/>".len());
});
