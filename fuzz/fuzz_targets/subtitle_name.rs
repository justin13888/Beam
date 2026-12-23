//! Sidecar subtitle inference over any names and paths: no panic, no hang, an
//! owner that is one of the videos given, a title no longer than the name, and
//! a language that is a code of the table.
//!
//! The input is UTF-8 text split on NUL: the first piece is the subtitle's
//! path, the rest are videos' paths -- and the first video's stem is also
//! tried against the subtitle's name directly.
#![no_main]

use std::path::Path;

use beam_domain::models::sidecar::SidecarInfo;
use beam_domain::utils::sidecar::{infer_sidecar, language_code, match_sidecar};
use libfuzzer_sys::fuzz_target;

fn assert_bounded_by(info: &SidecarInfo, name: &str) {
    if let Some(title) = &info.title {
        assert!(title.len() <= name.len());
    }
    if let Some(language) = &info.language {
        assert_eq!(language_code(language), Some(language.as_str()));
    }
}

fuzz_target!(|text: &str| {
    let mut pieces = text.split('\0');
    let subtitle = pieces.next().unwrap_or_default();
    let videos: Vec<&Path> = pieces.map(Path::new).collect();

    if let Some(stem) = videos.first().and_then(|video| video.to_str())
        && let Some(info) = infer_sidecar(stem, subtitle)
    {
        assert_bounded_by(&info, subtitle);
    }

    let subtitle = Path::new(subtitle);
    if let Some((owner, info)) = match_sidecar(subtitle, &videos) {
        assert!(videos.contains(&owner));
        let name = subtitle.file_name().and_then(|n| n.to_str()).unwrap();
        assert_bounded_by(&info, name);
    }
});
