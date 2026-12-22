use super::*;
use proptest::prelude::*;

#[cfg(unix)]
fn path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(unix)]
fn bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[test]
#[cfg(unix)]
fn names_differing_only_in_invalid_bytes_have_distinct_text() {
    let ff = to_text(&path(b"/m/a\xff.mkv"));
    let fe = to_text(&path(b"/m/a\xfe.mkv"));
    assert_ne!(ff, fe);
    // Neither is the lossy text, which named neither file.
    assert_ne!(ff, "/m/a\u{FFFD}.mkv");
    assert_eq!(from_text(&ff), path(b"/m/a\xff.mkv"));
    assert_eq!(from_text(&fe), path(b"/m/a\xfe.mkv"));
}

#[test]
fn a_utf8_path_is_its_own_text() {
    // Every row written before #541 holds `to_string_lossy()`; for a path
    // that is valid UTF-8 that is exactly what it still reads back as.
    for text in [
        "/m/Heat (1995)/Heat.mkv",
        "/m/Amélie (2001).mkv",
        "/m/\u{FFFD}.mkv",
    ] {
        assert_eq!(to_text(Path::new(text)), text);
        assert_eq!(from_text(text), Path::new(text));
    }
}

#[test]
#[cfg(unix)]
fn a_reserved_character_in_a_name_is_escaped_not_read_as_a_byte() {
    // U+10FFFF is the character the byte 0xFF is stored as; a name that
    // really holds it must not decode to 0xFF.
    let name = Path::new("/m/\u{10FFFF}\u{10FF7F}.mkv");
    let text = to_text(name);
    assert_ne!(text, name.to_str().unwrap());
    assert_eq!(from_text(&text), name);
    assert_ne!(text, to_text(&path(b"/m/\xff.mkv")));
}

#[test]
fn text_ending_in_an_escape_keeps_it() {
    assert_eq!(from_text("/m/a\u{10FF7F}"), Path::new("/m/a\u{10FF7F}"));
}

#[test]
fn a_character_below_the_byte_block_is_literal() {
    // `U+10FF00 + b` for `b < 0x80` never stands for a byte: no invalid
    // sequence holds an ASCII byte.
    let text = "/m/\u{10FF41}.mkv";
    assert_eq!(from_text(text), Path::new(text));
}

#[cfg(unix)]
proptest! {
    #[test]
    fn text_round_trips_every_byte_string(raw in proptest::collection::vec(any::<u8>(), 0..64)) {
        let original = path(&raw);
        prop_assert_eq!(bytes(&from_text(&to_text(&original))), raw);
    }

    #[test]
    fn a_path_beneath_a_directory_has_its_text_as_a_prefix(
        dir in proptest::collection::vec(any::<u8>().prop_filter("no separator", |b| *b != b'/'), 1..24),
        name in proptest::collection::vec(any::<u8>().prop_filter("no separator", |b| *b != b'/'), 1..24),
    ) {
        let mut full = dir.clone();
        full.push(b'/');
        full.extend_from_slice(&name);
        prop_assert_eq!(
            to_text(&path(&full)),
            format!("{}/{}", to_text(&path(&dir)), to_text(&path(&name)))
        );
    }

    #[test]
    fn utf8_without_reserved_characters_is_unchanged(
        text in "[^\u{10FF7F}-\u{10FFFF}]{0,32}"
    ) {
        prop_assert_eq!(to_text(Path::new(&text)), text.clone());
    }
}
