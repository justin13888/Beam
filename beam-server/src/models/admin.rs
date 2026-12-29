//! Wire types for the admin API. These wrap beam-index's
//! `AdminEvent`/`EventLevel`/`EventCategory` and beam-domain's
//! `AdminLog`/`AdminLogLevel`/`AdminLogCategory` rather than adding
//! `serde`/`kynos` derives directly to those crates, which would pull a
//! web-framework dependency into the indexer/domain layers.
//!
//! Named without `Dto`/`Response` suffixes, per the wire conventions
//! (`routes/conventions_tests.rs`). Where a wire type shares its name with the
//! domain type it mirrors, the domain type is reached through its module.

use beam_domain::models::access::{AccessPolicy, ContentRating, LibraryAccess};
use beam_domain::models::admin_log::{self, AdminLog, AdminLogLevel};
use beam_index::services::notification::{self, EventCategory, EventLevel};
use beam_index::services::scan as index_scan;
use beam_index::services::watch_status::{PollReason, WatchMode, WatchStatusSnapshot};
use jiff::Timestamp;
use kynos::schema::unchecked::Unchecked;
use kynos::{ParamValue, Schema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::time;

/// How severe an admin event or admin log entry is. One enum for both: the
/// live event stream and the persisted log speak the same three levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema, ParamValue)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

impl From<EventLevel> for LogLevel {
    fn from(level: EventLevel) -> Self {
        match level {
            EventLevel::Info => LogLevel::Info,
            EventLevel::Warning => LogLevel::Warning,
            EventLevel::Error => LogLevel::Error,
        }
    }
}

impl From<AdminLogLevel> for LogLevel {
    fn from(level: AdminLogLevel) -> Self {
        match level {
            AdminLogLevel::Info => LogLevel::Info,
            AdminLogLevel::Warning => LogLevel::Warning,
            AdminLogLevel::Error => LogLevel::Error,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum AdminEventCategory {
    LibraryScan,
    /// A scan job's structured progress; the event carries `scan`. Sent on
    /// the live stream only, never kept in the recent-event snapshot.
    ScanProgress,
    /// What one enrichment attempt made of a title (FR-309); the event
    /// carries `enrichment`. Sent on the live stream only, never kept in the
    /// recent-event snapshot.
    Enrichment,
    System,
}

impl From<EventCategory> for AdminEventCategory {
    fn from(category: EventCategory) -> Self {
        match category {
            EventCategory::LibraryScan => AdminEventCategory::LibraryScan,
            EventCategory::ScanProgress => AdminEventCategory::ScanProgress,
            EventCategory::Enrichment => AdminEventCategory::Enrichment,
            EventCategory::System => AdminEventCategory::System,
        }
    }
}

#[derive(Clone, Debug, Serialize, Schema)]
pub struct AdminEvent {
    pub id: Uuid,
    /// When the event happened.
    pub occurred_at: Timestamp,
    pub level: LogLevel,
    pub category: AdminEventCategory,
    pub message: String,
    pub library_id: Option<Uuid>,
    pub library_name: Option<String>,
    /// The scan job a `scan_progress` event reports on; `null` on every
    /// other category.
    pub scan: Option<ScanEvent>,
    /// The title an `enrichment` event reports on; `null` on every other
    /// category.
    pub enrichment: Option<crate::models::enrichment::EnrichmentEvent>,
}

impl From<notification::AdminEvent> for AdminEvent {
    fn from(event: notification::AdminEvent) -> Self {
        let notification::AdminEvent {
            id,
            timestamp,
            level,
            category,
            message,
            library_id,
            library_name,
            scan,
            enrichment,
        } = event;
        Self {
            id,
            occurred_at: time::timestamp(timestamp),
            level: level.into(),
            category: category.into(),
            message,
            library_id,
            library_name,
            scan: scan.map(ScanEvent::from),
            enrichment: enrichment.map(crate::models::enrichment::EnrichmentEvent::from),
        }
    }
}

// ── Scan jobs (issue #181) ──────────────────────────────────────────────────

/// What started a scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum ScanTrigger {
    /// An administrator asked for it.
    Manual,
    /// The scan of every library when the server starts.
    Startup,
    /// The periodic backstop rescan.
    Periodic,
    /// The library has just started being polled rather than watched.
    NewlyPolled,
    /// The library has just been created.
    Created,
}

impl From<index_scan::ScanTrigger> for ScanTrigger {
    fn from(trigger: index_scan::ScanTrigger) -> Self {
        match trigger {
            index_scan::ScanTrigger::Manual => ScanTrigger::Manual,
            index_scan::ScanTrigger::Startup => ScanTrigger::Startup,
            index_scan::ScanTrigger::Periodic => ScanTrigger::Periodic,
            index_scan::ScanTrigger::NewlyPolled => ScanTrigger::NewlyPolled,
            index_scan::ScanTrigger::Created => ScanTrigger::Created,
        }
    }
}

/// Where a scan job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum ScanState {
    /// Waiting for the library -- another scan, or a watcher event, holds it.
    Queued,
    /// Walking the library.
    Running,
    /// Finished; `progress` is final.
    Succeeded,
    /// Stopped: `failure` says why.
    Failed,
}

impl From<index_scan::ScanState> for ScanState {
    fn from(state: index_scan::ScanState) -> Self {
        match state {
            index_scan::ScanState::Queued => ScanState::Queued,
            index_scan::ScanState::Running => ScanState::Running,
            index_scan::ScanState::Succeeded => ScanState::Succeeded,
            index_scan::ScanState::Failed => ScanState::Failed,
        }
    }
}

/// A scan's per-file counts so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct ScanProgress {
    /// Files the walk found to index; absent until the walk has finished.
    pub total_count: Option<u64>,
    /// Files handled so far, whatever became of them.
    pub processed_count: u64,
    /// Files indexed for the first time.
    pub added_count: u64,
    /// Indexed files whose content changed, or which probed at last.
    pub changed_count: u64,
    /// Indexed files found as they were.
    pub unchanged_count: u64,
    /// Files still being written, left for a later visit.
    pub deferred_count: u64,
    /// Files that could not be processed.
    pub failed_count: u64,
    /// Files no longer on disk, newly marked missing.
    pub marked_missing_count: u64,
    /// Missing files that came back.
    pub restored_count: u64,
    /// Files found at a new path -- moved or renamed -- that kept their
    /// row, and with it their id, progress and title.
    pub relinked_count: u64,
    /// Files missing for the whole grace period, removed.
    pub purged_count: u64,
}

impl From<index_scan::ScanProgress> for ScanProgress {
    fn from(progress: index_scan::ScanProgress) -> Self {
        let index_scan::ScanProgress {
            total,
            processed,
            added,
            changed,
            unchanged,
            deferred,
            failed,
            marked_missing,
            restored,
            relinked,
            purged,
        } = progress;
        Self {
            total_count: total,
            processed_count: processed,
            added_count: added,
            changed_count: changed,
            unchanged_count: unchanged,
            deferred_count: deferred,
            failed_count: failed,
            marked_missing_count: marked_missing,
            restored_count: restored,
            relinked_count: relinked,
            purged_count: purged,
        }
    }
}

/// One scan of one library. A library has at most one queued or running
/// scan; the latest is kept until the server restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct ScanJob {
    pub id: uuid::Uuid,
    pub library_id: uuid::Uuid,
    pub trigger: ScanTrigger,
    pub state: ScanState,
    pub queued_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub progress: ScanProgress,
    /// Why a failed scan failed. Names no filesystem path.
    pub failure: Option<String>,
}

impl From<index_scan::ScanJob> for ScanJob {
    fn from(job: index_scan::ScanJob) -> Self {
        let index_scan::ScanJob {
            id,
            library_id,
            trigger,
            state,
            queued_at,
            started_at,
            finished_at,
            progress,
            failure,
        } = job;
        Self {
            id,
            library_id,
            trigger: trigger.into(),
            state: state.into(),
            queued_at: time::timestamp(queued_at),
            started_at: started_at.map(time::timestamp),
            finished_at: finished_at.map(time::timestamp),
            progress: progress.into(),
            failure,
        }
    }
}

/// Which moment of a scan an event reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum ScanPhase {
    Started,
    /// Sent at most once a second while the scan walks the library.
    Progress,
    Completed,
    Failed,
}

impl From<index_scan::ScanPhase> for ScanPhase {
    fn from(phase: index_scan::ScanPhase) -> Self {
        match phase {
            index_scan::ScanPhase::Started => ScanPhase::Started,
            index_scan::ScanPhase::Progress => ScanPhase::Progress,
            index_scan::ScanPhase::Completed => ScanPhase::Completed,
            index_scan::ScanPhase::Failed => ScanPhase::Failed,
        }
    }
}

/// The scan job a `scan_progress` event reports on (FR-208).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct ScanEvent {
    pub job_id: uuid::Uuid,
    pub phase: ScanPhase,
    pub progress: ScanProgress,
}

impl From<index_scan::ScanEvent> for ScanEvent {
    fn from(event: index_scan::ScanEvent) -> Self {
        let index_scan::ScanEvent {
            job_id,
            phase,
            progress,
        } = event;
        Self {
            job_id,
            phase: phase.into(),
            progress: progress.into(),
        }
    }
}

/// What part of the server wrote an admin log entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema, ParamValue)]
#[serde(rename_all = "snake_case")]
pub enum AdminLogCategory {
    /// Library scanning and indexing.
    LibraryScan,
    /// The server itself.
    System,
    /// Sign-in and sessions.
    Auth,
    /// Metadata enrichment.
    Enrichment,
}

impl From<admin_log::AdminLogCategory> for AdminLogCategory {
    fn from(category: admin_log::AdminLogCategory) -> Self {
        match category {
            admin_log::AdminLogCategory::LibraryScan => AdminLogCategory::LibraryScan,
            admin_log::AdminLogCategory::System => AdminLogCategory::System,
            admin_log::AdminLogCategory::Auth => AdminLogCategory::Auth,
            admin_log::AdminLogCategory::Enrichment => AdminLogCategory::Enrichment,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Schema)]
pub struct AdminLogEntry {
    pub id: Uuid,
    pub level: LogLevel,
    pub category: AdminLogCategory,
    pub message: String,
    /// Structured context an operator can read, whose shape depends on the
    /// event that produced it.
    ///
    /// `Unchecked` because it genuinely is unconstrained: a scan failure and an
    /// enrichment failure put different keys here. Kynos refuses a bare
    /// `serde_json::Value` in a described type -- the schema would be `true`,
    /// which is a claim the document cannot check -- and this wrapper says so
    /// out loud instead, annotating the property `x-kynos-unchecked`. It is
    /// `#[serde(transparent)]`, so the bytes on the wire are unchanged.
    pub details: Option<Unchecked<serde_json::Value>>,
    pub created_at: Timestamp,
}

impl From<AdminLog> for AdminLogEntry {
    fn from(log: AdminLog) -> Self {
        let AdminLog {
            id,
            level,
            category,
            message,
            details,
            created_at,
        } = log;
        Self {
            id,
            level: level.into(),
            category: category.into(),
            message,
            details: details.map(Unchecked),
            created_at: time::timestamp(created_at),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct CreateLibraryRequest {
    pub name: String,
    pub root_path: String,
}

/// One page of the operational log, newest first: what
/// `GET /v1/admin/logs` returns.
///
/// Pass `page_info.end_cursor` as `after`, with the same filters, for the next
/// page.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminLogConnection {
    pub items: Vec<AdminLogEntry>,
    pub page_info: crate::models::search::PageInfo,
    /// Every entry that matches the filters, across all pages.
    pub total: u64,
}

/// The most recent admin events, oldest first: what `GET /v1/admin/events`
/// returns.
///
/// A snapshot of the events the server keeps in memory, not a paged list: it
/// carries no cursors and `has_previous_page` is always `false`.
/// `has_next_page` is `true` when older events were left out to keep to
/// `first`.
#[derive(Debug, Serialize, Schema)]
pub struct AdminEventConnection {
    pub items: Vec<AdminEvent>,
    /// No cursors; `has_next_page` says whether older events exist.
    pub page_info: crate::models::search::PageInfo,
}

// ── Admin user management (issue #85) ────────────────────────────────────────

/// One user row in the admin users tab. `is_admin` is informational and
/// read-only here: admin is derived from the IdP-asserted claim on every
/// login, so there is deliberately no endpoint to change it.
#[derive(Clone, Debug, Serialize, Deserialize, Schema)]
pub struct AdminUser {
    pub id: Uuid,
    pub display_name: String,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub is_admin: bool,
    /// Local moderation switch (see `PATCH /v1/admin/users/{id}`): a disabled
    /// user cannot log in and their sessions are revoked on disable.
    pub disabled: bool,
    pub created_at: Timestamp,
}

impl From<beam_auth::utils::models::User> for AdminUser {
    fn from(user: beam_auth::utils::models::User) -> Self {
        let beam_auth::utils::models::User {
            id,
            oidc_issuer: _,
            oidc_subject: _,
            email,
            display_name,
            avatar_url,
            is_admin,
            disabled,
            created_at,
            updated_at: _,
        } = user;
        Self {
            id,
            display_name,
            email,
            avatar_url,
            is_admin,
            disabled,
            created_at: time::timestamp(created_at),
        }
    }
}

/// One page of user accounts, oldest first: what `GET /v1/admin/users`
/// returns.
///
/// Pass `page_info.end_cursor` as `after` for the next page.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminUserConnection {
    pub items: Vec<AdminUser>,
    pub page_info: crate::models::search::PageInfo,
    /// Total number of users across all pages.
    pub total: u64,
}

/// Body of `PATCH /v1/admin/users/{id}`. `disabled` is the only mutable
/// field: `is_admin` is IdP-claim-driven (recomputed at every login), so a
/// local toggle would be silently overwritten and is deliberately absent.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct UpdateAdminUserRequest {
    pub disabled: bool,
}

// ── Per-user access (issue #263) ─────────────────────────────────────────────

/// An age band content ratings are grouped into, youngest first: the unit a
/// user's maximum content rating is set in. Each takes the certifications
/// for that audience -- `all_ages` takes `G`, `TV-Y` and `TV-G`;
/// `older_children` `TV-Y7`; `parental_guidance` `PG` and `TV-PG`; `teen`
/// `PG-13` and `TV-14`; `mature` `R` and `TV-MA`; `adult` `NC-17` -- and
/// another country's by the youngest age each is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum ContentRatingBand {
    AllAges,
    OlderChildren,
    ParentalGuidance,
    Teen,
    Mature,
    Adult,
}

impl From<ContentRating> for ContentRatingBand {
    fn from(band: ContentRating) -> Self {
        match band {
            ContentRating::AllAges => Self::AllAges,
            ContentRating::OlderChildren => Self::OlderChildren,
            ContentRating::ParentalGuidance => Self::ParentalGuidance,
            ContentRating::Teen => Self::Teen,
            ContentRating::Mature => Self::Mature,
            ContentRating::Adult => Self::Adult,
        }
    }
}

impl From<ContentRatingBand> for ContentRating {
    fn from(band: ContentRatingBand) -> Self {
        match band {
            ContentRatingBand::AllAges => Self::AllAges,
            ContentRatingBand::OlderChildren => Self::OlderChildren,
            ContentRatingBand::ParentalGuidance => Self::ParentalGuidance,
            ContentRatingBand::Teen => Self::Teen,
            ContentRatingBand::Mature => Self::Mature,
            ContentRatingBand::Adult => Self::Adult,
        }
    }
}

/// What one user may see: the body of `PUT /v1/admin/users/{id}/access`,
/// and what `GET` answers. A user nobody restricted sees every library with
/// no maximum rating.
///
/// A title the user may not see answers every route as one that does not
/// exist, and is never listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct UserAccess {
    /// Whether the user sees every library, those created later included.
    /// When `true`, `library_ids` is empty.
    pub all_libraries: bool,
    /// The libraries the user sees when `all_libraries` is `false`, in no
    /// particular order; empty sees none.
    pub library_ids: Vec<Uuid>,
    /// The highest band the user sees; absent for no maximum. Under a
    /// maximum, a title whose certification falls in no band -- or that has
    /// none yet -- is hidden.
    pub max_content_rating: Option<ContentRatingBand>,
}

impl From<AccessPolicy> for UserAccess {
    fn from(policy: AccessPolicy) -> Self {
        let AccessPolicy {
            libraries,
            max_rating,
        } = policy;
        let (all_libraries, library_ids) = match libraries {
            LibraryAccess::All => (true, Vec::new()),
            LibraryAccess::Only(granted) => (false, granted.into_iter().collect()),
        };
        Self {
            all_libraries,
            library_ids,
            max_content_rating: max_rating.map(ContentRatingBand::from),
        }
    }
}

// ── Admin system status (issue #85) ──────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminStatusCounts {
    pub users: u64,
    pub libraries: u64,
    pub files: u64,
}

/// Metadata-enrichment queue overview: row counts per state.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct EnrichmentQueueCounts {
    pub pending: u64,
    pub enriched: u64,
    pub unmatched: u64,
    pub failed: u64,
}

impl From<beam_domain::models::enrichment::EnrichmentStatusCounts> for EnrichmentQueueCounts {
    fn from(counts: beam_domain::models::enrichment::EnrichmentStatusCounts) -> Self {
        let beam_domain::models::enrichment::EnrichmentStatusCounts {
            pending,
            enriched,
            unmatched,
            failed,
        } = counts;
        Self {
            pending,
            enriched,
            unmatched,
            failed,
        }
    }
}

/// One recent library-scan admin log entry, slimmed to what the system
/// status tab renders.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct RecentScan {
    pub level: LogLevel,
    pub message: String,
    /// When the entry was logged.
    pub created_at: Timestamp,
}

impl From<AdminLog> for RecentScan {
    fn from(log: AdminLog) -> Self {
        let AdminLog {
            id: _,
            level,
            category: _,
            message,
            details: _,
            created_at,
        } = log;
        Self {
            level: level.into(),
            message,
            created_at: time::timestamp(created_at),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminStatus {
    /// Whole seconds since the server process built its state.
    pub uptime_secs: u64,
    /// Server crate version (`CARGO_PKG_VERSION`).
    pub version: String,
    pub counts: AdminStatusCounts,
    pub enrichment: EnrichmentQueueCounts,
    /// Whether each metadata provider this server has is configured
    /// (FR-307), in the order enrichment asks them: a title only an
    /// unconfigured provider could match stays un-enriched.
    pub metadata_providers: Vec<crate::models::enrichment::MetadataProviderStatus>,
    /// Most recent `library_scan` admin log entries, newest first.
    pub recent_scans: Vec<RecentScan>,
    /// How the filesystem watcher observes each library.
    pub watcher: WatcherStatus,
}

/// How a library's changes reach the index between full rescans.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryWatchMode {
    /// Native change events (inotify on Linux, FSEvents on macOS).
    Native,
    /// A walk of the library every `BEAM_WATCH_POLL_INTERVAL_SECS`.
    Polling,
    /// Not watched: the watcher is off, or registering the library failed.
    /// Only the periodic rescan (`BEAM_SCAN_INTERVAL_SECS`) sees its changes.
    Unwatched,
}

/// Why a library is polled rather than natively watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryPollReason {
    /// The root is on a network filesystem (NFS, SMB/CIFS, FUSE, ...), where
    /// changes made by other hosts raise no native event.
    NetworkFilesystem,
    /// Watching it natively hit the OS watch limit.
    WatchLimitReached,
    /// The native watcher could not be created.
    NativeUnavailable,
}

impl From<PollReason> for LibraryPollReason {
    fn from(reason: PollReason) -> Self {
        match reason {
            PollReason::NetworkFilesystem => Self::NetworkFilesystem,
            PollReason::WatchLimitReached => Self::WatchLimitReached,
            PollReason::NativeUnavailable => Self::NativeUnavailable,
        }
    }
}

/// One library's watch state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct LibraryWatch {
    pub library_id: uuid::Uuid,
    pub mode: LibraryWatchMode,
    /// Set exactly when `mode` is `polling`.
    pub poll_reason: Option<LibraryPollReason>,
}

/// The filesystem watcher's state, for the admin system-status tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct WatcherStatus {
    /// Whether the filesystem watcher runs (`BEAM_WATCH_ENABLED`).
    pub enabled: bool,
    /// Whether a native watch has hit the OS watch limit since the server
    /// started. The libraries affected are polled; raising the limit
    /// (`fs.inotify.max_user_watches` on Linux) and restarting watches them
    /// natively again.
    pub watch_limit_reached: bool,
    /// The Linux per-user inotify watch limit (`fs.inotify.max_user_watches`),
    /// `null` where it cannot be read.
    pub watch_limit_count: Option<u64>,
    /// Every library, in the order the library list returns them.
    pub libraries: Vec<LibraryWatch>,
}

impl WatcherStatus {
    /// Join the watcher's snapshot with the libraries that exist. A library
    /// the watcher has no entry for is `unwatched`; an entry for a library
    /// that no longer exists is dropped.
    pub fn from_snapshot(
        snapshot: WatchStatusSnapshot,
        library_ids: impl IntoIterator<Item = uuid::Uuid>,
    ) -> Self {
        let WatchStatusSnapshot {
            enabled,
            limit_reached,
            max_user_watches,
            libraries,
        } = snapshot;
        let libraries = library_ids
            .into_iter()
            .map(|library_id| {
                let (mode, poll_reason) = match libraries.get(&library_id) {
                    Some(WatchMode::Native) => (LibraryWatchMode::Native, None),
                    Some(WatchMode::Polling(reason)) => {
                        (LibraryWatchMode::Polling, Some((*reason).into()))
                    }
                    None => (LibraryWatchMode::Unwatched, None),
                };
                LibraryWatch {
                    library_id,
                    mode,
                    poll_reason,
                }
            })
            .collect();
        Self {
            enabled,
            watch_limit_reached: limit_reached,
            watch_limit_count: max_user_watches,
            libraries,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    /// Every field of the wire event is destructured, so a field added to it
    /// without being mapped here fails to compile rather than going unchecked.
    #[test]
    fn admin_event_maps_all_fields() {
        use beam_domain::models::enrichment::{
            EnrichmentStatus as DomainEnrichmentStatus, EnrichmentTargetId,
        };

        let occurred_at = chrono::Utc::now();
        let event = notification::AdminEvent {
            id: Uuid::from_u128(1),
            timestamp: occurred_at,
            level: EventLevel::Warning,
            category: EventCategory::Enrichment,
            message: "enrichment finished".to_string(),
            library_id: Some(Uuid::from_u128(2)),
            library_name: Some("Movies".to_string()),
            scan: None,
            enrichment: Some(notification::EnrichmentEvent {
                target: EnrichmentTargetId::Show(Uuid::from_u128(3)),
                title: Some("Show".to_string()),
                status: DomainEnrichmentStatus::Unmatched,
                matched_ref: Some("tmdb:9".to_string()),
                error: Some("no candidate".to_string()),
            }),
        };
        let AdminEvent {
            id,
            occurred_at: wire_occurred_at,
            level,
            category,
            message,
            library_id,
            library_name,
            scan,
            enrichment,
        } = AdminEvent::from(event);
        assert_eq!(id, Uuid::from_u128(1));
        assert_eq!(wire_occurred_at, time::timestamp(occurred_at));
        assert_eq!(level, LogLevel::Warning);
        assert_eq!(category, AdminEventCategory::Enrichment);
        assert_eq!(message, "enrichment finished");
        assert_eq!(library_id, Some(Uuid::from_u128(2)));
        assert_eq!(library_name.as_deref(), Some("Movies"));
        assert!(scan.is_none(), "an enrichment event carries no scan");
        assert_eq!(
            enrichment,
            Some(crate::models::enrichment::EnrichmentEvent {
                media_id: Uuid::from_u128(3),
                kind: crate::models::search::TitleKind::Show,
                title: Some("Show".to_string()),
                status: crate::models::enrichment::EnrichmentStatus::Unmatched,
                matched_ref: Some("tmdb:9".to_string()),
                error: Some("no candidate".to_string()),
            })
        );
    }

    #[test]
    fn every_log_level_and_category_round_trips_as_a_query_value() {
        use crate::models::param_value_contract::assert_param_value_round_trips;
        assert_param_value_round_trips::<LogLevel>();
        assert_param_value_round_trips::<AdminLogCategory>();
    }

    /// An admin log category is spelled on the wire exactly as it is stored:
    /// both are what an operator filters and reads, and the web client
    /// compares them as strings. Derived from the entity's own column values,
    /// so neither side is restated here.
    #[test]
    fn every_admin_log_category_is_spelled_on_the_wire_as_it_is_stored() {
        use sea_orm::{ActiveEnum, Iterable};

        for stored in beam_entity::admin_log::AdminLogCategory::iter() {
            let column = stored.to_value();
            let wire = AdminLogCategory::from(admin_log::AdminLogCategory::from(stored));
            assert_eq!(
                serde_json::to_value(wire).expect("serializes"),
                serde_json::Value::String(column.clone()),
                "{column} is spelled differently on the wire"
            );
        }
    }

    #[test]
    fn admin_log_entry_carries_the_typed_category_and_level() {
        let log = AdminLog {
            id: Uuid::new_v4(),
            level: AdminLogLevel::Error,
            category: admin_log::AdminLogCategory::Enrichment,
            message: "match failed".to_string(),
            details: None,
            created_at: chrono::Utc::now(),
        };
        let entry = serde_json::to_value(AdminLogEntry::from(log)).expect("serializes");
        assert_eq!(entry["category"], "enrichment");
        assert_eq!(entry["level"], "error");
        assert_eq!(entry["message"], "match failed");
    }

    #[test]
    fn watcher_status_joins_the_snapshot_with_the_libraries_that_exist() {
        let native = Uuid::from_u128(1);
        let polled = Uuid::from_u128(2);
        let unwatched = Uuid::from_u128(3);
        let deleted = Uuid::from_u128(4);
        let snapshot = WatchStatusSnapshot {
            enabled: true,
            limit_reached: true,
            max_user_watches: Some(8192),
            libraries: [
                (native, WatchMode::Native),
                (polled, WatchMode::Polling(PollReason::WatchLimitReached)),
                (deleted, WatchMode::Native),
            ]
            .into_iter()
            .collect(),
        };

        let status = WatcherStatus::from_snapshot(snapshot, [unwatched, polled, native]);

        assert!(status.enabled);
        assert!(status.watch_limit_reached);
        assert_eq!(status.watch_limit_count, Some(8192));
        assert_eq!(
            status.libraries,
            vec![
                LibraryWatch {
                    library_id: unwatched,
                    mode: LibraryWatchMode::Unwatched,
                    poll_reason: None,
                },
                LibraryWatch {
                    library_id: polled,
                    mode: LibraryWatchMode::Polling,
                    poll_reason: Some(LibraryPollReason::WatchLimitReached),
                },
                LibraryWatch {
                    library_id: native,
                    mode: LibraryWatchMode::Native,
                    poll_reason: None,
                },
            ],
            "library order is preserved, a missing entry is unwatched, and a deleted library is dropped"
        );
    }
}
