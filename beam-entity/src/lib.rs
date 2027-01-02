//! Database entity modules
//!
//! These entities map to the database tables created by migrations.

pub mod admin_log;
pub mod app_login;
pub mod applied_nfo;
pub mod collection;
pub mod collection_movie;
pub mod credit;
pub mod device_auth;
pub mod episode;
pub mod file_chapter;
pub mod file_markers;
pub mod file_trickplay;
pub mod files;
pub mod genre;
pub mod library;
pub mod library_movie;
pub mod library_show;
pub mod link_nonce;
pub mod media_stream;
pub mod metadata_enrichment;
pub mod movie;
pub mod movie_entry;
pub mod movie_genre;
pub mod pending_auth;
pub mod person;
pub mod playback_rebuffer_count;
pub mod playback_start_count;
pub mod playback_switch_count;
pub mod season;
pub mod session;
pub mod show;
pub mod show_genre;
pub mod sidecar_subtitle;
pub mod stacks_link;
pub mod stacks_pairing;
pub mod title_report;
pub mod upload_limits;
pub mod user;
pub mod user_access_policy;
pub mod user_language_preference;
pub mod user_library_access;
pub mod watch_state;

// One name per table's `Entity`. The opt-in `pg-integration` tier
// (`beam-index/tests/pg_integration/entity.rs`) lists every entity by these to
// check each one against the migrated schema, so a default build sees no use
// of them.
pub use admin_log::Entity as AdminLog;
pub use app_login::Entity as AppLogin;
pub use applied_nfo::Entity as AppliedNfo;
pub use collection::Entity as Collection;
pub use collection_movie::Entity as CollectionMovie;
pub use credit::Entity as Credit;
pub use device_auth::Entity as DeviceAuth;
pub use episode::Entity as Episode;
pub use file_chapter::Entity as FileChapter;
pub use file_markers::Entity as FileMarker;
pub use file_markers::detection::Entity as FileMarkerDetection;
pub use file_trickplay::Entity as FileTrickplay;
pub use files::Entity as Files;
pub use genre::Entity as Genre;
pub use library::Entity as Library;
pub use library_movie::Entity as LibraryMovie;
pub use library_show::Entity as LibraryShow;
pub use link_nonce::Entity as LinkNonce;
pub use media_stream::Entity as MediaStream;
pub use metadata_enrichment::Entity as MetadataEnrichment;
pub use movie::Entity as Movie;
pub use movie_entry::Entity as MovieEntry;
pub use movie_genre::Entity as MovieGenre;
pub use pending_auth::Entity as PendingAuth;
pub use person::Entity as Person;
pub use playback_rebuffer_count::Entity as PlaybackRebufferCount;
pub use playback_start_count::Entity as PlaybackStartCount;
pub use playback_switch_count::Entity as PlaybackSwitchCount;
pub use season::Entity as Season;
pub use session::Entity as Session;
pub use show::Entity as Show;
pub use show_genre::Entity as ShowGenre;
pub use sidecar_subtitle::Entity as SidecarSubtitle;
pub use stacks_link::Entity as StacksLink;
pub use stacks_pairing::Entity as StacksPairing;
pub use title_report::Entity as TitleReport;
pub use upload_limits::Entity as UploadLimits;
pub use user::Entity as User;
pub use user_access_policy::Entity as UserAccessPolicy;
pub use user_language_preference::Entity as UserLanguagePreference;
pub use user_library_access::Entity as UserLibraryAccess;
pub use watch_state::Entity as WatchState;
