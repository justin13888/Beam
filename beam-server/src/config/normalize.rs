//! Settings whose raw environment form is ambiguous, made plain.

/// A value that is blank is no value.
pub(super) fn empty_to_none(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The entries of a list, trimmed, without the blank ones.
///
/// `list_by_comma` splits without trimming: `a, b` is `["a", " b"]`, and a
/// trailing comma leaves an empty entry.
pub(super) fn without_blanks(entries: Vec<String>) -> Vec<String> {
    entries
        .into_iter()
        .map(|entry| entry.trim().to_string())
        .filter(|entry| !entry.is_empty())
        .collect()
}
