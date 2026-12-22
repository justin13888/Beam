//! The text a filesystem path is stored as (issue #541).
//!
//! A path column is `TEXT`, and a Unix path is bytes: a name need not be
//! valid UTF-8. Storing `to_string_lossy()` maps every invalid byte to
//! U+FFFD, so the stored path never names the file again -- a rescan finds
//! an unknown path and relinks it, every time -- and two names differing only
//! in their invalid bytes share one row.
//!
//! [`to_text`] is lossless instead, and [`from_text`] inverts it:
//!
//! * A path that is valid UTF-8 is its own text, so every row written before
//!   this encoding existed reads back unchanged -- except one holding a
//!   character from the reserved block below, which no real library does.
//! * Each byte of an invalid sequence (always `0x80..=0xFF`) is the
//!   character `U+10FF00 + byte`, from the last private-use block of
//!   plane 16.
//! * A character the path itself holds in `U+10FF7F..=U+10FFFF` is written
//!   after [`ESCAPE`] (`U+10FF7F`), so it is never read back as a byte.
//!
//! The encoding is injective, so distinct paths never share a row, and it
//! works byte sequence by byte sequence: `/` is never escaped, so the text of
//! `dir/name` is the text of `dir`, a `/`, then the text of `name`. A
//! prefix match on stored text (`starts_with`, `LIKE 'dir/%'`) therefore
//! finds exactly the paths beneath a directory.

use std::path::{Path, PathBuf};

/// The character that makes the next one literal.
const ESCAPE: char = '\u{10FF7F}';
/// The character an invalid byte `b` is stored as is `BYTE_BASE + b`.
const BYTE_BASE: u32 = 0x10_FF00;

/// The stored text of `path`: losslessly, as the module describes.
pub fn to_text(path: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        encode(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        // Only Unix hosts index a library; elsewhere a path is whatever
        // UTF-8 the platform yields.
        path.to_string_lossy().into_owned()
    }
}

/// The path whose stored text is `text`: the inverse of [`to_text`].
pub fn from_text(text: &str) -> PathBuf {
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(OsString::from_vec(decode(text)))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(text)
    }
}

/// Whether `c` must be escaped to be read back as itself: it is the escape,
/// or a character that stands for a byte.
fn is_reserved(c: char) -> bool {
    c >= ESCAPE
}

fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if is_reserved(c) {
                text.push(ESCAPE);
            }
            text.push(c);
        }
        for &byte in chunk.invalid() {
            text.push(byte_char(byte));
        }
    }
    text
}

fn decode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let literal = if c == ESCAPE {
            // `to_text` never ends on an escape; text that does keeps it.
            chars.next().unwrap_or(ESCAPE)
        } else if let Some(byte) = char_byte(c) {
            bytes.push(byte);
            continue;
        } else {
            c
        };
        let mut buf = [0; 4];
        bytes.extend_from_slice(literal.encode_utf8(&mut buf).as_bytes());
    }
    bytes
}

fn byte_char(byte: u8) -> char {
    char::from_u32(BYTE_BASE + u32::from(byte)).expect("U+10FF80..=U+10FFFF are scalar values")
}

/// The byte `c` stands for, if it stands for one. Only `0x80..=0xFF` can be
/// part of an invalid sequence, so only those characters stand for bytes.
fn char_byte(c: char) -> Option<u8> {
    let byte = u32::from(c).checked_sub(BYTE_BASE)?;
    u8::try_from(byte).ok().filter(|byte| *byte >= 0x80)
}

#[cfg(test)]
#[path = "path_text_tests.rs"]
mod tests;
