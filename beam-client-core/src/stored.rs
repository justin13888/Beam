//! Reading back a list this app, or an older or newer build of it, stored.
//!
//! What is on a device outlives the build that wrote it. A list is therefore
//! read entry by entry: one a build cannot read costs that entry and never the
//! ones beside it, and the store decides whether to keep it for a build that
//! can.

use serde::de::DeserializeOwned;
use serde_json::Value;

/// A stored list, split into what this build can read and what it cannot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoredList<T> {
    /// The entries, in the order they were stored.
    pub(crate) entries: Vec<T>,
    /// Every entry that did not decode, as it was stored.
    pub(crate) unreadable: Vec<Value>,
}

impl<T: DeserializeOwned> StoredList<T> {
    /// Read `raw`, stored under `key`. A value that is no list at all is one
    /// unreadable entry: the text itself.
    pub(crate) fn read(key: &str, raw: &str) -> Self {
        let values = serde_json::from_str::<Vec<Value>>(raw)
            .unwrap_or_else(|_| vec![Value::String(raw.to_owned())]);
        let mut list = Self {
            entries: Vec::with_capacity(values.len()),
            unreadable: Vec::new(),
        };
        for value in values {
            match T::deserialize(&value) {
                Ok(entry) => list.entries.push(entry),
                Err(error) => {
                    tracing::warn!(key, %error, "a stored entry could not be read");
                    list.unreadable.push(value);
                }
            }
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unreadable_entry_costs_only_itself() {
        let list = StoredList::<u32>::read("k", r#"[1, "two", 3, {"four": 4}]"#);
        assert_eq!(list.entries, [1, 3]);
        assert_eq!(
            list.unreadable,
            [serde_json::json!("two"), serde_json::json!({"four": 4})]
        );
    }

    proptest::proptest! {
        /// Whatever is on disk, reading it neither panics nor loses anything:
        /// what did not decode is still there to be written back.
        #[test]
        fn nothing_stored_is_lost_by_reading_it(raw in ".{0,40}") {
            let list = StoredList::<u32>::read("k", &raw);
            if serde_json::from_str::<Vec<Value>>(&raw).is_err() {
                proptest::prop_assert_eq!(list.unreadable, vec![Value::String(raw)]);
            }
        }
    }
}
