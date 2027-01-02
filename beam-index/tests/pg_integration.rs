//! The opt-in `pg-integration` tier.
//!
//! Compiled to nothing unless `--features pg-integration` is passed, so the
//! default `cargo test --workspace` still needs no infrastructure (NFR-201).
//! Run it with:
//!
//! ```text
//! docker compose -f compose.dependencies.yaml up -d
//! mise run rust:test:pg
//! ```
//!
//! What belongs here is only what a real Postgres can tell us and the hermetic
//! tier cannot: that the shared behavioural contracts hold against the actual
//! SQL, that `ON CONFLICT` is atomic, that the foreign keys and unique indexes
//! the migrations declare are really there, and that the migrations reverse.
#![cfg(feature = "pg-integration")]

#[path = "pg_integration/access_policy.rs"]
mod access_policy;
#[path = "pg_integration/admin_log.rs"]
mod admin_log;
#[path = "pg_integration/applied_nfo.rs"]
mod applied_nfo;
#[path = "pg_integration/catalog_repository.rs"]
mod catalog_repository;
#[path = "pg_integration/chapters_trickplay.rs"]
mod chapters_trickplay;
#[path = "pg_integration/collection_repository.rs"]
mod collection_repository;
#[path = "pg_integration/enrichment_state.rs"]
mod enrichment_state;
#[path = "pg_integration/entity.rs"]
mod entity;
#[path = "pg_integration/file_repository.rs"]
mod file_repository;
#[path = "pg_integration/genre_repository.rs"]
mod genre_repository;
#[path = "pg_integration/language_preferences.rs"]
mod language_preferences;
#[path = "pg_integration/library.rs"]
mod library;
#[path = "pg_integration/library_shape.rs"]
mod library_shape;
#[path = "pg_integration/link_nonce.rs"]
mod link_nonce;
#[path = "pg_integration/markers.rs"]
mod markers;
#[path = "pg_integration/movie_repository.rs"]
mod movie_repository;
#[path = "pg_integration/person_repository.rs"]
mod person_repository;
#[path = "pg_integration/playback_telemetry.rs"]
mod playback_telemetry;
#[path = "pg_integration/schema.rs"]
mod schema;
#[path = "pg_integration/show_repository.rs"]
mod show_repository;
#[path = "pg_integration/sidecar_subtitle.rs"]
mod sidecar_subtitle;
#[path = "pg_integration/stacks_link.rs"]
mod stacks_link;
#[path = "pg_integration/stream.rs"]
mod stream;
#[path = "pg_integration/title_report.rs"]
mod title_report;
#[path = "pg_integration/upload_limits.rs"]
mod upload_limits;
#[path = "pg_integration/watch_state.rs"]
mod watch_state;

#[path = "pg_integration/watch_sync.rs"]
mod watch_sync;
