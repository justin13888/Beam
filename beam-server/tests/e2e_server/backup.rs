//! The backup drill (#525): a database the server filled through its API is
//! dumped by the Helm chart's own backup script, restored into a fresh
//! database the way docs/operations/backup-restore.md says, migrated with
//! `beam-migration up`, and served again -- and the catalogue, the users and
//! their watch progress read back exactly as they were.
//!
//! Ignored in the tier's normal run, and run by `mise run ops:backup-drill`
//! alone: the dump and the restore happen next to the composed Postgres,
//! through `scripts/backup-drill.sh`, which that task points
//! [`DRILL_HOOK_ENV`] at. Unset, the drill fails rather than skipping.

use std::path::{Path, PathBuf};
use std::process::Command;

use beam_migration::MigratorTrait;
use beam_test_support::e2e::client::api;
use beam_test_support::e2e::database::EphemeralDatabase;
use serde_json::Value;
use uuid::Uuid;

use crate::common::{
    ADMIN_ACCOUNT, Admin, Title, VIEWER, Video, browse, continue_watching, report, show_of,
};

/// The program that dumps and restores a database beside the composed
/// Postgres: `HOOK dump DATABASE` and `HOOK restore DATABASE`.
const DRILL_HOOK_ENV: &str = "BEAM_BACKUP_DRILL_HOOK";

/// What a backup must carry, as the API reports it: the catalogue, the
/// users, and each user's progress.
#[derive(Debug, PartialEq)]
struct Snapshot {
    catalogue: Vec<Title>,
    users: Value,
    admin_shelf: Value,
    viewer_shelf: Value,
    progress: Value,
}

/// A value the generated client returned, as JSON: its types derive
/// `Serialize` but not `PartialEq`, so two reads compare this way.
fn json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("an API value serialises")
}

/// Read everything the drill compares, through the API alone.
async fn snapshot(admin: &api::Client, viewer: &api::Client, items: &[Uuid]) -> Snapshot {
    let users = admin
        .list_admin_users(None)
        .await
        .expect("list the users")
        .into_inner();
    assert!(
        !users.page_info.has_next_page,
        "the drill's users fit on one page"
    );
    let mut progress = Vec::new();
    for client in [admin, viewer] {
        for &item in items {
            let state = client
                .get_title_progress(item)
                .await
                .unwrap_or_else(|e| panic!("read the progress of {item}: {e:?}"))
                .into_inner();
            progress.push(json(&state));
        }
    }
    Snapshot {
        catalogue: browse(admin, None).await,
        users: json(&users.items),
        admin_shelf: json(&continue_watching(admin).await),
        viewer_shelf: json(&continue_watching(viewer).await),
        progress: Value::Array(progress),
    }
}

/// Run the drill hook's `action` on `database`, as the task configured it.
fn hook(action: &str, database: &EphemeralDatabase) {
    let program = std::env::var_os(DRILL_HOOK_ENV).unwrap_or_else(|| {
        panic!(
            "the backup drill dumps and restores beside the composed Postgres: set \
             {DRILL_HOOK_ENV}, or run `mise run ops:backup-drill`, which does"
        )
    });
    let status = Command::new(&program)
        .args([action, database.name()])
        .status()
        .unwrap_or_else(|e| panic!("run {} {action}: {e}", Path::new(&program).display()));
    assert!(
        status.success(),
        "{action} {} failed ({status})",
        database.name()
    );
}

/// The `beam-migration` binary built beside this test: the task builds it
/// first, into the same target directory.
fn migration_binary() -> PathBuf {
    let test = std::env::current_exe().expect("the test binary's path");
    // target/<profile>/deps/e2e_server-<hash>
    let profile = test
        .parent()
        .and_then(Path::parent)
        .expect("a test binary inside target/<profile>/deps");
    let binary = profile.join(format!("beam-migration{}", std::env::consts::EXE_SUFFIX));
    assert!(
        binary.exists(),
        "{} is missing: `mise run ops:backup-drill` builds it before the drill",
        binary.display()
    );
    binary
}

/// `beam-migration up` against `database`, as the runbook runs it.
fn migrate_up(database: &EphemeralDatabase) {
    let binary = migration_binary();
    let output = Command::new(&binary)
        .arg("up")
        .env("DATABASE_URL", database.url())
        .output()
        .unwrap_or_else(|e| panic!("run {} up: {e}", binary.display()));
    assert!(
        output.status.success(),
        "beam-migration up failed on the restored database: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
#[ignore = "needs the backup drill's hook; run by `mise run ops:backup-drill`"]
async fn a_dump_restored_into_a_fresh_database_serves_the_same_catalogue_users_and_progress() {
    let mut admin = Admin::start().await;
    let tree = &mut admin.stack.library;
    tree.add_video("films/Arrival (2016)/Arrival (2016).mp4", &Video::new(440));
    tree.add_video(
        "shows/Severance/Season 01/Severance - S01E01.mp4",
        &Video::new(550),
    );
    tree.add_video(
        "shows/Severance/Season 01/Severance - S01E02.mp4",
        &Video::new(660),
    );
    admin.add_library("Films", "films").await;
    admin.add_library("Shows", "shows").await;

    // Seeded through the API: a second user, progress for both of them, and
    // a title marked watched.
    let viewer_session = admin.stack.sign_in(VIEWER).await;
    let viewer = admin.stack.client(&viewer_session);
    let arrival = admin.title("Arrival").await.id;
    let severance = admin.title("Severance").await.id;
    let arrival_file = admin
        .api
        .get_media_sources(arrival)
        .await
        .expect("read Arrival's sources")
        .into_inner()
        .items[0]
        .file_id;
    let show = show_of(
        admin
            .api
            .get_media_detail(severance)
            .await
            .expect("read Severance")
            .into_inner(),
    );
    let first_episode = show.seasons[0].episodes[0]
        .file_id
        .into_option()
        .expect("E01 has a file");
    report(&admin.api, arrival_file, 2.5, Some(6.0)).await;
    report(&viewer, first_episode, 5.9, Some(6.0)).await;
    admin
        .api
        .mark_watched(severance)
        .await
        .expect("mark Severance watched");
    let me = admin
        .api
        .get_current_user()
        .await
        .expect("GET /v1/me")
        .into_inner();

    // Progress is kept per movie and per episode, not per show.
    let episodes: Vec<Uuid> = show.seasons[0].episodes.iter().map(|e| e.id).collect();
    assert_eq!(episodes.len(), 2);
    let titles = [arrival, episodes[0], episodes[1]];
    let before = snapshot(&admin.api, &viewer, &titles).await;
    assert_eq!(
        before.users.as_array().map(Vec::len),
        Some(2),
        "both users are stored"
    );
    assert_ne!(
        before.admin_shelf,
        Value::Array(Vec::new()),
        "the drill restores progress there is to see"
    );
    assert_ne!(before.viewer_shelf, Value::Array(Vec::new()));

    // Dumped while the server runs, as the CronJob does; restored into a
    // database nothing has touched; migrated; served.
    hook("dump", admin.stack.database());
    let restored = EphemeralDatabase::create().await;
    hook("restore", &restored);
    migrate_up(&restored);
    let pending = beam_migration::Migrator::get_pending_migrations(&restored.connect().await)
        .await
        .expect("read the restored ledger");
    assert!(
        pending.is_empty(),
        "beam-migration up left the restored database with migrations pending"
    );
    let source = admin.stack.restart_on(restored).await;
    source.drop_database().await;

    // A session is a row, so the one issued before the backup still works...
    let still = admin
        .api
        .get_current_user()
        .await
        .expect("the pre-backup session is honoured by the restored database")
        .into_inner();
    assert_eq!(still.id, me.id);
    // ...and a fresh sign-in through the IdP finds the same user, not a new
    // one.
    let fresh = admin.stack.sign_in(ADMIN_ACCOUNT).await;
    let fresh = admin.stack.client(&fresh);
    let again = fresh
        .get_current_user()
        .await
        .expect("GET /v1/me after signing in again")
        .into_inner();
    assert_eq!(
        again.id, me.id,
        "the restored user is matched by its subject"
    );

    let after = snapshot(&fresh, &viewer, &titles).await;
    assert_eq!(
        after, before,
        "the restored server reads back what was dumped"
    );

    admin.finish().await;
}
