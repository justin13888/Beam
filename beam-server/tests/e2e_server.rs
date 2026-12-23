//! The opt-in `e2e-server` tier (#191): the server end to end, over the
//! composed stack and a real library that changes under it.
//!
//! Compiled to nothing unless `--features e2e-server` is passed, so the
//! default `cargo test --workspace` still needs no infrastructure (NFR-201).
//! Run it with:
//!
//! ```text
//! mise run e2e:server
//! ```
//!
//! which composes Postgres and Dex and runs this binary against them. Each
//! test starts its own `beam-server` process -- the binary this package
//! builds -- over a database and a library of its own, signs in through Dex,
//! and drives the frozen `/v1` contract with the generated client the native
//! apps use. Every test ends by proving the library tree is byte-for-byte what
//! the test made it (FR-202): the server reads the source media and writes
//! nothing there.
//!
//! The harness lives in `beam-test-support`'s `e2e` module; see
//! `docs/testing.md` for what this tier is for and what it leaves out.
#![cfg(feature = "e2e-server")]

#[path = "e2e_server/common.rs"]
mod common;

#[path = "e2e_server/admin.rs"]
mod admin;
#[path = "e2e_server/artwork.rs"]
mod artwork;
// `#[ignore]`d, unlike every other case here: it dumps and restores through a
// hook only `mise run ops:backup-drill` provides (#525).
#[path = "e2e_server/backup.rs"]
mod backup;
#[path = "e2e_server/catalog.rs"]
mod catalog;
#[path = "e2e_server/download.rs"]
mod download;
#[path = "e2e_server/metadata.rs"]
mod metadata;
#[path = "e2e_server/operations.rs"]
mod operations;
#[path = "e2e_server/people.rs"]
mod people;
#[path = "e2e_server/playback.rs"]
mod playback;
#[path = "e2e_server/preferences.rs"]
mod preferences;
#[path = "e2e_server/reconciliation.rs"]
mod reconciliation;
// `scan_at_scale` is not `#[ignore]`d: it runs in the tier's full run, and so
// in every required `server-e2e` CI job, which it lengthens by about eight
// minutes. A case run only by name is a case nothing runs, and what it guards
// -- classification at scale, a bounded scan, flat memory, no panic on a
// messy tree -- regresses silently; the tier is already opt-in for local
// runs, so the cost lands on CI alone, well inside the job's timeout.
#[path = "e2e_server/scale.rs"]
mod scale;
#[path = "e2e_server/scan.rs"]
mod scan;
#[path = "e2e_server/sign_in.rs"]
mod sign_in;
#[path = "e2e_server/trickplay.rs"]
mod trickplay;
