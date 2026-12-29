//! The vocabulary the UI browses, normalised from the generated client.
//!
//! The generated types are faithful to the OpenAPI document, which makes them
//! correct but awkward to render: every scalar field carries its own alias
//! (`TitleOriginal` rather than `String`), an optional field tells an absent
//! key from a `null`, and image URLs are server-relative. Translating once
//! here means no screen has to know any of that, and it means the same
//! normalisation is shared by every native client rather than reimplemented
//! per platform.
//!
//! It is also where a value a newer server added stops (ADR-0021). The
//! generated enums hold one as `Unknown`; each conversion says what that means
//! to a viewer -- a row left out, a label that says "unknown", the nearest
//! meaning this build has -- and never fails the response over it.
//!
//! Nothing in this module talks to the network. It is a pure mapping layer, so
//! it is exhaustively testable against hand-built generated values.

mod admin;
mod browse;
mod collection;
mod enrichment;
mod library;
mod library_report;
mod media;
mod people;
mod preferences;
mod watching;

pub use admin::{
    AdminCounts, AdminEvent, AdminLogEntry, AdminLogPage, AdminStatus, AdminUser, AdminUserPage,
    DeviceSession, EnrichmentCounts, EventCategory, LogLevel, RecentScan, ServerHealth,
    UploadLimits, UploadLimitsChange,
};
pub use browse::{
    BrowseQuery, MediaLanguages, MediaSortField, MediaTypeFilter, SortOrder, browse_params,
};
pub use collection::{CollectionDetail, CollectionPage, CollectionRef, CollectionSummary};
pub use enrichment::{
    EnrichmentStatus, MatchCandidate, MediaEnrichment, MediaEnrichmentPage, MetadataField,
    PinSource, TitleFile,
};
pub use library::{
    FileContentType, FileIndexStatus, LibraryChanges, LibraryFileSummary, LibrarySummary, ScanJob,
    ScanJobState,
};
#[cfg(test)]
pub(crate) use library_report::PREVIEW_JSON;
pub use library_report::{
    CountRange, FileSizeCount, FileSizeRange, LibraryReport, LibraryTelemetryPreview, NamedCount,
    TotalSizeRange,
};
pub use media::{EpisodeSummary, MediaDetail, MediaKind, MediaPage, MediaSummary, SeasonSummary};
pub use people::{CreditedPerson, CreditedTitle, PersonDetail, PersonPage, PersonSummary};
pub use preferences::{LanguagePreferences, SubtitleMode};
pub use watching::{
    ContinueWatchingEntry, HistoryEntry, HistoryPage, progress_fraction, start_position_secs,
};

use crate::error::BeamError;
use crate::servers::ServerRecord;

// -- conversions ----------------------------------------------------------

/// What opening a title of a kind this build does not know answers with:
/// nothing here can present it, and asking again changes nothing.
fn unknown_kind(kind: &str) -> BeamError {
    BeamError::Protocol {
        detail: format!("this app does not know how to show a {kind}; update it"),
    }
}

/// The server's 0-10 TMDB rating as the percentage the UniFFI record has
/// always carried, rounded to the nearest point: 7.25 is 73.
///
/// A rating off the 0-10 scale, which the server's schema bounds, is dropped
/// rather than clamped into one that looks real.
fn rating_percent(tmdb: Option<f64>) -> Option<u32> {
    tmdb.filter(|rating| (0.0..=10.0).contains(rating))
        // In 0..=100 after the check above, so the cast neither wraps nor
        // truncates anything but the fraction `round` already removed.
        .map(|rating| (rating * 10.0).round() as u32)
}

/// Resolve an optional server-relative URL against the server that served it.
///
/// A URL that cannot be resolved -- malformed, or off the server's origin,
/// which [`ServerRecord::absolute_url`] refuses -- is dropped rather than
/// failing the whole page: a missing poster is a cosmetic defect, and refusing
/// to show the library because one artwork path is unusable is not an
/// improvement.
fn absolute(record: &ServerRecord, url: Option<String>) -> Option<String> {
    url.and_then(|raw| record.absolute_url(&raw).ok())
}

/// Fixtures the catalog's tests share.
#[cfg(test)]
mod test_support {
    use super::{MediaDetail, MediaSummary};
    use crate::servers::{ServerRecord, normalize_base_url};

    /// A server to resolve relative artwork against.
    pub(super) fn record() -> ServerRecord {
        let origin = normalize_base_url("https://beam.local:8000").expect("a valid origin");
        ServerRecord::new(&origin, Some("Test"), 0)
    }

    /// Parsing the wire shape rather than hand-building the generated structs
    /// means these tests also assert the contract the server actually
    /// publishes, not just this module's arithmetic.
    fn node(json: &str) -> crate::api::types::MediaMetadata {
        serde_json::from_str(json).expect("the fixture should match the generated type")
    }

    pub(super) fn tile(json: &str) -> MediaSummary {
        MediaSummary::from_generated(node(json), &record()).expect("a known kind")
    }

    pub(super) fn detail(json: &str) -> MediaDetail {
        MediaDetail::from_generated(node(json), &record()).expect("a known kind")
    }
}
