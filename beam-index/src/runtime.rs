//! Background indexing tasks: startup scan, filesystem watcher, and the
//! periodic-rescan backstop. These run in-process alongside the HTTP server
//! that owns a [`LocalIndexService`] -- there is no separate indexer process.
//!
//! Everything here takes its collaborators as trait objects and returns the
//! [`JoinHandle`]s it spawned. Previously these were bare `tokio::spawn`s over
//! concrete types with a `RealClock` constructed inside the loop, which made
//! the whole file unobservable: a test could not tell a task from a hang, and
//! the rescan cadence could only be exercised by waiting for it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};
use uuid::Uuid;

use beam_domain::models::Library;
use beam_domain::repositories::LibraryRepository;
use beam_domain::services::{Clock, RealClock};

use crate::services::enrichment::MetadataEnrichmentService;
use crate::services::filesystem_probe::StatfsFilesystemProbe;
use crate::services::index::{IndexError, LocalIndexService, ReconcileOutcome, contain_panic};
use crate::services::scan::ScanTrigger;
use crate::services::scan_deferrals::{ScanDeferral, ScanDeferrals, ScanDeferralsConsumer};
use crate::services::watch_status::{WatchMode, WatchStatus, read_max_user_watches};
use crate::services::watcher::{FsEvent, FsEventKind, FsWatcher, NotifyFsWatcher, PathDebouncer};

/// The slice of the indexer the background tasks actually use.
///
/// A narrow trait rather than `Arc<LocalIndexService>` so the loops below can
/// be driven by a double: the point of these tasks is *when* and *how often*
/// they call the indexer, which is not observable through a concrete type.
#[async_trait::async_trait]
pub trait BackgroundIndexer: Send + Sync + std::fmt::Debug {
    /// Scan every library, returning the number of files added. A library
    /// already being scanned is skipped.
    async fn scan_all_libraries(&self, trigger: ScanTrigger) -> Result<u32, IndexError>;

    /// Scan one library, returning the number of files added. Used when a
    /// library starts being polled: the poller only reports changes made
    /// after it took its snapshot. Fails with [`IndexError::ScanInProgress`]
    /// when a scan of the library is already queued or running.
    async fn scan_library(&self, library_id: Uuid) -> Result<u32, IndexError>;

    /// Reconcile one path in response to a filesystem event. A
    /// [`ReconcileOutcome::Deferred`] event is to be handed back later.
    async fn reconcile_path(
        &self,
        library_id: Uuid,
        path: PathBuf,
        kind: FsEventKind,
    ) -> Result<ReconcileOutcome, IndexError>;

    /// Where scans leave the files they deferred as still being written, for
    /// the watch consumer to retry (issue #453).
    fn scan_deferrals(&self) -> Arc<ScanDeferrals>;

    /// Publish `library_changed { library_id }` (issue #454): a reconcile
    /// changed what the library holds.
    fn library_changed(&self, library_id: Uuid);
}

#[async_trait::async_trait]
impl BackgroundIndexer for LocalIndexService {
    async fn scan_all_libraries(&self, trigger: ScanTrigger) -> Result<u32, IndexError> {
        LocalIndexService::scan_all_libraries(self, trigger).await
    }

    async fn scan_library(&self, library_id: Uuid) -> Result<u32, IndexError> {
        let progress = self.scan_now(library_id, ScanTrigger::NewlyPolled).await?;
        Ok(u32::try_from(progress.added).unwrap_or(u32::MAX))
    }

    async fn reconcile_path(
        &self,
        library_id: Uuid,
        path: PathBuf,
        kind: FsEventKind,
    ) -> Result<ReconcileOutcome, IndexError> {
        LocalIndexService::reconcile_path(self, library_id, path, kind).await
    }

    fn scan_deferrals(&self) -> Arc<ScanDeferrals> {
        LocalIndexService::scan_deferrals(self).clone()
    }

    fn library_changed(&self, library_id: Uuid) {
        self.notification_service().library_changed(library_id);
    }
}

/// Spawn the metadata-enrichment sweep loop. Runs forever, sweeping
/// `interval` apart unless poked sooner via
/// [`MetadataEnrichmentService::notify_handle`]: by the indexer at the end of
/// a scan or watcher reconcile that queued titles, when it was given the
/// handle through
/// [`LocalIndexService::with_enrichment_wake`](crate::services::index::LocalIndexService::with_enrichment_wake),
/// and by an administrator's refresh. Safe to call with a service backed by
/// `NoopEnrichmentProvider` -- every sweep short-circuits immediately since
/// no providers are configured.
pub fn spawn_enrichment_worker(
    service: Arc<MetadataEnrichmentService>,
    interval: Duration,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        service.run(interval).await;
    })
}

/// Configuration for beam-index's background scanning/watching tasks.
#[derive(Debug, Clone)]
pub struct BackgroundIndexingConfig {
    /// Interval between periodic full rescans of every library, in seconds.
    /// Acts as the backstop that catches changes the watcher missed.
    pub scan_interval_secs: u64,
    /// Debounce window for filesystem-watcher events, in milliseconds. Bursts
    /// of events for the same path within this window collapse into one.
    pub watch_debounce_ms: u64,
    /// Interval between walks of every library the watcher polls rather than
    /// watches natively (network filesystems, and libraries past the watch
    /// limit), in seconds.
    pub watch_poll_interval_secs: u64,
}

/// The tasks [`spawn_background_indexing`] started, so a caller can await or
/// abort them instead of losing the handles.
#[derive(Debug)]
pub struct BackgroundIndexingTasks {
    /// `None` when the watcher is disabled.
    pub watch_consumer: Option<JoinHandle<()>>,
    /// Drives the watcher's polled libraries. `None` when the watcher is
    /// disabled.
    pub watch_poller: Option<JoinHandle<()>>,
    /// Registers the watches, runs the startup scan, then rescans every
    /// library once per interval.
    pub periodic_maintenance: JoinHandle<()>,
}

impl BackgroundIndexingTasks {
    /// Stop every task. Used by tests and by a graceful shutdown.
    pub fn abort(&self) {
        if let Some(handle) = &self.watch_consumer {
            handle.abort();
        }
        if let Some(handle) = &self.watch_poller {
            handle.abort();
        }
        self.periodic_maintenance.abort();
    }
}

/// What library creation and deletion tell the filesystem watcher (issue
/// #180), so a new library is watched as soon as it exists and a deleted one
/// stops being watched at once, rather than at the next maintenance cycle.
///
/// Narrow, so the library service depends on these two moments and not on
/// the watcher. The maintenance cycle's refresh stays the backstop: a
/// registration that fails here is retried there, and a library deleted
/// while a refresh was registering it is unwatched by the next one.
#[async_trait::async_trait]
pub trait LibraryWatchHook: Send + Sync + std::fmt::Debug {
    /// `library` has just been created.
    async fn library_created(&self, library: &Library);
    /// The library `library_id` has just been deleted.
    async fn library_deleted(&self, library_id: Uuid);
}

/// The process's filesystem watcher, if it runs, shared by the background
/// tasks and by library creation and deletion ([`LibraryWatchHook`]).
#[derive(Debug, Clone)]
pub struct LibraryWatches {
    watcher: Option<Arc<dyn FsWatcher>>,
}

impl LibraryWatches {
    /// Watch through `watcher`, or not at all.
    pub fn new(watcher: Option<Arc<dyn FsWatcher>>) -> Self {
        Self { watcher }
    }

    /// The production watcher when `watch_enabled`, reporting how each
    /// library is watched to `watch_status` -- the instance the admin status
    /// endpoint reads.
    pub fn from_config(watch_enabled: bool, watch_status: Arc<WatchStatus>) -> Self {
        if !watch_enabled {
            info!("Filesystem watcher disabled by configuration");
            return Self::new(None);
        }
        watch_status.set_enabled(true);
        watch_status.set_max_user_watches(read_max_user_watches());
        Self::new(Some(Arc::new(NotifyFsWatcher::new(
            Arc::new(StatfsFilesystemProbe),
            watch_status,
        ))))
    }

    /// The watcher, `None` when watching is disabled.
    pub fn watcher(&self) -> Option<Arc<dyn FsWatcher>> {
        self.watcher.clone()
    }
}

#[async_trait::async_trait]
impl LibraryWatchHook for LibraryWatches {
    /// Registered on the blocking pool: registering walks the tree. A library
    /// that comes back polled needs no scan here: the library service runs
    /// its first scan ([`ScanTrigger::Created`]) once this returns, and that
    /// scan indexes everything already in it, as for a natively watched one.
    async fn library_created(&self, library: &Library) {
        let Some(watcher) = self.watcher.clone() else {
            return;
        };
        let library_id = library.id;
        let root = library.root_path.clone();
        match tokio::task::spawn_blocking(move || watcher.watch_library(library_id, &root)).await {
            Ok(Ok(mode)) => info!(
                %library_id,
                "Watching new library '{}' at {} ({mode:?})",
                library.name,
                library.root_path.display()
            ),
            // The next maintenance cycle registers it.
            Ok(Err(e)) => warn!(%library_id, "Failed to watch a new library: {e}"),
            Err(e) => error!(%library_id, "Watching a new library failed: {e}"),
        }
    }

    async fn library_deleted(&self, library_id: Uuid) {
        let Some(watcher) = self.watcher.clone() else {
            return;
        };
        match tokio::task::spawn_blocking(move || watcher.unwatch_library(library_id)).await {
            Ok(Ok(())) => info!(%library_id, "Stopped watching a deleted library"),
            Ok(Err(e)) => warn!(%library_id, "Failed to unwatch a deleted library: {e}"),
            Err(e) => error!(%library_id, "Unwatching a deleted library failed: {e}"),
        }
    }
}

/// Spawn the startup scan, filesystem watcher, and periodic-maintenance
/// background tasks for in-process indexing. Call once at server startup,
/// after the [`LocalIndexService`] is constructed.
///
/// `libraries` is the store the watch refresher lists libraries from, and
/// `watches` is the watcher the library service also tells about created
/// and deleted libraries (see [`LibraryWatches::from_config`]).
pub fn spawn_background_indexing(
    index_service: Arc<LocalIndexService>,
    libraries: Arc<dyn LibraryRepository>,
    config: BackgroundIndexingConfig,
    watches: &LibraryWatches,
) -> BackgroundIndexingTasks {
    let indexer: Arc<dyn BackgroundIndexer> = index_service;
    spawn_background_indexing_with(
        indexer,
        libraries,
        watches.watcher(),
        Arc::new(RealClock),
        config,
    )
}

/// [`spawn_background_indexing`] with every collaborator injected.
pub fn spawn_background_indexing_with(
    indexer: Arc<dyn BackgroundIndexer>,
    libraries: Arc<dyn LibraryRepository>,
    watcher: Option<Arc<dyn FsWatcher>>,
    clock: Arc<dyn Clock>,
    config: BackgroundIndexingConfig,
) -> BackgroundIndexingTasks {
    // Sent by the maintenance task once the startup scan has finished; the
    // poller waits for it. Dropped unused when the watcher is disabled.
    let (startup_scan_done, startup_scan_finished) = oneshot::channel();

    // Attached before the startup scan can start, so no file it defers is
    // dropped for want of a consumer.
    let watch_consumer = watcher.clone().map(|watcher| {
        tokio::spawn(run_watch_consumer(
            watcher,
            indexer.clone(),
            indexer.scan_deferrals().attach(),
            clock.clone(),
            Duration::from_millis(config.watch_debounce_ms),
        ))
    });

    let watch_poller = watcher.clone().map(|watcher| {
        tokio::spawn(run_watch_poller(
            watcher,
            indexer.clone(),
            clock.clone(),
            Duration::from_secs(config.watch_poll_interval_secs),
            startup_scan_finished,
        ))
    });

    let periodic_maintenance = tokio::spawn(run_periodic_maintenance(
        indexer,
        libraries,
        watcher,
        clock,
        Duration::from_secs(config.scan_interval_secs),
        startup_scan_done,
    ));

    BackgroundIndexingTasks {
        watch_consumer,
        watch_poller,
        periodic_maintenance,
    }
}

/// Consume filesystem-watcher events, coalescing bursts within a debounce
/// window before reconciling each affected path.
///
/// An event the indexer defers -- its library is being scanned, or its file
/// is still being written -- is kept and handed back once its delay has
/// passed, measured on `clock`. A fresh event for the same path replaces the
/// kept one, since it says more recently what happened there. Waiting on the
/// library instead would stall every other library's events behind one scan.
///
/// A file a scan deferred as still being written (issue #453) joins the same
/// set, as a [`FsEventKind::Modified`] event due once the scan's delay has
/// passed: nothing else would come back to it before the next periodic
/// rescan. An event already kept for the path stays as it was.
///
/// Each pass ends by publishing `library_changed` once for every library a
/// reconcile in it finished (issue #454) -- not for a deferred one, which
/// changed nothing yet, nor a failed one.
///
/// A reconcile that panics is a failed one: this task is spawned once, so a
/// panic that ended it would end watching until a restart (issue #629).
async fn run_watch_consumer(
    watcher: Arc<dyn FsWatcher>,
    indexer: Arc<dyn BackgroundIndexer>,
    scan_deferrals: ScanDeferralsConsumer,
    clock: Arc<dyn Clock>,
    debounce: Duration,
) {
    let mut deferred: HashMap<(Uuid, PathBuf), (FsEventKind, std::time::Instant)> = HashMap::new();
    loop {
        // Block until the first event of a burst, until a deferred event
        // falls due, or until a scan defers a file.
        let next_due = deferred.values().map(|(_, due)| *due).min();
        let retry_due = async {
            match next_due {
                Some(due) => {
                    clock
                        .sleep(due.saturating_duration_since(clock.monotonic()))
                        .await
                }
                None => std::future::pending().await,
            }
        };
        let first = tokio::select! {
            event = watcher.next_event() => match event {
                Some(event) => Some(event),
                None => {
                    info!("Filesystem watcher closed; stopping consumer");
                    return;
                }
            },
            () = retry_due => None,
            () = scan_deferrals.recorded() => None,
        };

        let mut batch: Vec<FsEvent> = Vec::new();
        if let Some(first) = first {
            let mut debouncer = PathDebouncer::new();
            debouncer.submit(first);
            record_pending(debouncer.len());

            // Collect further events for the debounce window.
            let window = clock.sleep(debounce);
            tokio::pin!(window);
            loop {
                tokio::select! {
                    _ = &mut window => break,
                    event = watcher.next_event() => match event {
                        Some(e) => {
                            debouncer.submit(e);
                            record_pending(debouncer.len());
                        }
                        None => break,
                    },
                }
            }
            batch = debouncer.drain();
            for event in &batch {
                deferred.remove(&(event.library_id, event.path.clone()));
            }
        }

        // Every file a scan deferred since the last pass is kept until its
        // delay has passed.
        let now = clock.monotonic();
        for ScanDeferral {
            library_id,
            path,
            retry_after,
        } in scan_deferrals.take()
        {
            deferred
                .entry((library_id, path))
                .or_insert((FsEventKind::Modified, now + retry_after));
        }

        // Every deferred event that has fallen due joins the batch.
        let due: Vec<(Uuid, PathBuf)> = deferred
            .iter()
            .filter(|(_, (_, due))| *due <= now)
            .map(|(key, _)| key.clone())
            .collect();
        for key in due {
            if let Some((kind, _)) = deferred.remove(&key) {
                let (library_id, path) = key;
                batch.push(FsEvent {
                    library_id,
                    path,
                    kind,
                });
            }
        }

        record_pending(batch.len());
        record_deferred(deferred.len());

        // Reconcile the coalesced events.
        let mut remaining = batch.len();
        let mut changed: HashSet<Uuid> = HashSet::new();
        for event in batch {
            let FsEvent {
                library_id,
                path,
                kind,
            } = event;
            let reconcile = indexer.reconcile_path(library_id, path.clone(), kind);
            match contain_panic(reconcile).await {
                Ok(ReconcileOutcome::Done) => {
                    changed.insert(library_id);
                }
                Ok(ReconcileOutcome::Deferred { retry_after }) => {
                    let due = clock.monotonic() + retry_after;
                    deferred.insert((library_id, path), (kind, due));
                    record_deferred(deferred.len());
                }
                Err(e) => warn!("Failed to reconcile {}: {e}", path.display()),
            }
            remaining -= 1;
            record_pending(remaining);
        }

        // One `library_changed` per library per batch, so per debounce
        // window (issue #454): a burst of files copied into a library is one
        // refetch for the clients showing it, not one per file.
        for library_id in changed {
            indexer.library_changed(library_id);
        }
    }
}

/// `beam_watcher_pending_paths` (issue #457): paths the consumer holds and
/// has not reconciled yet -- collected in the debounce window, or waiting
/// their turn in the batch being reconciled.
fn record_pending(paths: usize) {
    metrics::gauge!("beam_watcher_pending_paths").set(paths as f64);
}

/// `beam_watcher_deferred_paths` (issue #457): paths whose reconcile the
/// indexer deferred, held for a retry.
fn record_deferred(paths: usize) {
    metrics::gauge!("beam_watcher_deferred_paths").set(paths as f64);
}

/// Poll the watcher's polled libraries once per `interval`, and reconcile
/// every library the poll moved off its native watch.
///
/// Nothing is polled until the startup scan has finished. A library demoted
/// during it would otherwise be scanned alongside it -- the same files hashed
/// twice, and the two scans racing to insert the same rows. Waiting loses no
/// change: whatever the poller's snapshot has not reported yet, the first
/// poll does.
///
/// The poll runs on the blocking pool: a watch-limit demotion walks the
/// library's tree to take the poller's snapshot, and the watcher's calls into
/// `notify` wait on its threads.
async fn run_watch_poller(
    watcher: Arc<dyn FsWatcher>,
    indexer: Arc<dyn BackgroundIndexer>,
    clock: Arc<dyn Clock>,
    interval: Duration,
    startup_scan_finished: oneshot::Receiver<()>,
) {
    // A dropped sender means the maintenance task is gone (aborted or
    // panicked); polling on beats leaving the polled libraries unwatched.
    let _ = startup_scan_finished.await;
    loop {
        clock.sleep(interval).await;
        let demoted = {
            let watcher = watcher.clone();
            match tokio::task::spawn_blocking(move || watcher.poll_once()).await {
                Ok(demoted) => demoted,
                Err(e) => {
                    error!("Filesystem poll failed: {e}");
                    continue;
                }
            }
        };
        for library_id in demoted {
            reconcile_newly_polled(indexer.as_ref(), library_id).await;
        }
    }
}

/// Scan a library that has just started being polled.
///
/// The poller reports only changes made after its snapshot, and the snapshot
/// is taken when the library is handed to it. Whatever changed before --
/// for a demoted library, the very directory whose watch hit the limit --
/// would otherwise wait for the next periodic rescan.
async fn reconcile_newly_polled(indexer: &dyn BackgroundIndexer, library_id: Uuid) {
    match contain_panic(indexer.scan_library(library_id)).await {
        Ok(n) => info!(%library_id, "Scanned a newly polled library: {n} file(s) added"),
        // The scan already queued or running covers what polling missed.
        Err(IndexError::ScanInProgress) => {
            info!(%library_id, "A newly polled library is already being scanned")
        }
        Err(e) => warn!(%library_id, "Failed to scan a newly polled library: {e}"),
    }
}

/// Register the watches and run the startup scan, then periodically rescan
/// every library as a backstop for events the watcher missed, and bring the
/// watches in line with the libraries created or deleted since.
///
/// The watches are registered *before* the startup scan, and the scan runs
/// here rather than in a task of its own. A polled library's changes are
/// measured against a snapshot taken when it is registered, so registering
/// first means the startup scan covers everything that snapshot misses, and
/// the library needs no scan of its own. Registering alongside the scan
/// instead scanned each polled library twice at once: its files hashed twice
/// over the network, and the two scans racing to insert the same rows.
///
/// `startup_scan_done` is sent once the startup scan has finished, to release
/// the poller.
///
/// A scan that panics is a failed one, and the next runs at its usual time:
/// this task is spawned once, so nothing would rescan until a restart if the
/// panic ended it (issue #629).
async fn run_periodic_maintenance(
    indexer: Arc<dyn BackgroundIndexer>,
    libraries: Arc<dyn LibraryRepository>,
    watcher: Option<Arc<dyn FsWatcher>>,
    clock: Arc<dyn Clock>,
    interval: Duration,
    startup_scan_done: oneshot::Sender<()>,
) {
    if let Some(watcher) = &watcher {
        refresh_watches(
            watcher,
            indexer.as_ref(),
            libraries.as_ref(),
            NewlyPolled::CoveredByStartupScan,
        )
        .await;
    }

    info!("Running startup library scan...");
    match contain_panic(indexer.scan_all_libraries(ScanTrigger::Startup)).await {
        Ok(n) => info!("Startup scan complete: {n} file(s) added"),
        Err(e) => error!("Startup scan failed: {e}"),
    }
    // Nobody is listening only when the watcher is disabled.
    let _ = startup_scan_done.send(());

    loop {
        clock.sleep(interval).await;

        match contain_panic(indexer.scan_all_libraries(ScanTrigger::Periodic)).await {
            Ok(n) => info!("Periodic rescan complete: {n} file(s) added"),
            Err(e) => error!("Periodic rescan failed: {e}"),
        }

        if let Some(watcher) = &watcher {
            refresh_watches(
                watcher,
                indexer.as_ref(),
                libraries.as_ref(),
                NewlyPolled::Scan,
            )
            .await;
        }
    }
}

/// What [`refresh_watches`] does with a library it registers as polled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewlyPolled {
    /// Scan it once (see [`reconcile_newly_polled`]).
    Scan,
    /// Leave it: the startup scan, which has not started yet, covers it.
    CoveredByStartupScan,
}

/// Bring the watches in line with the libraries that exist: stop watching
/// every library that has been deleted, then register a recursive watch for
/// every library not already watched.
///
/// This is the backstop for library creation and deletion -- it runs once per
/// maintenance cycle. Deleted libraries are unwatched first, so a library
/// re-created at a deleted one's root is registered after the old watch is
/// gone. A library that comes back polled is scanned once (see
/// [`reconcile_newly_polled`]) unless `newly_polled` says the startup scan
/// covers it.
///
/// What is already watched is asked of the watcher, not remembered here: the
/// watcher drops a registration on its own when it cannot move a library to
/// the poller, or cannot watch a library again after its root was removed or
/// unmounted (issue #452), and a copy kept here would never register that
/// library again.
///
/// The watcher calls run on the blocking pool: registering a library walks
/// its tree, natively or to take the poller's snapshot.
async fn refresh_watches(
    watcher: &Arc<dyn FsWatcher>,
    indexer: &dyn BackgroundIndexer,
    library_repo: &dyn LibraryRepository,
    newly_polled: NewlyPolled,
) {
    let libraries = match library_repo.find_all().await {
        Ok(libraries) => libraries,
        Err(e) => {
            warn!("Watch refresh failed to list libraries: {e}");
            return;
        }
    };

    let live: HashSet<Uuid> = libraries.iter().map(|library| library.id).collect();
    let watched: HashSet<Uuid> = watcher.registered_libraries().into_iter().collect();
    let deleted: Vec<Uuid> = watched.difference(&live).copied().collect();
    for library_id in deleted {
        // Not retried whatever the outcome: the watcher drops its
        // registration before it calls into the backend.
        let watcher = watcher.clone();
        match tokio::task::spawn_blocking(move || watcher.unwatch_library(library_id)).await {
            Ok(Ok(())) => info!(%library_id, "Stopped watching a deleted library"),
            Ok(Err(e)) => warn!(%library_id, "Failed to unwatch a deleted library: {e}"),
            Err(e) => error!(%library_id, "Unwatching a deleted library failed: {e}"),
        }
    }

    for library in libraries {
        if watched.contains(&library.id) {
            continue;
        }
        let registration = {
            let watcher = watcher.clone();
            let library_id = library.id;
            let root = library.root_path.clone();
            tokio::task::spawn_blocking(move || watcher.watch_library(library_id, &root)).await
        };
        match registration {
            Ok(Ok(mode)) => {
                info!(
                    "Watching library '{}' at {} ({mode:?})",
                    library.name,
                    library.root_path.display()
                );
                if matches!(mode, WatchMode::Polling(_)) && newly_polled == NewlyPolled::Scan {
                    reconcile_newly_polled(indexer, library.id).await;
                }
            }
            // Not registered, so the next maintenance cycle retries.
            Ok(Err(e)) => warn!("Failed to watch library '{}': {e}", library.name),
            Err(e) => error!("Watching library '{}' failed: {e}", library.name),
        }
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
