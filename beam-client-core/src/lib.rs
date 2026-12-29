//! Shared client core for Beam's native clients.
//!
//! Beam is direct-play only ([ADR-0004]), so the logic that decides *which*
//! file a device can actually decode is the substance of a native client --
//! and it is identical on every platform. This crate owns that logic once, in
//! Rust, and exposes it to Android (and later Apple and GTK) over UniFFI,
//! rather than being reimplemented per platform.
//!
//! The REST client is never hand-written. `api/openapi.json` is exported from
//! `beam-server`'s own handler annotations and lowered to Rust by spargen at
//! build time (see `build.rs`).
//!
//! This crate deliberately depends on none of `beam-domain`, `beam-index`, or
//! `beam-server`. `beam-domain` is not reusable here despite the name overlap:
//! it takes a non-optional `sea-orm` dependency and every repository trait
//! spells its error type as `sea_orm::DbErr`, so linking it would drag a
//! Postgres wire-protocol driver into an Android `.so`. `beam-index` links
//! FFmpeg, which does not cross-compile to Android. The small amount of shared
//! vocabulary is reproduced from the generated types instead.
//!
//! [ADR-0004]: ../../docs/architecture/decisions/ADR-0004-never-transcode.md

// `BeamError::UntrustedCertificate` carries the whole certificate, which makes
// the error type large enough to trip `result_large_err`. Boxing is the usual
// remedy and is not available here: UniFFI cannot express a `Box` inside an
// exported error, and it would buy nothing anyway, since the value is copied
// across the FFI boundary either way. Carrying the details inline is also what
// lets the trust prompt render from the error itself, rather than making a
// second call and racing the connection that produced it.
#![allow(clippy::result_large_err)]

/// The REST client, generated from `api/openapi.json` by spargen at build time.
///
/// Names here are derived from the spec's `operationId`s and schema names,
/// which kynos emits as bare names rather than as fully-qualified Rust paths --
/// hence `browse_media` and `MediaMetadata` rather than
/// `beam_server_routes_media_browse_media` and
/// `BeamServerModelsMediaMediaMetadata`. Two names that would collide are told
/// apart by a hash suffix: the catch-all of an enum that already lists the
/// value `unknown` is `FileIndexStatus::Unknown85da5782`.
/// Callers outside this crate should use the hand-written wrappers rather than
/// these names directly.
pub mod api {
    #![allow(clippy::all, missing_docs, unused)]
    include!(concat!(env!("OUT_DIR"), "/beam_api.rs"));
}

pub mod capability;
pub mod catalog;
pub mod client_auth;
pub mod clock;
pub mod demux;
pub mod download;
pub mod error;
pub mod ffi;
pub mod paging;
pub mod ports;
pub mod progress;
pub mod resolution;
pub mod servers;
pub mod session;
mod stored;
pub mod telemetry;
pub mod timeline;
pub mod tls;
pub mod transport;
pub mod trust;

pub use capability::{
    AudioCodec, DecoderCapability, DeviceProfile, MediaSourceView, Playability, QualityPolicy,
    RebufferDetector, RejectedSource, RejectionCause, RejectionReason, SelectionReason,
    SourceSelection, VideoCodec, select_downgrade, select_source,
};
pub use catalog::{
    AdminEvent, AdminLogEntry, AdminLogPage, AdminStatus, AdminUser, AdminUserPage, BrowseQuery,
    ContinueWatchingEntry, DeviceSession, EpisodeSummary, HistoryEntry, HistoryPage,
    LibraryChanges, LibraryFileSummary, LibrarySummary, MediaDetail, MediaKind, MediaPage,
    MediaSortField, MediaSummary, MediaTypeFilter, ScanJob, ScanJobState, SeasonSummary,
    ServerHealth, SortOrder,
};
pub use clock::{Clock, SystemClock};
pub use download::{
    DownloadPart, DownloadPlan, DownloadRecord, DownloadRequest, DownloadState, DownloadSubtitle,
    TransferReport,
};
pub use error::{BeamError, StorageError};
pub use ffi::{PlaybackHttpConfig, RebufferMonitor, RecoveryMonitor, ServerHttpConfig};
pub use paging::{CursorPager, PageAdvance};
pub use ports::kv::KeyValueStore;
pub use ports::platform_tls::{ClientIdentity, ClientKeyScheme, PlatformTls, PlatformTlsError};
pub use progress::{ProgressOutcome, ProgressQueue, ProgressThrottle, QueuedProgress};
pub use resolution::resolution_label;
pub use servers::{ServerRecord, normalize_base_url, server_id_for};
pub use session::{DeviceLoginPrompt, DeviceLoginStep, SessionEvent, SessionState, UserSummary};
pub use telemetry::{
    FailureRateRow, FailureReason, FailureStage, PlaybackTelemetrySummary, RebufferBucket,
    RebufferBucketRow, SourceSwitchRow, StartFailureCause, SwitchTrigger, TelemetryClientKind,
    TelemetryFlush, TelemetryQueue,
};
pub use timeline::{PartPosition, part_absolute_ms, part_locate};
pub use tls::{TrustDecision, install_crypto_provider};
pub use trust::{CertificateDetails, ClientCertificateProblem};

uniffi::setup_scaffolding!();

#[cfg(test)]
mod tests {
    use super::api::types::*;

    /// The catalog's `MediaMetadata` is internally tagged: a title carries
    /// `media_type` beside its fields, and the spec describes it as a `oneOf`
    /// under `discriminator: {propertyName: media_type}` with no `mapping`.
    /// The generated `Deserialize` must dispatch on the value the server sends
    /// (`movie`, `show`), not on a tag it invented (getkono/spargen#403).
    #[test]
    fn media_metadata_dispatches_on_the_media_type_the_server_sends() {
        let movie = serde_json::json!({
            "media_type": "movie",
            "id": "11111111-1111-4111-8111-111111111111",
            "title": { "original": "Arrival" },
            "genres": [],
            "ratings": {},
            "identifiers": {},
            "user_state": { "played": false, "position_secs": 0.0, "play_count": 0 },
        });
        let show = serde_json::json!({
            "media_type": "show",
            "id": "22222222-2222-4222-8222-222222222222",
            "title": { "original": "Severance" },
            "seasons": [],
            "genres": [],
            "season_count": 0,
            "episode_count": 0,
        });

        let decoded_movie: MediaMetadata = serde_json::from_value(movie).expect("movie decodes");
        let MediaMetadata::Movie(decoded_movie) = decoded_movie else {
            panic!("a movie must decode to the movie branch");
        };
        assert_eq!(decoded_movie.title.original, "Arrival");

        let decoded_show: MediaMetadata = serde_json::from_value(show).expect("show decodes");
        let MediaMetadata::Show(decoded_show) = decoded_show else {
            panic!("a show must decode to the show branch");
        };
        assert_eq!(decoded_show.title.original, "Severance");
    }

    /// A kind of title a newer server added decodes as itself, never as one of
    /// the kinds this build knows (ADR-0021).
    #[test]
    fn media_metadata_keeps_a_kind_this_build_does_not_know() {
        let concert = serde_json::json!({ "media_type": "concert", "id": "x" });
        let MediaMetadata::Unknown(title) =
            serde_json::from_value(concert).expect("an unknown kind decodes")
        else {
            panic!("an unknown kind must not decode as a known one");
        };
        assert_eq!(title.tag(), "concert");
    }

    /// A payload matching no branch must be rejected, not silently coerced
    /// into one of them: a missing tag, a known tag without its fields, and
    /// the single-key wrapper the server no longer sends (wire rule R9).
    #[test]
    fn media_metadata_rejects_an_unknown_shape() {
        for neither in [
            serde_json::json!({ "media_type": "movie", "id": "x" }),
            serde_json::json!({ "id": "11111111-1111-4111-8111-111111111111" }),
            serde_json::json!({ "Movie": {
                "id": "11111111-1111-4111-8111-111111111111",
                "title": { "original": "Arrival" },
                "genres": [],
                "user_state": { "played": false, "position_secs": 0.0, "play_count": 0 },
            }}),
        ] {
            let result: Result<MediaMetadata, _> = serde_json::from_value(neither.clone());
            assert!(result.is_err(), "{neither} must not decode");
        }
    }
}
