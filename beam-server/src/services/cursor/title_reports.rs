//! The title report list's cursor (issue #753): an opaque token naming the
//! report a page ended on, by the list's order -- when it was filed, and its
//! id -- as base64url JSON:
//!
//! ```json
//! {"v":1,"filed_at":"2026-12-29T12:00:00.123456Z","id":"…"}
//! ```
//!
//! It is not signed: a forged one only seeks to a place in a list the caller
//! could page to anyway.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use beam_domain::models::title_report::TitleReportPosition;

use super::{VERSION, open, seal};

/// The cursor is not one this list issued.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the cursor is not one this list issued")]
pub struct CursorError;

// `filed_at`, where the enrichment list's body has `at`: each list refuses the
// other's cursors.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorBody {
    v: u8,
    filed_at: String,
    id: Uuid,
}

/// The cursor for `position`.
#[must_use]
pub fn encode(position: &TitleReportPosition) -> String {
    let TitleReportPosition { reported_at, id } = *position;
    seal(&CursorBody {
        v: VERSION,
        // Every digit the time has: a cursor rounded coarser than the row it
        // came from would seek past rows that share its second.
        filed_at: reported_at.to_rfc3339_opts(SecondsFormat::AutoSi, true),
        id,
    })
}

/// The position `cursor` names.
pub fn decode(cursor: &str) -> Result<TitleReportPosition, CursorError> {
    let CursorBody { v, filed_at, id } = open(cursor).ok_or(CursorError)?;
    if v != VERSION {
        return Err(CursorError);
    }
    let reported_at = DateTime::parse_from_rfc3339(&filed_at)
        .map_err(|_| CursorError)?
        .with_timezone(&Utc);
    Ok(TitleReportPosition { reported_at, id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::cursor::enrichment;
    use beam_domain::models::enrichment::EnrichmentListPosition;
    use proptest::prelude::*;

    proptest! {
        /// To the nanosecond: a cursor that lost a digit would skip or repeat
        /// rows at a page boundary.
        #[test]
        fn a_position_round_trips(secs in 0i64..4_000_000_000, nanos in 0u32..1_000_000_000, id in any::<u128>()) {
            let position = TitleReportPosition {
                reported_at: DateTime::from_timestamp(secs, nanos).unwrap(),
                id: Uuid::from_u128(id),
            };
            prop_assert_eq!(decode(&encode(&position)), Ok(position));
        }

        #[test]
        fn decoding_never_panics(cursor in "\\PC{0,64}") {
            let _ = decode(&cursor);
        }
    }

    #[test]
    fn what_this_list_did_not_issue_is_refused() {
        let id = Uuid::nil();
        let body = |v, filed_at: &str| {
            seal(&CursorBody {
                v,
                filed_at: filed_at.to_owned(),
                id,
            })
        };
        let of_another_list = enrichment::encode(&EnrichmentListPosition {
            updated_at: DateTime::UNIX_EPOCH,
            id,
        });
        for (cursor, why) in [
            ("not base64!".to_owned(), "not base64"),
            (body(VERSION, "yesterday"), "not a time"),
            (body(VERSION + 1, "2026-01-01T00:00:00Z"), "another version"),
            (of_another_list, "another list's"),
        ] {
            assert_eq!(decode(&cursor), Err(CursorError), "{why}");
        }
    }
}
