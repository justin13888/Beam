//! The trickplay worker over a real `TempDir` library and data directory,
//! with in-memory repositories and a generator that writes stand-in sheets
//! (issue #265). The FFmpeg generator itself is tested against real media
//! in `beam-index`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use beam_domain::models::file::{CreateMediaFile, ProbeUpdate, UpdateMediaFile};
use beam_domain::models::{CreateLibrary, FileStatus, MediaFileContent};
use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
use beam_domain::repositories::library::in_memory::InMemoryLibraryRepository;
use beam_domain::repositories::trickplay::in_memory::InMemoryTrickplayRepository;
use beam_domain::services::TestClock;
use beam_index::probe::metadata::MetadataError;
use beam_index::probe::trickplay::{TrickplayError, TrickplaySpec};

/// What the stand-in generator does with the next file.
#[derive(Debug, Clone, Copy)]
enum Outcome {
    /// Write this many sheets and report a layout of that many full sheets.
    Sheets(u32),
    /// Report no video.
    NoVideo,
    /// Fail as a file that does not decode.
    Undecodable,
    /// Fail to write Beam's own folder.
    WriteFails,
    /// Fail to rewind the file before reading it.
    RewindFails,
    /// Fail to read the file part-way, as a flaky network mount does.
    ReadFails,
}

/// A generator that writes `{n}.jpg` stand-ins, counting its calls.
#[derive(Debug)]
struct StandInGenerator {
    outcome: Mutex<Outcome>,
    calls: AtomicUsize,
}

impl StandInGenerator {
    fn new(outcome: Outcome) -> Self {
        Self {
            outcome: Mutex::new(outcome),
            calls: AtomicUsize::new(0),
        }
    }

    fn set(&self, outcome: Outcome) {
        *self.outcome.lock().unwrap() = outcome;
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn layout(sheets: u32) -> TrickplayLayout {
    TrickplayLayout {
        interval_ms: 10_000,
        tile_width: 320,
        tile_height: 180,
        columns: 10,
        rows: 10,
        tile_count: sheets * 100,
    }
}

#[async_trait::async_trait]
impl TrickplayGenerator for StandInGenerator {
    async fn generate(
        &self,
        _file: LibraryFile,
        out_dir: PathBuf,
        _spec: TrickplaySpec,
    ) -> Result<Option<TrickplayLayout>, TrickplayError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let outcome = *self.outcome.lock().unwrap();
        match outcome {
            Outcome::Sheets(sheets) => {
                for sheet in 0..sheets {
                    std::fs::write(out_dir.join(format!("{sheet}.jpg")), b"\xff\xd8 sheet")?;
                }
                Ok(Some(layout(sheets)))
            }
            Outcome::NoVideo => Ok(None),
            Outcome::Undecodable => Err(TrickplayError::Open(MetadataError::InvalidMetadata(
                "not a container".into(),
            ))),
            Outcome::WriteFails => Err(TrickplayError::Write(std::io::Error::other("disk full"))),
            Outcome::RewindFails => Err(TrickplayError::Open(MetadataError::UnknownError(
                "Failed to rewind".into(),
            ))),
            Outcome::ReadFails => Err(TrickplayError::Read(std::io::Error::from_raw_os_error(
                5, // EIO
            ))),
        }
    }
}

struct Harness {
    _dirs: (TempDir, TempDir),
    library_root: PathBuf,
    library: Library,
    files: Arc<InMemoryFileRepository>,
    records: Arc<InMemoryTrickplayRepository>,
    generator: Arc<StandInGenerator>,
    clock: Arc<TestClock>,
    service: TrickplayService,
}

impl Harness {
    async fn new(outcome: Outcome) -> Self {
        let library_dir = TempDir::new().unwrap();
        let data_dir = TempDir::new().unwrap();
        let library_root = library_dir.path().to_path_buf();
        let libraries = Arc::new(InMemoryLibraryRepository::default());
        let library = libraries
            .create(CreateLibrary {
                name: "Films".into(),
                root_path: library_root.clone(),
                description: None,
            })
            .await
            .unwrap();
        let files = Arc::new(InMemoryFileRepository::default());
        let records = Arc::new(InMemoryTrickplayRepository::default());
        let generator = Arc::new(StandInGenerator::new(outcome));
        let clock = Arc::new(TestClock::new());
        let service = TrickplayService::new(
            data_dir.path().join("trickplay"),
            TrickplayDependencies {
                libraries,
                files: files.clone(),
                records: records.clone(),
                generator: generator.clone(),
                clock: clock.clone(),
            },
        );
        Self {
            _dirs: (library_dir, data_dir),
            library_root,
            library,
            files,
            records,
            generator,
            clock,
            service,
        }
    }

    /// A classified movie file at `name` in the library, on disk, hashed
    /// `hash`.
    async fn file(&self, name: &str, hash: u64) -> MediaFile {
        let path = self.library_root.join(name);
        std::fs::write(&path, b"not really a film").unwrap();
        self.files
            .create(CreateMediaFile {
                hash,
                // The bytes written above.
                size_bytes: 17,
                duration: Some(Duration::from_secs(7_200)),
                content: Some(MediaFileContent::movie(Uuid::new_v4())),
                status: FileStatus::Known,
                ..beam_domain::test_utils::create_media_file(self.library.id, path)
            })
            .await
            .unwrap()
    }

    /// The file's content changes: a new hash.
    async fn rehash(&self, file: &MediaFile, hash: u64) -> MediaFile {
        self.files
            .update(UpdateMediaFile {
                id: file.id,
                hash: Some(hash),
                size_bytes: None,
                mtime: None,
                identity: None,
                probe: ProbeUpdate::Keep,
                content: None,
                status: None,
            })
            .await
            .unwrap()
    }

    fn file_dir(&self, file: &MediaFile) -> PathBuf {
        self.service.root().join(file.id.to_string())
    }

    /// The names in `file`'s folder, sorted; empty when it has none.
    fn versions(&self, file: &MediaFile) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.file_dir(file)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

#[tokio::test]
async fn a_pass_makes_and_records_the_sheets_of_a_file_without_any_once() {
    let h = Harness::new(Outcome::Sheets(2)).await;
    let file = h.file("Film (2001).mkv", 0xabc).await;

    let report = h.service.run_pass().await.unwrap();

    assert_eq!(
        report,
        PassReport {
            made: 1,
            ..PassReport::default()
        }
    );
    assert_eq!(
        h.records.find(file.id).await.unwrap(),
        Some(TrickplayRecord {
            file_id: file.id,
            file_hash: 0xabc,
            layout: Some(layout(2)),
            generated_at: beam_domain::models::file::mtime_as_stored(h.clock.now()),
        })
    );
    assert_eq!(h.versions(&file), vec!["0000000000000abc"]);
    let sheets: Vec<String> = {
        let mut names: Vec<String> = std::fs::read_dir(h.file_dir(&file).join("0000000000000abc"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(sheets, vec!["0.jpg", "1.jpg"]);

    // Nothing changed: the next pass makes nothing.
    assert_eq!(h.service.run_pass().await.unwrap(), PassReport::default());
    assert_eq!(h.generator.calls(), 1);
}

#[tokio::test]
async fn a_file_whose_content_changed_is_made_again_and_its_old_sheets_go() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("Film (2001).mkv", 1).await;
    h.service.run_pass().await.unwrap();

    let file = h.rehash(&file, 2).await;
    let report = h.service.run_pass().await.unwrap();

    assert_eq!(report.made, 1);
    assert_eq!(h.generator.calls(), 2);
    assert_eq!(h.versions(&file), vec!["0000000000000002"]);
    assert_eq!(
        h.records.find(file.id).await.unwrap().map(|r| r.file_hash),
        Some(2)
    );
}

#[tokio::test]
async fn sheets_deleted_from_the_data_directory_are_made_again() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("Film (2001).mkv", 8).await;
    h.service.run_pass().await.unwrap();

    std::fs::remove_dir_all(h.service.root()).unwrap();
    let report = h.service.run_pass().await.unwrap();

    assert_eq!(report.made, 1);
    assert_eq!(h.generator.calls(), 2);
    assert_eq!(h.versions(&file), vec!["0000000000000008"]);
}

#[tokio::test]
async fn a_file_that_gives_no_sheets_is_recorded_so_and_not_tried_again() {
    for outcome in [Outcome::NoVideo, Outcome::Undecodable] {
        let h = Harness::new(outcome).await;
        let file = h.file("Audio only.mkv", 5).await;

        let report = h.service.run_pass().await.unwrap();

        assert_eq!(report.without_sheets, 1, "{outcome:?}");
        let record = h.records.find(file.id).await.unwrap().expect("recorded");
        assert_eq!((record.file_hash, record.layout), (5, None), "{outcome:?}");
        assert!(h.versions(&file).is_empty(), "{outcome:?}: no folder left");

        h.service.run_pass().await.unwrap();
        assert_eq!(h.generator.calls(), 1, "{outcome:?}: not tried again");
    }
}

#[tokio::test]
async fn a_failure_that_says_nothing_about_the_file_is_retried_rather_than_recorded() {
    for outcome in [
        Outcome::WriteFails,
        Outcome::RewindFails,
        Outcome::ReadFails,
    ] {
        let h = Harness::new(outcome).await;
        let file = h.file("Film (2001).mkv", 9).await;

        let report = h.service.run_pass().await.unwrap();

        assert_eq!(report.deferred, 1, "{outcome:?}");
        assert_eq!(h.records.find(file.id).await.unwrap(), None, "{outcome:?}");
        assert!(h.versions(&file).is_empty(), "{outcome:?}");

        h.generator.set(Outcome::Sheets(1));
        assert_eq!(h.service.run_pass().await.unwrap().made, 1, "{outcome:?}");
    }
}

#[tokio::test]
async fn a_file_gone_from_disk_is_left_for_a_later_pass() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("Film (2001).mkv", 9).await;
    std::fs::remove_file(&file.path).unwrap();

    let report = h.service.run_pass().await.unwrap();

    assert_eq!(report.deferred, 1);
    assert_eq!(h.generator.calls(), 0);
    assert_eq!(h.records.find(file.id).await.unwrap(), None);
}

#[tokio::test]
async fn files_no_title_owns_or_with_no_duration_get_no_sheets() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let unclassified = h.file("Unknown.mkv", 1).await;
    h.files
        .set_classification(
            unclassified.id,
            beam_domain::models::file::FileClassification {
                content: None,
                status: FileStatus::Unknown,
                classifier_version: 0,
            },
        )
        .await
        .unwrap();
    let unprobed = h.file("Unprobed.mkv", 2).await;
    h.files
        .update(UpdateMediaFile {
            id: unprobed.id,
            hash: None,
            size_bytes: None,
            mtime: None,
            identity: None,
            probe: ProbeUpdate::Clear,
            content: None,
            status: None,
        })
        .await
        .unwrap();

    assert_eq!(h.service.run_pass().await.unwrap(), PassReport::default());
    assert_eq!(h.generator.calls(), 0);
}

#[tokio::test]
async fn the_sweep_removes_what_no_record_names() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("Film (2001).mkv", 3).await;
    h.service.run_pass().await.unwrap();
    // A crash mid-make left a partial folder and an old version beside the
    // current one; a purged file left a whole folder.
    std::fs::create_dir_all(h.file_dir(&file).join(".partial-0000000000000004")).unwrap();
    std::fs::create_dir_all(h.file_dir(&file).join("0000000000000001")).unwrap();
    let purged = h.service.root().join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(purged.join("0000000000000007")).unwrap();
    // Something that is not a file's folder is not Beam's to judge.
    let other = h.service.root().join("README");
    std::fs::write(&other, b"left alone").unwrap();

    h.service.run_pass().await.unwrap();

    assert_eq!(h.versions(&file), vec!["0000000000000003"]);
    assert!(!purged.exists());
    assert!(other.exists());
}

/// Every entry beneath `root` -- its path, and for a file its bytes and
/// modification time.
fn library_tree(
    root: &std::path::Path,
) -> std::collections::BTreeMap<PathBuf, Option<(Vec<u8>, std::time::SystemTime)>> {
    let mut tree = std::collections::BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let metadata = std::fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() {
                pending.push(path.clone());
                tree.insert(path, None);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                tree.insert(path, Some((bytes, metadata.modified().unwrap())));
            }
        }
    }
    tree
}

/// FR-202: making sheets, remaking them for changed content, recording a
/// file that gives none, and sweeping, all write beneath the data
/// directory only -- the library is byte-for-byte, mtime-for-mtime, as it was.
#[tokio::test]
async fn a_trickplay_pass_leaves_the_library_tree_unchanged() {
    let h = Harness::new(Outcome::Sheets(2)).await;
    std::fs::create_dir(h.library_root.join("Season 1")).unwrap();
    let film = h.file("Film (2001).mkv", 1).await;
    h.file("Season 1/Show S01E01.mkv", 2).await;
    let before = library_tree(&h.library_root);

    h.service.run_pass().await.unwrap();
    h.rehash(&film, 3).await;
    h.service.run_pass().await.unwrap();
    h.generator.set(Outcome::NoVideo);
    h.file("Clip.mkv", 4).await;
    let with_clip = library_tree(&h.library_root);
    h.service.run_pass().await.unwrap();

    assert_eq!(h.generator.calls(), 4, "every pass made something");
    assert_eq!(
        library_tree(&h.library_root),
        with_clip,
        "the last pass wrote nothing in the library"
    );
    let mut expected = before;
    expected.extend(
        with_clip
            .into_iter()
            .filter(|(path, _)| path.ends_with("Clip.mkv")),
    );
    assert_eq!(
        library_tree(&h.library_root),
        expected,
        "the library holds what the test wrote and nothing the passes did"
    );
}

#[tokio::test]
async fn a_sheet_is_located_for_the_files_current_content_only() {
    let h = Harness::new(Outcome::Sheets(2)).await;
    let file = h.file("Film (2001).mkv", 0x10).await;
    h.service.run_pass().await.unwrap();

    let located = h.service.locate_sheet(&file, 1).await.unwrap();
    assert_eq!(located.root, h.service.root());
    assert_eq!(
        located.path,
        h.file_dir(&file).join("0000000000000010").join("1.jpg")
    );
    assert!(located.path.exists());
    assert_eq!(located.etag, "0000000000000010-1-g1");

    // Past the last sheet.
    assert!(matches!(
        h.service.locate_sheet(&file, 2).await,
        Err(SheetLookupError::NotFound)
    ));
    // The file changed and its sheets are not made yet.
    let changed = h.rehash(&file, 0x11).await;
    assert!(matches!(
        h.service.locate_sheet(&changed, 0).await,
        Err(SheetLookupError::NotFound)
    ));
}

#[tokio::test]
async fn a_file_with_no_sheets_locates_none() {
    let h = Harness::new(Outcome::NoVideo).await;
    let file = h.file("Audio only.mkv", 1).await;
    assert!(matches!(
        h.service.locate_sheet(&file, 0).await,
        Err(SheetLookupError::NotFound)
    ));
    h.service.run_pass().await.unwrap();
    assert!(matches!(
        h.service.locate_sheet(&file, 0).await,
        Err(SheetLookupError::NotFound)
    ));
}

// ─── metrics (issue #457) ───────────────────────────────────────────────────

/// A local recorder logging every value a gauge is set to and every counter
/// increment, so a test reads a gauge's whole history rather than its last
/// value.
#[derive(Debug, Default)]
struct MetricLog {
    gauges: Mutex<Vec<(String, f64)>>,
    counters: Mutex<Vec<(String, u64)>>,
}

impl MetricLog {
    fn gauge_history(&self, name: &str) -> Vec<f64> {
        let gauges = self.gauges.lock().unwrap();
        gauges
            .iter()
            .filter(|(gauge, _)| gauge == name)
            .map(|(_, value)| *value)
            .collect()
    }

    fn counter_total(&self, name: &str) -> u64 {
        let counters = self.counters.lock().unwrap();
        counters
            .iter()
            .filter(|(counter, _)| counter == name)
            .map(|(_, value)| *value)
            .sum()
    }
}

struct Logged {
    name: String,
    log: Arc<MetricLog>,
}

impl metrics::GaugeFn for Logged {
    fn increment(&self, _: f64) {
        unimplemented!("the trickplay worker only sets its gauge")
    }
    fn decrement(&self, _: f64) {
        unimplemented!("the trickplay worker only sets its gauge")
    }
    fn set(&self, value: f64) {
        self.log
            .gauges
            .lock()
            .unwrap()
            .push((self.name.clone(), value));
    }
}

impl metrics::CounterFn for Logged {
    fn increment(&self, value: u64) {
        self.log
            .counters
            .lock()
            .unwrap()
            .push((self.name.clone(), value));
    }
    fn absolute(&self, _: u64) {
        unimplemented!("the trickplay worker only increments its counter")
    }
}

struct LoggingRecorder(Arc<MetricLog>);

impl LoggingRecorder {
    fn logged(&self, key: &metrics::Key) -> Arc<Logged> {
        Arc::new(Logged {
            name: key.name().to_string(),
            log: self.0.clone(),
        })
    }
}

impl metrics::Recorder for LoggingRecorder {
    fn describe_counter(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_gauge(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_histogram(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn register_counter(&self, key: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Counter {
        metrics::Counter::from_arc(self.logged(key))
    }
    fn register_gauge(&self, key: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Gauge {
        metrics::Gauge::from_arc(self.logged(key))
    }
    fn register_histogram(
        &self,
        _: &metrics::Key,
        _: &metrics::Metadata<'_>,
    ) -> metrics::Histogram {
        metrics::Histogram::noop()
    }
}

/// The pending gauge counts a pass's whole backlog before any file is made,
/// and falls by one as each is done.
#[tokio::test]
async fn the_pending_gauge_counts_down_the_pass() {
    let log = Arc::new(MetricLog::default());
    let recorder = LoggingRecorder(log.clone());
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let h = Harness::new(Outcome::Sheets(1)).await;
    h.file("One (2001).mkv", 1).await;
    h.file("Two (2002).mkv", 2).await;

    assert_eq!(h.service.run_pass().await.unwrap().made, 2);
    assert_eq!(log.gauge_history("beam_trickplay_pending"), [2.0, 1.0, 0.0]);
    assert_eq!(log.counter_total("beam_trickplay_failures_total"), 0);

    // Nothing left to make: the backlog reads empty at once.
    h.service.run_pass().await.unwrap();
    assert_eq!(
        log.gauge_history("beam_trickplay_pending"),
        [2.0, 1.0, 0.0, 0.0]
    );
}

/// Trickplay records that cannot be written: every upsert fails as the
/// database would.
#[derive(Debug, Default)]
struct UnwritableRecords(InMemoryTrickplayRepository);

#[async_trait::async_trait]
impl TrickplayRepository for UnwritableRecords {
    async fn upsert(&self, _record: TrickplayRecord) -> Result<(), DbErr> {
        Err(DbErr::Custom("connection lost".into()))
    }

    async fn find(&self, file_id: Uuid) -> Result<Option<TrickplayRecord>, DbErr> {
        self.0.find(file_id).await
    }

    async fn find_by_file_ids(&self, file_ids: &[Uuid]) -> Result<Vec<TrickplayRecord>, DbErr> {
        self.0.find_by_file_ids(file_ids).await
    }
}

/// A pass that fails part-way leaves no backlog behind: the gauge reads 0,
/// not the files the pass never reached (issue #496).
#[tokio::test]
async fn a_pass_that_fails_leaves_the_pending_gauge_at_zero() {
    let log = Arc::new(MetricLog::default());
    let recorder = LoggingRecorder(log.clone());
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let h = Harness::new(Outcome::Sheets(1)).await;
    h.file("One (2001).mkv", 1).await;
    h.file("Two (2002).mkv", 2).await;
    let data_dir = TempDir::new().unwrap();
    let service = TrickplayService::new(
        data_dir.path().join("trickplay"),
        TrickplayDependencies {
            libraries: h.service.libraries.clone(),
            files: h.files.clone(),
            records: Arc::new(UnwritableRecords::default()),
            generator: h.generator.clone(),
            clock: h.clock.clone(),
        },
    );

    assert!(service.run_pass().await.is_err());
    assert_eq!(h.generator.calls(), 1, "the pass ends at the first file");
    assert_eq!(
        log.gauge_history("beam_trickplay_pending").last(),
        Some(&0.0)
    );
}

/// A file whose sheets could not be made counts as a failure, whether it is
/// left for a later pass or its content does not decode; one with no video
/// to make sheets of does not.
#[tokio::test]
async fn a_file_that_could_not_be_given_sheets_is_a_failure() {
    for (outcome, failures) in [
        (Outcome::NoVideo, 0),
        (Outcome::Undecodable, 1),
        (Outcome::WriteFails, 1),
        (Outcome::ReadFails, 1),
    ] {
        let log = Arc::new(MetricLog::default());
        let recorder = LoggingRecorder(log.clone());
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let h = Harness::new(outcome).await;
        h.file("Film (2001).mkv", 9).await;

        h.service.run_pass().await.unwrap();

        assert_eq!(
            log.counter_total("beam_trickplay_failures_total"),
            failures,
            "{outcome:?}"
        );
    }
}

/// A file gone from disk cannot be opened: a failure, left for later.
#[tokio::test]
async fn a_file_that_cannot_be_opened_is_a_failure() {
    let log = Arc::new(MetricLog::default());
    let recorder = LoggingRecorder(log.clone());
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("Film (2001).mkv", 9).await;
    std::fs::remove_file(&file.path).unwrap();

    assert_eq!(h.service.run_pass().await.unwrap().deferred, 1);
    assert_eq!(log.counter_total("beam_trickplay_failures_total"), 1);
}

/// A disk with as much free as it is told, which goes down by a sheet's worth
/// each time it is measured.
#[derive(Debug)]
struct StandInDisk {
    available: Mutex<std::io::Result<u64>>,
}

const SHEET_COST: u64 = 100;

impl StandInDisk {
    fn with(available: u64) -> Arc<Self> {
        Arc::new(Self {
            available: Mutex::new(Ok(available)),
        })
    }

    fn set(&self, available: std::io::Result<u64>) {
        *self.available.lock().unwrap() = available;
    }
}

impl FreeSpace for StandInDisk {
    fn available_bytes(&self, path: &Path) -> std::io::Result<u64> {
        assert!(path.exists(), "{} cannot be measured", path.display());
        match &mut *self.available.lock().unwrap() {
            Ok(available) => {
                let now = *available;
                *available = now.saturating_sub(SHEET_COST);
                Ok(now)
            }
            Err(error) => Err(std::io::Error::from(error.kind())),
        }
    }
}

impl Harness {
    fn limited(mut self, config: TrickplayConfig, disk: Arc<StandInDisk>) -> Self {
        self.service = self.service.with_config(config, disk);
        self
    }
}

#[tokio::test]
async fn a_pass_stops_making_sheets_at_the_free_space_floor_and_resumes_above_it() {
    let floor = TrickplayConfig {
        enabled: true,
        min_free_bytes: 1_000,
    };
    // Room for exactly one: the second measurement is under the floor.
    let disk = StandInDisk::with(1_000);
    let h = Harness::new(Outcome::Sheets(1))
        .await
        .limited(floor, disk.clone());
    for name in ["a.mkv", "b.mkv", "c.mkv"] {
        h.file(name, 1).await;
    }

    let report = h.service.run_pass().await.unwrap();
    assert_eq!((report.made, report.out_of_space), (1, 2));

    // A disk nobody can measure is not written to either.
    disk.set(Err(std::io::Error::from(
        std::io::ErrorKind::PermissionDenied,
    )));
    let report = h.service.run_pass().await.unwrap();
    assert_eq!((report.made, report.out_of_space), (0, 2));

    // Being out of space is not a failure of the file: no backoff to wait out.
    disk.set(Ok(1_000_000));
    let report = h.service.run_pass().await.unwrap();
    assert_eq!((report.made, report.out_of_space), (2, 0));
}

#[tokio::test]
async fn turned_off_no_sheets_are_made_and_a_deleted_files_are_still_removed() {
    let h = Harness::new(Outcome::Sheets(1)).await;
    let file = h.file("a.mkv", 1).await;
    assert_eq!(h.service.run_pass().await.unwrap().made, 1);
    let sheets = h.file_dir(&file);
    assert!(sheets.exists());

    let h = h.limited(
        TrickplayConfig {
            enabled: false,
            min_free_bytes: 0,
        },
        StandInDisk::with(0),
    );
    h.file("b.mkv", 1).await;
    let purged = h.service.root().join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&purged).unwrap();
    assert_eq!(h.service.run_pass().await.unwrap(), PassReport::default());
    assert!(sheets.exists(), "what was made is still served");

    assert!(!purged.exists(), "a deleted file's are not kept");
}

#[test]
fn the_real_disk_reports_no_more_than_it_holds() {
    let dir = TempDir::new().unwrap();
    let stat = rustix::fs::statvfs(dir.path()).unwrap();
    let available = OsFreeSpace.available_bytes(dir.path()).unwrap();
    assert!(available <= stat.f_blocks * stat.f_frsize);
    assert!(
        OsFreeSpace
            .available_bytes(&dir.path().join("missing"))
            .is_err()
    );
}
