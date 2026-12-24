//! Scans as a job (#181): creating a library starts its first scan (FR-213),
//! `POST .../scan` answers `202` with the job and runs it in the background,
//! the job is polled to its end, and a second scan of a library already being
//! scanned is refused with `409` rather than queued behind it.

use beam_test_support::e2e::client::api;

use crate::common::{Admin, VIEWER, Video, assert_refused};

/// How many filler files make a scan last long enough to be asked for while
/// it runs: the request follows the creation at once, and each filler is
/// read whole, hashed and probed before the scan can finish.
const SLOW_FILES: u64 = 4;
/// Each one's size: a hole, so it costs no disk. Small enough that the
/// suite's own SHA-256 record of the tree stays cheap in a debug build.
const SLOW_FILE_BYTES: u64 = 32 << 20;

/// A library is scanned as soon as it is created, and a scan is a job:
/// observed through `GET .../scan` until it finishes, and exclusive per
/// library -- a scan asked for while one runs is a `409`, and the running one
/// is the one that finishes. Once it has, a scan is accepted with `202`.
#[tokio::test]
async fn a_new_library_s_first_scan_is_a_polled_job_and_a_concurrent_one_is_refused() {
    let mut admin = Admin::start().await;
    admin
        .stack
        .library
        .add_video("films/Arrival (2016).mp4", &Video::new(440));
    for n in 0..SLOW_FILES {
        admin
            .stack
            .library
            .write_sparse(format!("films/Filler {n} (2001).mkv"), SLOW_FILE_BYTES);
    }
    let library = admin.create_library("Films", "films").await;

    // Registered before the creation answered: readable at once.
    let job = admin
        .api
        .get_library_scan(library)
        .await
        .expect("read the first scan")
        .into_inner();
    assert_eq!(job.library_id, library);
    assert_eq!(job.trigger, api::types::ScanTrigger::Created);

    // Asked for at once, while the first is still reading its files.
    assert_refused(
        "a scan of a library being scanned",
        409,
        admin.api.scan_library(library).await,
    );

    let finished = admin.first_scan(library).await;
    assert_eq!(finished.id, job.id, "the refused request replaced nothing");
    assert_eq!(
        finished.state,
        api::types::ScanState::Succeeded,
        "{:?}",
        finished.failure
    );
    let api::types::ScanProgress {
        total_count,
        processed_count,
        added_count,
        failed_count,
        ..
    } = finished.progress;
    assert_eq!(total_count, (1 + SLOW_FILES).into());
    assert_eq!(processed_count, 1 + SLOW_FILES);
    assert_eq!(
        (added_count, failed_count),
        (1 + SLOW_FILES, 0),
        "every file is indexed, the filler as a file no probe could read"
    );
    assert!(finished.started_at.is_value() && finished.finished_at.is_value());

    // Once it has finished, the library can be scanned again.
    let again = admin.scan(library).await;
    assert_ne!(again.id, job.id, "a new scan is a new job");

    admin.finish().await;
}

/// Only an administrator scans: a user Dex signs in outside the admin group
/// is refused. The 404s for an unknown or never-scanned library are the
/// handler's alone and are proven without a stack (`admin_tests`); what only
/// this tier shows is admin rights decided by the IdP's claim.
#[tokio::test]
async fn a_scan_is_refused_to_a_user_outside_the_admin_group() {
    let mut admin = Admin::start().await;
    admin.stack.library.create_dir("films");
    let library = admin.add_library("Films", "films").await;

    let viewer = admin.stack.client(&admin.stack.sign_in(VIEWER).await);
    assert_refused(
        "a viewer starting a scan",
        403,
        viewer.scan_library(library).await,
    );
    assert_refused(
        "a viewer reading a scan",
        403,
        viewer.get_library_scan(library).await,
    );

    admin.finish().await;
}
