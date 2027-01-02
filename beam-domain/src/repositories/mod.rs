pub mod access_policy;
pub mod admin_log;
pub mod applied_nfo;
pub mod catalog;
pub mod chapter;
pub mod collection;
// Shared behavioural contracts, instantiated over the in-memory doubles here and
// over the SeaORM implementations in `beam-index` under `pg-integration`.
// Not `cfg`-gated: the module contains only `macro_rules!` definitions, which
// are inert until invoked, and a `#[macro_export]` inside a `cfg`-gated module
// cannot be referred to by an absolute path from within this crate.
pub mod contract;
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
pub mod sidecar_subtitle;
pub mod stacks_link;
pub mod stream;
pub mod title_report;
pub mod trickplay;
pub mod upload_limits;
pub mod watch_state;
pub mod watch_sync;

pub use access_policy::AccessPolicyRepository;
pub use admin_log::AdminLogRepository;
pub use applied_nfo::AppliedNfoRepository;
pub use catalog::CatalogRepository;
pub use chapter::ChapterRepository;
pub use collection::CollectionRepository;
pub use enrichment::EnrichmentStateRepository;
pub use file::FileRepository;
pub use genre::GenreRepository;
pub use language_preferences::LanguagePreferenceRepository;
pub use library::LibraryRepository;
pub use library_shape::LibraryShapeRepository;
pub use link_nonce::LinkNonceRepository;
pub use markers::MarkerRepository;
pub use movie::MovieRepository;
pub use person::PersonRepository;
pub use playback_telemetry::PlaybackTelemetryRepository;
pub use show::ShowRepository;
pub use sidecar_subtitle::SidecarSubtitleRepository;
pub use stacks_link::StacksLinkRepository;
pub use stream::MediaStreamRepository;
pub use title_report::TitleReportRepository;
pub use trickplay::TrickplayRepository;
pub use upload_limits::UploadLimitsRepository;
pub use watch_state::WatchStateRepository;
pub use watch_sync::WatchSyncRepository;
