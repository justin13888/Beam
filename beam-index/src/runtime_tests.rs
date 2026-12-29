//! Tests for the background indexing tasks.
//!
//! These were previously untestable: the loops took concrete types, built
//! their own `RealClock`, and the spawn handles were dropped on the floor. All
//! three are injected or returned now, so the tests below assert *when* the
//! indexer is called -- the actual behaviour of this module -- with no wall
//! clock involved.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use beam_domain::models::{CreateLibrary, Library};
use beam_domain::repositories::LibraryRepository;
use beam_domain::repositories::library::in_memory::InMemoryLibraryRepository;
use beam_domain::services::TestClock;

use super::*;
use crate::services::watcher::{FsEvent, InMemoryFsWatcher, WatchError};
use std::path::Path;

/// Records every call the loops make, so a test can assert on ordering and
/// counts rather than on a fake's internals.
#[derive(Debug, Default)]
struct RecordingIndexer {
    scans: AtomicU32,
    /// Every single-library scan, in order.
    library_scans: std::sync::Mutex<Vec<Uuid>>,
    reconciled: std::sync::Mutex<Vec<(Uuid, PathBuf, FsEventKind)>>,
    library_repo: Arc<InMemoryLibraryRepository>,
    /// When set, `scan_all_libraries` fails -- the loop must survive it.
    fail_scans: bool,
    /// When set, every scan panics -- the loops must survive that too.
    panic_scans: bool,
    /// When set, `scan_all_libraries` holds until a permit is added, so a
    /// test can act while a full scan is in progress.
    scan_gate: Option<Arc<tokio::sync::Semaphore>>,
    /// Full scans started and not yet finished.
    scans_in_flight: AtomicU32,
    /// Single-library scans that started while a full scan was in progress.
    overlapping_library_scans: std::sync::Mutex<Vec<Uuid>>,
    /// When set, each full scan records what this watcher had registered
    /// when the scan started.
    watcher: Option<Arc<InMemoryFsWatcher>>,
    watched_at_scan_start: std::sync::Mutex<Vec<Vec<Uuid>>>,
    /// What started each full scan, in order.
    triggers: std::sync::Mutex<Vec<ScanTrigger>>,
    /// Paths whose next reconcile is deferred by the given delay -- once.
    defer_once: std::sync::Mutex<HashMap<PathBuf, Duration>>,
    /// Paths whose next reconcile fails -- once.
    fail_once: std::sync::Mutex<HashSet<PathBuf>>,
    /// Paths whose next reconcile panics -- once.
    panic_once: std::sync::Mutex<HashSet<PathBuf>>,
    /// How many of the next library listings fail.
    failing_listings: Arc<AtomicU32>,
    /// Where a test records the files a scan deferred.
    scan_deferrals: Arc<ScanDeferrals>,
    /// Every `library_changed` published, in order.
    changed_libraries: std::sync::Mutex<Vec<Uuid>>,
}

/// The library store, whose next `failing` listings fail (NFR-205).
#[derive(Debug)]
struct FlakyListings {
    inner: Arc<InMemoryLibraryRepository>,
    failing: Arc<AtomicU32>,
}

#[async_trait::async_trait]
impl LibraryRepository for FlakyListings {
    async fn find_all(&self) -> Result<Vec<Library>, sea_orm::DbErr> {
        let failed = self
            .failing
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        if failed {
            return Err(sea_orm::DbErr::Custom("the database is down".to_string()));
        }
        self.inner.find_all().await
    }
    async fn find_by_id(&self, id: Uuid) -> Result<Option<Library>, sea_orm::DbErr> {
        self.inner.find_by_id(id).await
    }
    async fn create(
        &self,
        create: beam_domain::models::CreateLibrary,
    ) -> Result<Library, sea_orm::DbErr> {
        self.inner.create(create).await
    }
    async fn count_files(&self, library_id: Uuid) -> Result<u64, sea_orm::DbErr> {
        self.inner.count_files(library_id).await
    }
    async fn count_titles(
        &self,
        library_id: Uuid,
    ) -> Result<beam_domain::models::LibraryTitleCounts, sea_orm::DbErr> {
        self.inner.count_titles(library_id).await
    }
    async fn update_scan_progress(
        &self,
        library_id: Uuid,
        started_at: Option<chrono::DateTime<chrono::Utc>>,
        finished_at: Option<chrono::DateTime<chrono::Utc>>,
        file_count: Option<i32>,
    ) -> Result<(), sea_orm::DbErr> {
        self.inner
            .update_scan_progress(library_id, started_at, finished_at, file_count)
            .await
    }
    async fn delete(&self, id: Uuid) -> Result<(), sea_orm::DbErr> {
        self.inner.delete(id).await
    }
    async fn count(&self) -> Result<u64, sea_orm::DbErr> {
        self.inner.count().await
    }
}

impl RecordingIndexer {
    fn scan_count(&self) -> u32 {
        self.scans.load(Ordering::SeqCst)
    }

    fn reconciled(&self) -> Vec<(Uuid, PathBuf, FsEventKind)> {
        self.reconciled.lock().unwrap().clone()
    }

    fn library_scans(&self) -> Vec<Uuid> {
        self.library_scans.lock().unwrap().clone()
    }

    fn changed_libraries(&self) -> Vec<Uuid> {
        self.changed_libraries.lock().unwrap().clone()
    }

    fn overlapping_library_scans(&self) -> Vec<Uuid> {
        self.overlapping_library_scans.lock().unwrap().clone()
    }

    fn watched_at_scan_start(&self) -> Vec<Vec<Uuid>> {
        self.watched_at_scan_start.lock().unwrap().clone()
    }

    fn triggers(&self) -> Vec<ScanTrigger> {
        self.triggers.lock().unwrap().clone()
    }

    /// Fail the next reconcile of `path`.
    fn fail_next(&self, path: &str) {
        self.fail_once.lock().unwrap().insert(PathBuf::from(path));
    }

    /// Panic in the next reconcile of `path`.
    fn panic_next(&self, path: &str) {
        self.panic_once.lock().unwrap().insert(PathBuf::from(path));
    }

    /// Defer the next reconcile of `path` by `delay`.
    fn defer_next(&self, path: &str, delay: Duration) {
        self.defer_once
            .lock()
            .unwrap()
            .insert(PathBuf::from(path), delay);
    }

    /// Store a library called `name` rooted at `root`, as an administrator
    /// creating it would.
    async fn store(&self, name: &str, root: &str) -> Library {
        self.library_repo
            .create(CreateLibrary {
                name: name.to_string(),
                root_path: PathBuf::from(root),
                description: None,
            })
            .await
            .unwrap()
    }

    async fn delete(&self, library_id: Uuid) {
        self.library_repo.delete(library_id).await.unwrap();
    }
}

#[async_trait::async_trait]
impl BackgroundIndexer for RecordingIndexer {
    async fn scan_all_libraries(&self, trigger: ScanTrigger) -> Result<u32, IndexError> {
        self.triggers.lock().unwrap().push(trigger);
        if let Some(watcher) = &self.watcher {
            self.watched_at_scan_start
                .lock()
                .unwrap()
                .push(watcher.watched_libraries());
        }
        self.scans_in_flight.fetch_add(1, Ordering::SeqCst);
        self.scans.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.scan_gate {
            // Returned on drop, so once opened the gate stays open.
            drop(gate.acquire().await.unwrap());
        }
        self.scans_in_flight.fetch_sub(1, Ordering::SeqCst);
        assert!(!self.panic_scans, "a scripted panic in a full scan");
        if self.fail_scans {
            return Err(IndexError::LibraryNotFound);
        }
        Ok(0)
    }

    async fn scan_library(&self, library_id: Uuid) -> Result<u32, IndexError> {
        if self.scans_in_flight.load(Ordering::SeqCst) > 0 {
            self.overlapping_library_scans
                .lock()
                .unwrap()
                .push(library_id);
        }
        self.library_scans.lock().unwrap().push(library_id);
        assert!(!self.panic_scans, "a scripted panic in a library's scan");
        Ok(0)
    }

    async fn reconcile_path(
        &self,
        library_id: Uuid,
        path: PathBuf,
        kind: FsEventKind,
    ) -> Result<ReconcileOutcome, IndexError> {
        let deferred = self.defer_once.lock().unwrap().remove(&path);
        let fails = self.fail_once.lock().unwrap().remove(&path);
        let panics = self.panic_once.lock().unwrap().remove(&path);
        self.reconciled
            .lock()
            .unwrap()
            .push((library_id, path, kind));
        assert!(!panics, "a scripted panic in a reconcile");
        if fails {
            return Err(IndexError::LibraryNotFound);
        }
        Ok(match deferred {
            Some(retry_after) => ReconcileOutcome::Deferred { retry_after },
            None => ReconcileOutcome::Done,
        })
    }

    fn scan_deferrals(&self) -> Arc<ScanDeferrals> {
        self.scan_deferrals.clone()
    }

    fn library_changed(&self, library_id: Uuid) {
        self.changed_libraries.lock().unwrap().push(library_id);
    }
}

impl RecordingIndexer {
    /// The library store the watch refresher is handed, failing the
    /// listings [`Self::failing_listings`] says to.
    fn libraries(&self) -> Arc<dyn LibraryRepository> {
        Arc::new(FlakyListings {
            inner: self.library_repo.clone(),
            failing: self.failing_listings.clone(),
        })
    }
}

fn config(scan_interval_secs: u64, watch_debounce_ms: u64) -> BackgroundIndexingConfig {
    BackgroundIndexingConfig {
        scan_interval_secs,
        watch_debounce_ms,
        watch_poll_interval_secs: 300,
    }
}

/// Yield until `condition` holds, or fail after a generous deadline.
///
/// The watcher calls run on the blocking pool, on another thread, so a fixed
/// number of yields is not enough to be sure one has finished; the deadline
/// only bounds a hang and never orders anything. The `TestClock` never
/// advances on its own, so this cannot mask a missing `advance`.
async fn until(label: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if condition() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("timed out waiting for: {label}");
}

#[tokio::test]
async fn the_startup_scan_runs_once_without_waiting_for_the_interval() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        None,
        clock.clone(),
        config(3600, 2000),
    );
    until("the startup scan", || indexer.scan_count() == 1).await;
    until("the maintenance loop to sleep", || {
        clock.waiter_count() == 1
    })
    .await;

    assert_eq!(
        indexer.scan_count(),
        1,
        "the startup scan must not wait for the rescan interval, and runs once"
    );

    tasks.periodic_maintenance.abort();
}

#[tokio::test]
async fn the_periodic_rescan_fires_once_per_interval_and_not_before() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        None,
        clock.clone(),
        config(3600, 2000),
    );
    until("the startup scan", || indexer.scan_count() == 1).await;
    // The maintenance loop then parks on its first sleep.
    until("the maintenance loop to sleep", || {
        clock.waiter_count() == 1
    })
    .await;

    assert_eq!(indexer.scan_count(), 1, "only the startup scan so far");

    clock.advance(Duration::from_secs(3599));
    until("the loop to re-park", || clock.waiter_count() == 1).await;
    assert_eq!(
        indexer.scan_count(),
        1,
        "one second short of the interval must not trigger a rescan"
    );

    clock.advance(Duration::from_secs(1));
    until("the first rescan", || indexer.scan_count() == 2).await;

    clock.advance(Duration::from_secs(3600));
    until("the second rescan", || indexer.scan_count() == 3).await;

    tasks.periodic_maintenance.abort();
}

#[tokio::test]
async fn the_startup_scan_and_the_rescans_say_what_started_them() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        None,
        clock.clone(),
        config(60, 2000),
    );
    until("the startup scan", || indexer.scan_count() == 1).await;
    until("the maintenance loop to sleep", || {
        clock.waiter_count() == 1
    })
    .await;
    clock.advance(Duration::from_secs(60));
    until("the first rescan", || indexer.scan_count() == 2).await;

    assert_eq!(
        indexer.triggers(),
        vec![ScanTrigger::Startup, ScanTrigger::Periodic]
    );

    tasks.periodic_maintenance.abort();
}

#[tokio::test]
async fn a_failing_rescan_does_not_stop_the_loop() {
    let indexer = Arc::new(RecordingIndexer {
        fail_scans: true,
        ..Default::default()
    });
    let clock = Arc::new(TestClock::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        None,
        clock.clone(),
        config(60, 2000),
    );
    until("the startup scan", || indexer.scan_count() == 1).await;
    until("the maintenance loop to sleep", || {
        clock.waiter_count() == 1
    })
    .await;

    clock.advance(Duration::from_secs(60));
    until("the first (failing) rescan", || indexer.scan_count() == 2).await;
    clock.advance(Duration::from_secs(60));
    until("a further rescan after the failure", || {
        indexer.scan_count() == 3
    })
    .await;

    tasks.periodic_maintenance.abort();
}

#[tokio::test]
async fn libraries_are_watched_once_each_and_new_ones_picked_up_next_cycle() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());

    let first = indexer.store("first", "/videos/first").await;

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(60, 2000),
    );
    until("the first watch registration", || {
        watcher.watched_libraries() == vec![first.id]
    })
    .await;

    // A library created after startup is registered on the next cycle, and the
    // already-watched one is not registered twice.
    let second = indexer.store("second", "/videos/second").await;
    until("the maintenance loop and the poller to sleep", || {
        clock.waiter_count() == 2
    })
    .await;
    clock.advance(Duration::from_secs(60));

    until("the second watch registration", || {
        watcher.watched_libraries() == vec![first.id, second.id]
    })
    .await;

    tasks.abort();
}

#[tokio::test]
async fn a_burst_of_events_for_one_path_reconciles_once_after_the_debounce() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );

    for kind in [
        FsEventKind::Created,
        FsEventKind::Modified,
        FsEventKind::Modified,
    ] {
        watcher.emit(FsEvent {
            library_id,
            path: PathBuf::from("/videos/first/a.mkv"),
            kind,
        });
    }

    // Three sleepers: the maintenance interval, the poll interval and the
    // debounce window.
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    assert!(
        indexer.reconciled().is_empty(),
        "nothing is reconciled while the debounce window is still open"
    );

    clock.advance(Duration::from_millis(2000));
    until("the coalesced reconcile", || {
        indexer.reconciled().len() == 1
    })
    .await;

    let reconciled = indexer.reconciled();
    assert_eq!(reconciled[0].0, library_id);
    assert_eq!(reconciled[0].1, PathBuf::from("/videos/first/a.mkv"));
    assert_eq!(
        reconciled[0].2,
        FsEventKind::Modified,
        "the last kind in the burst wins"
    );

    tasks.abort();
}

/// The debounce window is the configured one exactly: a millisecond short of
/// it nothing is reconciled, and at it the burst is.
#[tokio::test]
async fn a_burst_is_held_for_exactly_the_debounce_window() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    watcher.emit(FsEvent {
        library_id: Uuid::new_v4(),
        path: PathBuf::from("/videos/a.mkv"),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() >= 3).await;

    clock.advance(Duration::from_millis(1999));
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        indexer.reconciled().is_empty(),
        "a millisecond short of the window, the burst is still held"
    );

    clock.advance(Duration::from_millis(1));
    until("the reconcile at the window's end", || {
        indexer.reconciled().len() == 1
    })
    .await;

    tasks.abort();
}

/// A reconcile that fails is reported and dropped -- the periodic rescan is
/// its backstop -- and the consumer goes on to the next event.
#[tokio::test]
async fn a_failed_reconcile_does_not_stop_the_consumer() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();
    indexer.fail_next("/videos/broken.mkv");
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );

    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/broken.mkv"),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    clock.advance(Duration::from_millis(2000));
    until("the failing reconcile", || indexer.reconciled().len() == 1).await;
    until("the consumer to wait again", || clock.waiter_count() == 2).await;

    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/next.mkv"),
        kind: FsEventKind::Created,
    });
    until("the next debounce window to open", || {
        clock.waiter_count() >= 3
    })
    .await;
    clock.advance(Duration::from_millis(2000));
    until("the next event's reconcile", || {
        indexer.reconciled().len() == 2
    })
    .await;
    assert_eq!(
        indexer
            .reconciled()
            .into_iter()
            .map(|(_, path, _)| path)
            .collect::<Vec<_>>(),
        [
            PathBuf::from("/videos/broken.mkv"),
            PathBuf::from("/videos/next.mkv")
        ],
        "the failed event is not retried"
    );

    tasks.abort();
}

/// A reconcile that panics costs its own event only (issue #629): the rest of
/// its batch is reconciled, and the consumer goes on to the next event.
#[tokio::test]
async fn a_panicking_reconcile_does_not_stop_the_consumer() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let broken_library = Uuid::new_v4();
    let sound_library = Uuid::new_v4();
    indexer.panic_next("/videos/broken.mkv");
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    let created = |library_id: Uuid, path: &str| FsEvent {
        library_id,
        path: PathBuf::from(path),
        kind: FsEventKind::Created,
    };

    watcher.emit(created(broken_library, "/videos/broken.mkv"));
    watcher.emit(created(sound_library, "/shows/sound.mkv"));
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    clock.advance(Duration::from_millis(2000));
    until("the batch's reconciles", || indexer.reconciled().len() == 2).await;
    until("the consumer to wait again", || clock.waiter_count() == 2).await;
    assert_eq!(
        indexer.changed_libraries(),
        [sound_library],
        "only the event that was reconciled changed its library"
    );

    watcher.emit(created(broken_library, "/videos/next.mkv"));
    until("the next debounce window to open", || {
        clock.waiter_count() >= 3
    })
    .await;
    clock.advance(Duration::from_millis(2000));
    until("the next event's reconcile", || {
        indexer.reconciled().len() == 3
    })
    .await;

    tasks.abort();
}

/// Scans that panic end neither background loop (issue #629): a panicking
/// startup scan still releases the poller, whose own scan of a newly polled
/// library may panic too, and the rescans come round as before.
#[tokio::test]
async fn panicking_scans_stop_neither_the_poller_nor_the_rescans() {
    let indexer = Arc::new(RecordingIndexer {
        panic_scans: true,
        ..Default::default()
    });
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let demoted = indexer.store("big", "/videos/big").await;
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(300, 2000),
    );
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert_eq!(indexer.scan_count(), 1, "the startup scan");

    watcher.demote_on_next_poll(demoted.id);
    clock.advance(Duration::from_secs(300));
    until("the demoted library's scan", || {
        indexer.library_scans() == [demoted.id]
    })
    .await;
    until("the first rescan", || indexer.scan_count() == 2).await;
    until("both loops to sleep again", || clock.waiter_count() == 2).await;

    clock.advance(Duration::from_secs(300));
    until("the second poll", || watcher.poll_count() == 2).await;
    until("the second rescan", || indexer.scan_count() == 3).await;

    tasks.abort();
}

/// A watcher whose event stream the test closes: [`FsWatcher::next_event`]
/// answers what was emitted, then `None` once [`Self::close`] has run.
#[derive(Debug)]
struct ClosableWatcher {
    sender: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<FsEvent>>>,
    receiver: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<FsEvent>>,
}

impl ClosableWatcher {
    fn new() -> Self {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        Self {
            sender: std::sync::Mutex::new(Some(sender)),
            receiver: tokio::sync::Mutex::new(receiver),
        }
    }

    fn emit(&self, path: &str) {
        let sender = self.sender.lock().unwrap();
        sender
            .as_ref()
            .expect("not closed yet")
            .send(FsEvent {
                library_id: Uuid::nil(),
                path: PathBuf::from(path),
                kind: FsEventKind::Created,
            })
            .unwrap();
    }

    fn close(&self) {
        self.sender.lock().unwrap().take();
    }
}

#[async_trait::async_trait]
impl FsWatcher for ClosableWatcher {
    fn watch_library(&self, _library_id: Uuid, _root: &Path) -> Result<WatchMode, WatchError> {
        Ok(WatchMode::Native)
    }

    fn unwatch_library(&self, _library_id: Uuid) -> Result<(), WatchError> {
        Ok(())
    }

    fn poll_once(&self) -> Vec<Uuid> {
        Vec::new()
    }

    fn registered_libraries(&self) -> Vec<Uuid> {
        Vec::new()
    }

    async fn next_event(&self) -> Option<FsEvent> {
        self.receiver.lock().await.recv().await
    }
}

/// The consumer stops once the watcher closes, wherever it is waiting: for
/// a first event, inside a burst's debounce window -- whose events it
/// reconciles before stopping, without waiting the window out -- and with
/// a deferred event still to retry, which is dropped. The clock never
/// moves, so only the close can end it.
#[tokio::test]
async fn the_consumer_stops_when_the_watcher_closes() {
    struct Case {
        name: &'static str,
        emitted: &'static [&'static str],
        deferred: Option<&'static str>,
        reconciled: &'static [&'static str],
    }
    let cases = [
        Case {
            name: "waiting for a first event",
            emitted: &[],
            deferred: None,
            reconciled: &[],
        },
        Case {
            name: "inside a burst's debounce window",
            emitted: &["/videos/a.mkv", "/videos/b.mkv"],
            deferred: None,
            reconciled: &["/videos/a.mkv", "/videos/b.mkv"],
        },
        Case {
            name: "with a deferred event to retry",
            emitted: &["/videos/a.mkv"],
            deferred: Some("/videos/a.mkv"),
            reconciled: &["/videos/a.mkv"],
        },
    ];
    for Case {
        name,
        emitted,
        deferred,
        reconciled,
    } in cases
    {
        let indexer = Arc::new(RecordingIndexer::default());
        if let Some(path) = deferred {
            indexer.defer_next(path, Duration::from_secs(30));
        }
        let clock = Arc::new(TestClock::new());
        let watcher = Arc::new(ClosableWatcher::new());
        for path in emitted {
            watcher.emit(path);
        }
        watcher.close();

        tokio::time::timeout(
            Duration::from_secs(10),
            run_watch_consumer(
                watcher,
                indexer.clone(),
                indexer.scan_deferrals.attach(),
                clock.clone(),
                Duration::from_millis(2000),
            ),
        )
        .await
        .unwrap_or_else(|_| panic!("{name}: the consumer stops"));

        let mut paths: Vec<PathBuf> = indexer
            .reconciled()
            .into_iter()
            .map(|(_, path, _)| path)
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            reconciled.iter().map(PathBuf::from).collect::<Vec<_>>(),
            "{name}"
        );
    }
}

/// An event the indexer defers -- a scan holds its library, or its file is
/// still being written -- is handed back once the delay has passed on the
/// injected clock, and not before.
#[tokio::test]
async fn a_deferred_event_is_retried_once_its_delay_has_passed() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();
    indexer.defer_next("/videos/a.mkv", Duration::from_secs(30));

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/a.mkv"),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    clock.advance(Duration::from_millis(2000));
    until("the first, deferred reconcile", || {
        indexer.reconciled().len() == 1
    })
    .await;
    // The maintenance interval, the poll interval and the retry.
    until("the consumer to wait for the retry", || {
        clock.waiter_count() >= 3
    })
    .await;

    clock.advance(Duration::from_secs(29));
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        indexer.reconciled().len(),
        1,
        "a second short of the delay, the event is still held"
    );

    clock.advance(Duration::from_secs(1));
    until("the retry", || indexer.reconciled().len() == 2).await;
    assert_eq!(
        indexer.reconciled()[1],
        (
            library_id,
            PathBuf::from("/videos/a.mkv"),
            FsEventKind::Created
        ),
        "the retry is the event that was deferred"
    );

    tasks.abort();
}

/// A burst of reconciles in one library is one `library_changed` per
/// debounce window (issue #454); a library whose only reconcile was deferred
/// or failed changed nothing, so it is not announced until a retry finishes.
#[tokio::test]
async fn a_burst_of_reconciles_announces_each_changed_library_once_per_window() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let (films, shows, music) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    indexer.defer_next("/shows/a.mkv", Duration::from_secs(30));
    indexer.fail_next("/music/a.mkv");

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    let emit = |library_id: Uuid, path: &str| {
        watcher.emit(FsEvent {
            library_id,
            path: PathBuf::from(path),
            kind: FsEventKind::Created,
        });
    };
    for path in ["/films/a.mkv", "/films/b.mkv", "/films/c.mkv"] {
        emit(films, path);
    }
    emit(shows, "/shows/a.mkv");
    emit(music, "/music/a.mkv");
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    assert!(indexer.changed_libraries().is_empty());

    clock.advance(Duration::from_millis(2000));
    until("the window's reconciles", || {
        indexer.reconciled().len() == 5
    })
    .await;
    until("the window's announcement", || {
        !indexer.changed_libraries().is_empty()
    })
    .await;
    assert_eq!(
        indexer.changed_libraries(),
        vec![films],
        "three reconciles in one library are one announcement, and the \
         deferred and failed libraries changed nothing"
    );

    // A second window is a second announcement for the same library.
    emit(films, "/films/d.mkv");
    until("the next debounce window to open", || {
        clock.waiter_count() >= 4
    })
    .await;
    clock.advance(Duration::from_millis(2000));
    until("the second announcement", || {
        indexer.changed_libraries().len() == 2
    })
    .await;
    assert_eq!(indexer.changed_libraries(), vec![films, films]);

    // The deferred reconcile finishing is what announces its library.
    clock.advance(Duration::from_secs(30));
    until("the retry's announcement", || {
        indexer.changed_libraries().len() == 3
    })
    .await;
    assert_eq!(indexer.changed_libraries()[2], shows);

    tasks.abort();
}

/// End to end over the real indexer (issue #454): a file copied into a
/// `TempDir` library is reconciled by the watch consumer through a real
/// `LocalIndexService`, and the library is then read as changed through the
/// notification service that service publishes to -- the one the server's
/// change feed reads.
#[tokio::test]
async fn a_reconcile_on_the_real_indexer_is_read_through_its_notification_service() {
    use crate::services::hash::{HashConfig, LocalHashService};
    use crate::services::index::test_harness::{IndexServiceBuilder, IndexStores};
    use crate::services::media_info::LocalMediaInfoService;
    use crate::services::notification::{
        ChangedLibraries, InMemoryNotificationService, NotificationService,
    };
    use beam_domain::repositories::FileRepository;

    let dir = tempfile::TempDir::new().unwrap();
    let stores = IndexStores::wired();
    let library = stores
        .library_repo
        .create(CreateLibrary {
            name: "Films".to_string(),
            root_path: dir.path().to_path_buf(),
            description: None,
        })
        .await
        .unwrap();
    let notifications = Arc::new(InMemoryNotificationService::new());
    let indexer = Arc::new(
        IndexServiceBuilder::new()
            .stores(&stores)
            .hash_service(Arc::new(LocalHashService::new(HashConfig::default())))
            .media_info(Arc::new(LocalMediaInfoService::default()))
            .notifications(notifications.clone())
            .build(),
    );
    let before = notifications.library_changes(None).cursor;

    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        stores.library_repo.clone(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    // The startup scan holds the library; an event reconciled under it would
    // be deferred, so the file is copied in only once the scan has finished
    // and the maintenance loop and the poller both sleep on the clock.
    until("the startup scan to finish", || clock.waiter_count() >= 2).await;
    assert!(
        stores
            .library_repo
            .find_by_id(library.id)
            .await
            .unwrap()
            .unwrap()
            .last_scan_finished_at
            .is_some(),
        "the startup scan of the empty library finished"
    );

    let path = dir.path().join("Heat.1995.mkv");
    std::fs::write(&path, b"not really a movie").unwrap();
    watcher.emit(FsEvent {
        library_id: library.id,
        path: path.clone(),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    assert_eq!(
        notifications.library_changes(Some(before)).changed,
        ChangedLibraries::Only(vec![]),
        "nothing is announced before the window's reconcile"
    );

    clock.advance(Duration::from_millis(2000));
    until("the reconcile's announcement", || {
        notifications.library_changes(Some(before)).changed != ChangedLibraries::Only(vec![])
    })
    .await;
    assert_eq!(
        notifications.library_changes(Some(before)).changed,
        ChangedLibraries::Only(vec![library.id])
    );
    assert!(
        stores
            .file_repo
            .find_by_path(&path)
            .await
            .unwrap()
            .is_some(),
        "the announced reconcile indexed the copied file"
    );

    tasks.abort();
}

/// The consumer's queue is visible as gauges (issue #457): a path is
/// pending while it is debounced, and deferred once the indexer defers it
/// until its retry reconciles it. The spawned tasks run on this
/// current-thread runtime, so the local recorder sees what they emit.
#[tokio::test]
async fn the_pending_and_deferred_paths_are_gauged() {
    use crate::test_metrics::MetricsCapture;

    let capture = MetricsCapture::new();
    let _recorder = capture.install();
    let gauge = |name| capture.snapshot().gauge(name, &[]);
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();
    indexer.defer_next("/videos/a.mkv", Duration::from_secs(30));

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    for path in ["/videos/a.mkv", "/videos/b.mkv"] {
        watcher.emit(FsEvent {
            library_id,
            path: PathBuf::from(path),
            kind: FsEventKind::Created,
        });
    }
    until("both paths to be debounced", || {
        gauge("beam_watcher_pending_paths") == Some(2.0)
    })
    .await;

    clock.advance(Duration::from_millis(2000));
    until("the batch to be reconciled, one path deferred", || {
        indexer.reconciled().len() == 2
            && gauge("beam_watcher_pending_paths") == Some(0.0)
            && gauge("beam_watcher_deferred_paths") == Some(1.0)
    })
    .await;

    until("the consumer to wait for the retry", || {
        clock.waiter_count() >= 3
    })
    .await;
    clock.advance(Duration::from_secs(30));
    until("the retry to empty the deferred paths", || {
        indexer.reconciled().len() == 3 && gauge("beam_watcher_deferred_paths") == Some(0.0)
    })
    .await;

    tasks.abort();
}

/// A file a scan deferred as still being written is reconciled once the
/// scan's delay has passed on the injected clock, with no watcher event and
/// no second scan (issue #453).
#[tokio::test]
async fn a_file_a_scan_deferred_is_reconciled_once_its_delay_has_passed() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    // The maintenance interval and the poll interval.
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    indexer.scan_deferrals.record(
        library_id,
        PathBuf::from("/videos/a.mkv"),
        Duration::from_secs(30),
    );
    until("the consumer to wait for the retry", || {
        clock.waiter_count() == 3
    })
    .await;

    clock.advance(Duration::from_secs(29));
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        indexer.reconciled().is_empty(),
        "a second short of the delay, the file is still held"
    );

    clock.advance(Duration::from_secs(1));
    until("the retry", || indexer.reconciled().len() == 1).await;
    assert_eq!(
        indexer.reconciled(),
        vec![(
            library_id,
            PathBuf::from("/videos/a.mkv"),
            FsEventKind::Modified
        )],
    );
    assert_eq!(indexer.scan_count(), 1, "only the startup scan ran");

    tasks.abort();
}

/// A watcher event already kept for a path a scan then defers stays as it
/// was: its own kind, at its own time.
#[tokio::test]
async fn a_scan_deferral_leaves_a_kept_event_for_the_same_path_alone() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();
    indexer.defer_next("/videos/a.mkv", Duration::from_secs(60));

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/a.mkv"),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() == 3).await;
    clock.advance(Duration::from_millis(2000));
    until("the first, deferred reconcile", || {
        indexer.reconciled().len() == 1
    })
    .await;
    until("the consumer to wait for the retry", || {
        clock.waiter_count() == 3
    })
    .await;

    indexer.scan_deferrals.record(
        library_id,
        PathBuf::from("/videos/a.mkv"),
        Duration::from_secs(5),
    );
    // Taking the deferral wakes the consumer, which parks on the same retry
    // again. `TestClock` keeps the abandoned wait registered until the clock
    // passes it, so parking again makes four waiters.
    until("the consumer to park again", || clock.waiter_count() == 4).await;
    clock.advance(Duration::from_secs(5));
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        indexer.reconciled().len(),
        1,
        "the kept event's delay, not the scan's, decides"
    );

    clock.advance(Duration::from_secs(55));
    until("the retry", || indexer.reconciled().len() == 2).await;
    assert_eq!(
        indexer.reconciled()[1],
        (
            library_id,
            PathBuf::from("/videos/a.mkv"),
            FsEventKind::Created
        ),
        "the retry is the watcher's event"
    );

    tasks.abort();
}

/// A fresh event for a path whose last event was deferred replaces it: the
/// path is reconciled as the fresh event says, and the old one is dropped.
#[tokio::test]
async fn a_fresh_event_replaces_a_deferred_one_for_the_same_path() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();
    indexer.defer_next("/videos/a.mkv", Duration::from_secs(30));

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/a.mkv"),
        kind: FsEventKind::Created,
    });
    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    clock.advance(Duration::from_millis(2000));
    until("the deferred reconcile", || indexer.reconciled().len() == 1).await;
    until("the consumer to wait for the retry", || {
        clock.waiter_count() >= 3
    })
    .await;

    watcher.emit(FsEvent {
        library_id,
        path: PathBuf::from("/videos/a.mkv"),
        kind: FsEventKind::Removed,
    });
    until("the fresh event's debounce window", || {
        clock.waiter_count() >= 4
    })
    .await;
    clock.advance(Duration::from_millis(2000));
    until("the fresh reconcile", || indexer.reconciled().len() == 2).await;
    assert_eq!(indexer.reconciled()[1].2, FsEventKind::Removed);

    clock.advance(Duration::from_secs(60));
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        indexer.reconciled().len(),
        2,
        "the replaced event is never retried"
    );

    tasks.abort();
}

#[tokio::test]
async fn events_for_different_paths_in_one_burst_each_reconcile() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let library_id = Uuid::new_v4();

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );

    for name in ["a.mkv", "b.mkv"] {
        watcher.emit(FsEvent {
            library_id,
            path: PathBuf::from(format!("/videos/first/{name}")),
            kind: FsEventKind::Created,
        });
    }

    until("the debounce window to open", || clock.waiter_count() >= 3).await;
    clock.advance(Duration::from_millis(2000));
    until("both reconciles", || indexer.reconciled().len() == 2).await;

    let mut paths: Vec<PathBuf> = indexer.reconciled().into_iter().map(|r| r.1).collect();
    paths.sort();
    assert_eq!(
        paths,
        vec![
            PathBuf::from("/videos/first/a.mkv"),
            PathBuf::from("/videos/first/b.mkv"),
        ],
        "coalescing is per path, not per burst"
    );

    tasks.abort();
}

// ── Watch lifecycle and newly polled libraries (issue #186) ─────────────────

/// A library is watched the moment it is created and unwatched the moment
/// it is deleted, not at the next maintenance cycle (issue #180).
#[tokio::test]
async fn library_creation_and_deletion_reach_the_watcher_at_once() {
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let watches = LibraryWatches::new(Some(watcher.clone()));
    let kept = library("kept", "/videos/kept");
    let created = library("created", "/videos/created");
    watches.library_created(&kept).await;

    watches.library_created(&created).await;
    assert_eq!(watcher.watched_libraries(), vec![kept.id, created.id]);

    watches.library_deleted(created.id).await;
    assert_eq!(watcher.watched_libraries(), vec![kept.id]);
}

/// A library the hook registered is not registered a second time by the
/// maintenance cycle's refresh, which asks the watcher what it holds.
#[tokio::test]
async fn a_library_the_hook_registered_is_not_registered_again_by_the_refresh() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let watches = LibraryWatches::new(Some(watcher.clone()));
    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        watches.watcher(),
        clock.clone(),
        config(60, 2000),
    );
    until("the maintenance loop and the poller to sleep", || {
        clock.waiter_count() == 2
    })
    .await;

    let created = indexer.store("created", "/videos/created").await;
    watches.library_created(&created).await;
    clock.advance(Duration::from_secs(60));
    until("the next cycle to finish", || clock.waiter_count() == 2).await;

    assert_eq!(watcher.watched_libraries(), vec![created.id]);
    tasks.abort();
}

#[tokio::test]
async fn deleted_libraries_are_unwatched_on_the_next_cycle() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let kept = indexer.store("kept", "/videos/kept").await;
    let deleted = indexer.store("deleted", "/videos/deleted").await;

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(60, 2000),
    );
    until("both libraries to be watched", || {
        let mut watched = watcher.watched_libraries();
        watched.sort();
        let mut expected = vec![kept.id, deleted.id];
        expected.sort();
        watched == expected
    })
    .await;

    indexer.delete(deleted.id).await;
    until("the maintenance loop and the poller to sleep", || {
        clock.waiter_count() == 2
    })
    .await;
    clock.advance(Duration::from_secs(60));

    until("the deleted library to be unwatched", || {
        watcher.watched_libraries() == vec![kept.id]
    })
    .await;

    tasks.abort();
}

#[tokio::test]
async fn a_library_recreated_at_a_deleted_ones_root_is_watched_under_its_new_id() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let original = indexer.store("Movies", "/videos/movies").await;

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(60, 2000),
    );
    until("the original to be watched", || {
        watcher.watched_libraries() == vec![original.id]
    })
    .await;

    // Deleted and registered again at the same path between two cycles.
    indexer.delete(original.id).await;
    let recreated = indexer.store("Movies", "/videos/movies").await;
    until("the maintenance loop and the poller to sleep", || {
        clock.waiter_count() == 2
    })
    .await;
    clock.advance(Duration::from_secs(60));

    until("only the re-created library to be watched", || {
        watcher.watched_libraries() == vec![recreated.id]
    })
    .await;

    tasks.abort();
}

/// The startup scan waits for the watches, and nothing scans a single library
/// alongside it (issue #186 review, D1).
///
/// A polled library's changes are measured against the snapshot taken when
/// it is registered. Registering it before the startup scan starts means that
/// scan covers everything the snapshot misses, so the library needs no scan of
/// its own; registering it alongside the scan scanned it twice at once.
#[tokio::test]
async fn the_startup_scan_starts_after_the_watches_and_no_library_scan_overlaps_it() {
    use crate::services::watch_status::PollReason;

    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let indexer = Arc::new(RecordingIndexer {
        scan_gate: Some(gate.clone()),
        watcher: Some(watcher.clone()),
        ..Default::default()
    });
    let native = indexer.store("local", "/videos/local").await;
    let polled = indexer.store("share", "/mnt/share").await;
    watcher.register_as(polled.id, WatchMode::Polling(PollReason::NetworkFilesystem));

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    until("the startup scan to start", || indexer.scan_count() == 1).await;
    // The maintenance task is in the scan and the consumer waits on events, so
    // a sleeper here could only be the poller -- which must wait on the startup
    // scan, not on its interval. The poller was spawned first, so it has parked
    // by now on whichever it waits for.
    assert_eq!(
        clock.waiter_count(),
        0,
        "the poller waits for the startup scan before it starts its interval"
    );

    let mut watched_at_start = indexer.watched_at_scan_start()[0].clone();
    watched_at_start.sort();
    let mut expected = vec![native.id, polled.id];
    expected.sort();
    assert_eq!(
        watched_at_start, expected,
        "every library is registered before the startup scan starts"
    );

    // While the startup scan runs, the native library hits the watch limit and
    // a poll interval passes: the demotion must wait for the scan.
    watcher.demote_on_next_poll(native.id);
    clock.advance(Duration::from_secs(300));
    assert_eq!(
        watcher.poll_count(),
        0,
        "nothing is polled during the startup scan"
    );

    gate.add_permits(1);
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    clock.advance(Duration::from_secs(300));
    until("the demoted library's scan", || {
        indexer.library_scans() == vec![native.id]
    })
    .await;

    assert_eq!(
        indexer.overlapping_library_scans(),
        Vec::<Uuid>::new(),
        "no single-library scan ran alongside the startup scan"
    );
    assert_eq!(
        indexer.library_scans(),
        vec![native.id],
        "the library polled from the start is covered by the startup scan"
    );

    tasks.abort();
}

#[tokio::test]
async fn a_library_registered_as_polled_after_startup_is_scanned_once() {
    use crate::services::watch_status::PollReason;

    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(60, 2000),
    );
    until("the maintenance loop and the poller to sleep", || {
        clock.waiter_count() == 2
    })
    .await;

    let polled = indexer.store("share", "/mnt/share").await;
    watcher.register_as(polled.id, WatchMode::Polling(PollReason::NetworkFilesystem));
    clock.advance(Duration::from_secs(60));
    until("the polled library's scan", || {
        indexer.library_scans() == vec![polled.id]
    })
    .await;
    until("the maintenance loop to re-park", || {
        clock.waiter_count() == 2
    })
    .await;

    // A later cycle registers nothing new, so nothing is scanned again.
    clock.advance(Duration::from_secs(60));
    until("the next periodic rescan", || indexer.scan_count() == 3).await;
    until("the maintenance loop to re-park", || {
        clock.waiter_count() == 2
    })
    .await;
    assert_eq!(
        indexer.library_scans(),
        vec![polled.id],
        "only the polled library, and only once"
    );

    tasks.abort();
}

/// A library the watcher drops because it could not move it to the poller is
/// registered again on the next cycle, not left unwatched until a restart
/// (issue #186 review, D2).
#[tokio::test]
async fn a_library_whose_demotion_failed_is_watched_again_next_cycle() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let lost = indexer.store("big", "/videos/big").await;

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(600, 2000),
    );
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert_eq!(watcher.watched_libraries(), vec![lost.id]);

    watcher.fail_demotion_on_next_poll(lost.id);
    clock.advance(Duration::from_secs(300));
    until("the failed demotion to deregister it", || {
        watcher.watched_libraries().is_empty()
    })
    .await;
    until("both loops to sleep", || clock.waiter_count() == 2).await;

    clock.advance(Duration::from_secs(300));
    until("the next maintenance cycle to watch it again", || {
        watcher.watched_libraries() == vec![lost.id]
    })
    .await;

    tasks.abort();
}

/// A watch refresh that cannot list the libraries changes nothing -- no
/// watch is dropped for a library it could not see -- and the next cycle
/// registers what it missed.
#[tokio::test]
async fn a_refresh_that_cannot_list_the_libraries_is_retried_next_cycle() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let first = indexer.store("first", "/videos/first").await;
    indexer.failing_listings.store(1, Ordering::SeqCst);

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(600, 2000),
    );
    until("the startup scan", || indexer.scan_count() == 1).await;
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert!(
        watcher.watched_libraries().is_empty(),
        "the failed listing registered nothing"
    );

    clock.advance(Duration::from_secs(600));
    until("the next cycle to watch it", || {
        watcher.watched_libraries() == vec![first.id]
    })
    .await;

    // A listing failing while the library is watched does not unwatch it.
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    indexer.failing_listings.store(1, Ordering::SeqCst);
    clock.advance(Duration::from_secs(600));
    until("the failing refresh to run", || {
        indexer.failing_listings.load(Ordering::SeqCst) == 0
    })
    .await;
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert_eq!(watcher.watched_libraries(), vec![first.id]);

    tasks.abort();
}

/// A library whose watch could not be registered is left unregistered, and
/// the next cycle tries it again; the libraries beside it are watched.
#[tokio::test]
async fn a_library_that_could_not_be_watched_is_tried_again_next_cycle() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let refused = indexer.store("refused", "/videos/refused").await;
    let fine = indexer.store("fine", "/videos/fine").await;
    watcher.fail_next_watch(refused.id);

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(600, 2000),
    );
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert_eq!(watcher.watched_libraries(), vec![fine.id]);
    assert_eq!(watcher.watch_attempts(refused.id), 1);

    clock.advance(Duration::from_secs(600));
    until("the next cycle to watch it", || {
        watcher.watched_libraries().contains(&refused.id)
    })
    .await;
    assert_eq!(watcher.watch_attempts(refused.id), 2);
    assert_eq!(
        watcher.watch_attempts(fine.id),
        1,
        "a library already watched is not registered again"
    );

    tasks.abort();
}

#[tokio::test]
async fn a_library_the_poll_moves_to_polling_is_scanned_once() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let demoted = indexer.store("big", "/videos/big").await;

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    until("the library to be watched", || {
        watcher.watched_libraries() == vec![demoted.id]
    })
    .await;
    until("both loops to sleep", || clock.waiter_count() == 2).await;
    assert!(
        indexer.library_scans().is_empty(),
        "a native watch is not scanned"
    );

    watcher.demote_on_next_poll(demoted.id);
    clock.advance(Duration::from_secs(300));
    until("the demoted library's scan", || {
        indexer.library_scans() == vec![demoted.id]
    })
    .await;

    // The next poll demotes nothing, and scans nothing.
    until("the poller to re-park", || clock.waiter_count() == 2).await;
    clock.advance(Duration::from_secs(300));
    until("the second poll", || watcher.poll_count() == 2).await;
    until("the poller to re-park", || clock.waiter_count() == 2).await;
    assert_eq!(indexer.library_scans(), vec![demoted.id]);

    tasks.abort();
}

fn library(name: &str, root: &str) -> Library {
    Library {
        id: Uuid::new_v4(),
        name: name.to_string(),
        description: None,
        root_path: PathBuf::from(root),
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        last_scan_started_at: None,
        last_scan_finished_at: None,
        last_scan_file_count: None,
    }
}

/// The trait impl that lets the background tasks drive the real indexer.
///
/// The loops above are tested against a recording double; these pin that the
/// production adapter actually forwards to `LocalIndexService` rather than
/// quietly answering for it. Each method is a one-line delegation, which is
/// exactly the shape that survives a rewrite to `Ok(Default::default())`.
mod local_index_service_adapter {
    use std::sync::Arc;

    use beam_domain::models::CreateLibrary;
    use beam_domain::repositories::LibraryRepository;
    use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
    use beam_domain::repositories::library::in_memory::InMemoryLibraryRepository;

    use super::*;
    use crate::services::hash::{HashConfig, LocalHashService};
    use crate::services::index::LocalIndexService;
    use crate::services::index::test_harness::IndexServiceBuilder;
    use crate::services::media_info::LocalMediaInfoService;

    fn service(library_repo: Arc<InMemoryLibraryRepository>) -> Arc<LocalIndexService> {
        Arc::new(
            IndexServiceBuilder::new()
                .library_repo(library_repo)
                .hash_service(Arc::new(LocalHashService::new(HashConfig::default())))
                .media_info(Arc::new(LocalMediaInfoService::default()))
                .build(),
        )
    }

    /// The admin status reads `enabled` from the status the watches are
    /// built with, so building them is what has to set it, and the spawned
    /// tasks run the watcher exactly when it was built.
    #[tokio::test]
    async fn the_production_spawn_reports_whether_the_watcher_runs() {
        for watch_enabled in [false, true] {
            let status = Arc::new(WatchStatus::new());
            let watches = LibraryWatches::from_config(watch_enabled, status.clone());
            let library_repo = Arc::new(InMemoryLibraryRepository::default());
            let tasks = spawn_background_indexing(
                service(library_repo.clone()),
                library_repo,
                config(3600, 2000),
                &watches,
            );

            assert_eq!(status.snapshot().enabled, watch_enabled);
            assert_eq!(tasks.watch_poller.is_some(), watch_enabled);
            assert_eq!(tasks.watch_consumer.is_some(), watch_enabled);
            tasks.abort();
        }
    }

    #[tokio::test]
    async fn scanning_through_the_trait_reaches_the_real_libraries() {
        // An empty library directory scans to zero *new* files, but only
        // because the scan really ran: an adapter returning `Ok(0)` without
        // calling through would leave the library unscanned forever.
        let temp = tempfile::tempdir().unwrap();
        let library_repo = Arc::new(InMemoryLibraryRepository::default());
        library_repo
            .create(CreateLibrary {
                name: "Movies".to_string(),
                description: None,
                root_path: temp.path().to_path_buf(),
            })
            .await
            .unwrap();

        let indexer: Arc<dyn BackgroundIndexer> = service(library_repo.clone());

        let added = indexer
            .scan_all_libraries(ScanTrigger::Periodic)
            .await
            .unwrap();
        assert_eq!(added, 0, "an empty directory adds no files");

        // A file appears, and the same call now finds it -- which a stubbed
        // adapter could not do.
        std::fs::write(temp.path().join("Movie.2019.mkv"), b"not really a movie").unwrap();
        let added = indexer
            .scan_all_libraries(ScanTrigger::Periodic)
            .await
            .unwrap();
        assert_eq!(added, 1, "the scan really walked the library root");
    }

    #[tokio::test]
    async fn reconciling_an_unknown_library_through_the_trait_is_a_no_op_not_an_error() {
        // `reconcile_path` ignores events for libraries that no longer exist;
        // the adapter must forward far enough to reach that decision.
        let indexer: Arc<dyn BackgroundIndexer> =
            service(Arc::new(InMemoryLibraryRepository::default()));

        indexer
            .reconcile_path(
                Uuid::new_v4(),
                PathBuf::from("/videos/gone/a.mkv"),
                FsEventKind::Removed,
            )
            .await
            .expect("an event for a deleted library is ignored, not an error");
    }

    /// Files that appeared while a library's native watch was already past
    /// the watch limit -- the new season whose directory could not get a
    /// watch -- are in the poller's first snapshot, so no poll will ever
    /// report them. The demotion itself must bring them into the index.
    #[tokio::test]
    async fn files_created_before_a_demotion_are_indexed_after_it() {
        use beam_domain::repositories::FileRepository;

        let temp = tempfile::tempdir().unwrap();
        let library_repo = Arc::new(InMemoryLibraryRepository::default());
        let library = library_repo
            .create(CreateLibrary {
                name: "Shows".to_string(),
                description: None,
                root_path: temp.path().to_path_buf(),
            })
            .await
            .unwrap();
        let file_repo = Arc::new(InMemoryFileRepository::default());
        let indexer: Arc<dyn BackgroundIndexer> = Arc::new(
            IndexServiceBuilder::new()
                .library_repo(library_repo.clone())
                .file_repo(file_repo.clone())
                .hash_service(Arc::new(LocalHashService::new(HashConfig::default())))
                .media_info(Arc::new(LocalMediaInfoService::default()))
                .build(),
        );
        let watcher = Arc::new(InMemoryFsWatcher::new());
        let clock = Arc::new(TestClock::new());

        let tasks = spawn_background_indexing_with(
            indexer,
            library_repo,
            Some(watcher.clone()),
            clock.clone(),
            config(3600, 2000),
        );
        until("the library to be watched", || {
            watcher.watched_libraries() == vec![library.id]
        })
        .await;
        // The poller sleeps only once the startup scan has finished.
        until("both loops to sleep", || clock.waiter_count() == 2).await;

        // Created while the native watch could not see it.
        let season = temp.path().join("Show").join("Season 2");
        std::fs::create_dir_all(&season).unwrap();
        let episode = season.join("Show.S02E01.mkv");
        std::fs::write(&episode, b"not really an episode").unwrap();

        watcher.demote_on_next_poll(library.id);
        clock.advance(Duration::from_secs(300));

        let path = episode.clone();
        // Bounded like `until`; the scan runs on the poller task.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut indexed = false;
        while std::time::Instant::now() < deadline {
            if file_repo.find_by_path(&path).await.unwrap().is_some() {
                indexed = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(indexed, "the file created before the demotion was indexed");
        tasks.periodic_maintenance.abort();
        if let Some(handle) = &tasks.watch_poller {
            handle.abort();
        }
        if let Some(handle) = &tasks.watch_consumer {
            handle.abort();
        }
    }

    /// The two halves of a rename can land in different debounce windows:
    /// the old path's removal reconciled -- its row marked missing -- well
    /// before the new path's creation. The new path still keeps the row
    /// (issue #180).
    #[tokio::test]
    async fn a_rename_split_across_debounce_windows_keeps_the_row() {
        use beam_domain::repositories::FileRepository;

        let temp = tempfile::tempdir().unwrap();
        let library_repo = Arc::new(InMemoryLibraryRepository::default());
        let library = library_repo
            .create(CreateLibrary {
                name: "Movies".to_string(),
                description: None,
                root_path: temp.path().to_path_buf(),
            })
            .await
            .unwrap();
        let file_repo = Arc::new(InMemoryFileRepository::default());
        let index_service = Arc::new(
            IndexServiceBuilder::new()
                .library_repo(library_repo.clone())
                .file_repo(file_repo.clone())
                .hash_service(Arc::new(LocalHashService::new(HashConfig {
                    num_threads: 1,
                })))
                .media_info(Arc::new(LocalMediaInfoService::default()))
                .build(),
        );
        let old = temp.path().join("Movie.2019.mkv");
        std::fs::write(&old, b"not really a movie").unwrap();
        index_service
            .reconcile_path(library.id, old.clone(), FsEventKind::Created)
            .await
            .unwrap();
        let row = file_repo
            .find_by_path(&old)
            .await
            .unwrap()
            .expect("indexed");

        let watcher = Arc::new(InMemoryFsWatcher::new());
        let clock = Arc::new(TestClock::new());
        let tasks = spawn_background_indexing_with(
            index_service,
            library_repo,
            Some(watcher.clone()),
            clock.clone(),
            config(3600, 2000),
        );
        until("both loops to sleep", || clock.waiter_count() == 2).await;

        let new = temp.path().join("Movie (2019).mkv");
        std::fs::rename(&old, &new).unwrap();
        let emit = |path: &PathBuf, kind| {
            watcher.emit(FsEvent {
                library_id: library.id,
                path: path.clone(),
                kind,
            })
        };

        emit(&old, FsEventKind::Removed);
        until("the debounce window to open", || clock.waiter_count() == 3).await;
        clock.advance(Duration::from_secs(2));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while file_repo
            .find_by_path(&old)
            .await
            .unwrap()
            .is_some_and(|row| row.missing_since.is_none())
        {
            assert!(std::time::Instant::now() < deadline, "never marked missing");
            tokio::task::yield_now().await;
        }

        emit(&new, FsEventKind::Created);
        until("the next debounce window to open", || {
            clock.waiter_count() == 3
        })
        .await;
        clock.advance(Duration::from_secs(2));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let relinked = loop {
            if let Some(found) = file_repo.find_by_path(&new).await.unwrap() {
                break found;
            }
            assert!(std::time::Instant::now() < deadline, "never reconciled");
            tokio::task::yield_now().await;
        };

        assert_eq!(relinked.id, row.id, "the renamed file kept its row");
        assert_eq!(relinked.missing_since, None);
        assert!(file_repo.find_by_path(&old).await.unwrap().is_none());
        tasks.abort();
    }

    /// A copy that finished just before boot: the startup scan defers the
    /// file, no watcher event follows, and it is indexed once the settle
    /// window passes on the injected clock -- with no second scan (issue
    /// #453).
    #[tokio::test]
    async fn a_file_the_startup_scan_deferred_is_indexed_once_it_settles() {
        use beam_domain::models::FileStatus;
        use beam_domain::repositories::FileRepository;

        let settle = Duration::from_secs(30);
        let written_at = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let library_repo = Arc::new(InMemoryLibraryRepository::default());
        library_repo
            .create(CreateLibrary {
                name: "Movies".to_string(),
                description: None,
                root_path: temp.path().to_path_buf(),
            })
            .await
            .unwrap();
        let path = temp.path().join("Movie.2019.mkv");
        std::fs::write(&path, b"not really a movie").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(written_at.into())
            .unwrap();

        let clock = Arc::new(TestClock::starting_at(written_at));
        let file_repo = Arc::new(InMemoryFileRepository::default());
        let indexer: Arc<dyn BackgroundIndexer> = Arc::new(
            IndexServiceBuilder::new()
                .library_repo(library_repo.clone())
                .file_repo(file_repo.clone())
                .hash_service(Arc::new(LocalHashService::new(HashConfig::default())))
                .media_info(Arc::new(LocalMediaInfoService::default()))
                .build()
                .with_clock(clock.clone())
                .with_settle_window(settle),
        );
        let watcher = Arc::new(InMemoryFsWatcher::new());

        let tasks = spawn_background_indexing_with(
            indexer,
            library_repo,
            Some(watcher.clone()),
            clock.clone(),
            config(3600, 2000),
        );
        // The maintenance interval, the poll interval, and the retry the
        // startup scan's deferral set the consumer waiting on.
        until("the consumer to wait for the retry", || {
            clock.waiter_count() == 3
        })
        .await;
        let key = path.clone();
        let listed = file_repo.find_by_path(&key).await.unwrap().unwrap();
        assert_eq!(
            listed.status,
            FileStatus::Queued,
            "the startup scan listed the file being written, and left it alone"
        );

        clock.advance(settle);
        // Bounded like `until`; the reconcile runs on the consumer task.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let indexed = loop {
            let row = file_repo.find_by_path(&key).await.unwrap().unwrap();
            if row.status != FileStatus::Queued {
                break row;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the deferred file was never indexed"
            );
            tokio::task::yield_now().await;
        };
        assert_eq!(indexed.id, listed.id, "in the row it was listed under");
        tasks.abort();
    }

    #[tokio::test]
    async fn reconciling_a_created_file_through_the_trait_indexes_it() {
        // A watcher event has to reach the indexer and change something. An
        // adapter that returns `Ok(())` without forwarding leaves the file
        // system watcher inert -- every change waits for the next full rescan.
        use beam_domain::repositories::FileRepository;

        let temp = tempfile::tempdir().unwrap();
        let library_repo = Arc::new(InMemoryLibraryRepository::default());
        let library = library_repo
            .create(CreateLibrary {
                name: "Movies".to_string(),
                description: None,
                root_path: temp.path().to_path_buf(),
            })
            .await
            .unwrap();

        let file_repo = Arc::new(InMemoryFileRepository::default());
        let index_service = Arc::new(
            IndexServiceBuilder::new()
                .library_repo(library_repo)
                .file_repo(file_repo.clone())
                .hash_service(Arc::new(LocalHashService::new(HashConfig::default())))
                .media_info(Arc::new(LocalMediaInfoService::default()))
                .build(),
        );
        let indexer: Arc<dyn BackgroundIndexer> = index_service;

        let path = temp.path().join("Movie.2019.mkv");
        std::fs::write(&path, b"not really a movie").unwrap();
        assert!(
            file_repo.find_by_path(&path).await.unwrap().is_none(),
            "nothing is indexed before the event"
        );

        indexer
            .reconcile_path(library.id, path.clone(), FsEventKind::Created)
            .await
            .unwrap();

        assert!(
            file_repo.find_by_path(&path).await.unwrap().is_some(),
            "the created file must be in the index after reconciliation"
        );
    }
}

#[tokio::test]
async fn aborting_stops_every_spawned_task() {
    // The handles exist so a caller can stop the loops; `abort()` returning
    // without touching them would leave the rescan loop running after a
    // shutdown, and every test that spawns one leaking a task.
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher),
        clock,
        config(3600, 2000),
    );
    until("the startup scan to run", || indexer.scan_count() == 1).await;

    tasks.abort();

    until("every task to stop", || {
        tasks.periodic_maintenance.is_finished()
            && tasks
                .watch_consumer
                .as_ref()
                .is_some_and(JoinHandle::is_finished)
            && tasks
                .watch_poller
                .as_ref()
                .is_some_and(JoinHandle::is_finished)
    })
    .await;
}

#[tokio::test]
async fn the_watcher_is_polled_once_per_poll_interval_and_not_before() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    until("the startup scan to run", || indexer.scan_count() == 1).await;
    // Two sleepers: the maintenance interval and the poll interval.
    until("both loops to sleep", || clock.waiter_count() == 2).await;

    clock.advance(Duration::from_secs(299));
    // Let the poller run: had 299 seconds woken it, it would poll and park
    // again, so waiting for it to be parked orders the check after any poll.
    until("the poller to be parked", || clock.waiter_count() == 2).await;
    assert_eq!(
        watcher.poll_count(),
        0,
        "no poll before the interval elapses"
    );

    clock.advance(Duration::from_secs(1));
    until("the first poll", || watcher.poll_count() == 1).await;
    until("the poller to re-park", || clock.waiter_count() == 2).await;

    clock.advance(Duration::from_secs(300));
    until("the second poll", || watcher.poll_count() == 2).await;
    assert_eq!(
        indexer.scan_count(),
        1,
        "a poll is not a rescan: only the startup scan has run"
    );

    tasks.abort();
}

/// A maintenance task that dies before the startup scan finishes drops the
/// poller's release; the poller must poll on rather than leave the polled
/// libraries unwatched.
#[tokio::test]
async fn the_poller_still_polls_when_maintenance_dies_before_the_startup_scan_finishes() {
    let clock = Arc::new(TestClock::new());
    let watcher = Arc::new(InMemoryFsWatcher::new());
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let indexer = Arc::new(RecordingIndexer {
        scan_gate: Some(gate),
        ..Default::default()
    });

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        Some(watcher.clone()),
        clock.clone(),
        config(3600, 2000),
    );
    until("the startup scan to start", || indexer.scan_count() == 1).await;
    tasks.periodic_maintenance.abort();
    until("the maintenance task to stop", || {
        tasks.periodic_maintenance.is_finished()
    })
    .await;

    until("the poller to start its interval", || {
        clock.waiter_count() == 1
    })
    .await;
    clock.advance(Duration::from_secs(300));
    until("the first poll", || watcher.poll_count() == 1).await;

    tasks.abort();
}

#[tokio::test]
async fn without_a_watcher_nothing_is_polled() {
    let indexer = Arc::new(RecordingIndexer::default());
    let clock = Arc::new(TestClock::new());

    let tasks = spawn_background_indexing_with(
        indexer.clone(),
        indexer.libraries(),
        None,
        clock.clone(),
        config(3600, 2000),
    );

    assert!(tasks.watch_poller.is_none());
    assert!(tasks.watch_consumer.is_none());
    tasks.abort();
}
