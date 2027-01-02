use std::path::Path;

pub mod access_policy;
pub(crate) mod access_sql;
pub mod admin_log;
pub mod applied_nfo;
pub mod catalog;
pub mod chapter;
pub mod collection;
pub mod enrichment;
pub mod file;
pub mod genre;
pub mod language_preferences;
pub mod library;
pub mod library_shape;
pub mod link_nonce;
pub mod markers;
pub mod movie;
pub mod person;
pub mod playback_telemetry;
pub mod show;
mod show_rehome;
pub mod sidecar_subtitle;
pub mod stacks_link;
pub mod stream;
pub mod title_report;
pub mod trickplay;
pub mod upload_limits;
pub mod watch_state;
pub mod watch_sync;

// SQL implementations
pub use access_policy::SqlAccessPolicyRepository;
pub use admin_log::SqlAdminLogRepository;
pub use applied_nfo::SqlAppliedNfoRepository;
pub use catalog::SqlCatalogRepository;
pub use chapter::SqlChapterRepository;
pub use collection::SqlCollectionRepository;
pub use enrichment::SqlEnrichmentStateRepository;
pub use file::SqlFileRepository;
pub use genre::SqlGenreRepository;
pub use language_preferences::SqlLanguagePreferenceRepository;
pub use library::SqlLibraryRepository;
pub use library_shape::SqlLibraryShapeRepository;
pub use link_nonce::SqlLinkNonceRepository;
pub use markers::SqlMarkerRepository;
pub use movie::SqlMovieRepository;
pub use person::SqlPersonRepository;
pub use playback_telemetry::SqlPlaybackTelemetryRepository;
pub use show::SqlShowRepository;
pub use sidecar_subtitle::SqlSidecarSubtitleRepository;
pub use stacks_link::SqlStacksLinkRepository;
pub use stream::SqlMediaStreamRepository;
pub use title_report::SqlTitleReportRepository;
pub use trickplay::SqlTrickplayRepository;
pub use upload_limits::SqlUploadLimitsRepository;
pub use watch_state::SqlWatchStateRepository;
pub use watch_sync::SqlWatchSyncRepository;

/// Whether `err` is a unique-index violation.
pub(crate) fn is_unique_violation(err: &sea_orm::DbErr) -> bool {
    matches!(
        err.sql_err(),
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
    )
}

/// The `LIKE` pattern, escaped with `\`, that matches a stored path strictly
/// beneath the directory `dir`: its text, wildcards escaped, then a
/// separator and anything. The separator keeps `/a/S1` from matching
/// `/a/S10/x.mkv`, and escaping keeps a `_` or `%` in a directory's name
/// from matching any character.
pub(crate) fn beneath_pattern(dir: &Path) -> String {
    let dir = beam_domain::utils::path_text::to_text(dir);
    let dir = dir.trim_end_matches(std::path::MAIN_SEPARATOR);
    let mut pattern = String::with_capacity(dir.len() + 2);
    for c in dir.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push(std::path::MAIN_SEPARATOR);
    pattern.push('%');
    pattern
}

#[cfg(test)]
#[path = "sql_shape_tests.rs"]
mod sql_shape_tests;
