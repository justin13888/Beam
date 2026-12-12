//! A scan at scale (#523): a library of about 13,000 generated entries that
//! mirror real-world mess, scanned end to end.
//!
//! `scripts/gen-media-corpus.sh` builds the tree -- seeded, so every run scans
//! the same one -- and says what each file in it is, counted as it wrote it.
//! The server must agree with it file for file and title for title, finish in
//! bounded time, hold its memory flat, and neither panic nor answer a `5xx`
//! while it does.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::process::Command;
use std::time::{Duration, Instant};

use beam_test_support::e2e::StackOptions;
use beam_test_support::e2e::client::api;
use beam_test_support::e2e::wait;
use uuid::Uuid;

use crate::common::{Admin, raw_get, workspace_root};

/// The corpus every run scans.
const SEED: u32 = 523;

// The bounds below start from runs on a loaded host, in the debug build the
// tier runs: a first scan of 430 s, a rescan of 4-5 s, resident memory
// 73 MiB before the first scan and 111-118 MiB at its peak, and 12-17 MiB
// higher after the rescan than before it. The memory bounds are looser than
// twice, for the allocator's slack, but far below what a scan that held its
// files' work in memory would need.
//
// The first scan does not scale with cores: pinned to 2, 4 and 16 of them
// it took 390, under 394 and 399-430 s, so the four-vCPU runner the required
// `server-e2e` CI job uses loses nothing to its core count. What it may lose
// is per-core speed and disk latency, neither measured there, so its bound is
// nearly three times the slowest run rather than twice: still far below what a
// scan that grew quadratically with the corpus would take, and leaving the
// rest of the tier inside the job's 60-minute timeout.

/// How long the first scan of the corpus may take, from the library's
/// creation to the job's end.
const FIRST_SCAN_BOUND: Duration = Duration::from_secs(1200);

/// How long a rescan of the unchanged corpus may take: every file is stat'ed
/// and found as it was, and none is read.
const RESCAN_BOUND: Duration = Duration::from_secs(60);

/// How far the server's resident memory may rise above where it stood before
/// the first scan, at its highest while the scan ran.
const PEAK_RSS_GROWTH: u64 = 256 << 20;

/// How far the server's resident memory may rise across a rescan of the same
/// corpus: what a scan holds is released when it ends, so a second one
/// leaves memory where the first did, give or take the allocator.
const RESCAN_RSS_GROWTH: u64 = 64 << 20;

/// The library, scanned from creation to a rescan, against what the
/// generator says the tree holds: every indexed file counted, classified as
/// a movie, an episode or neither, and attached to the right number of
/// titles; every broken file indexed as one no probe could read; every
/// excluded, hidden, linked and looping path left out. The rescan finds every
/// file as it was. Throughout, the process neither panics nor answers a
/// `5xx`, and its memory stays within bounds.
#[tokio::test]
async fn scan_at_scale() {
    let mut admin = Admin::start_with(StackOptions::new().env("BEAM_ENABLE_METRICS", "true")).await;
    let script = workspace_root().join("scripts/gen-media-corpus.sh");
    let mut printed = None;
    admin.stack.library.generate("corpus", |dest| {
        let output = Command::new(&script)
            .args(["-s", &SEED.to_string()])
            .arg(dest)
            .output()
            .unwrap_or_else(|e| panic!("run {}: {e}", script.display()));
        assert!(
            output.status.success(),
            "the corpus generator failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        printed = Some(String::from_utf8(output.stdout).expect("the counts are UTF-8"));
    });
    let expected = Expected::parse(&printed.expect("the generator ran"));

    let base = admin.stack.base_url().to_owned();
    let before = Metrics::read(&base).await;

    // The first scan, from the creation that starts it.
    let started = Instant::now();
    let library = admin.create_library("Corpus", "corpus").await;
    let peak_rss = Cell::new(before.rss);
    let first = scan_to_end(&admin, &base, library, None, FIRST_SCAN_BOUND, &peak_rss).await;
    let first_took = started.elapsed();
    let after_first = Metrics::read(&base).await;

    let api::types::ScanProgress {
        total_count,
        processed_count,
        added_count,
        changed_count,
        unchanged_count,
        deferred_count,
        failed_count,
        marked_missing_count,
        restored_count,
        relinked_count,
        purged_count,
    } = first.progress;
    assert_eq!(
        (total_count, processed_count),
        (Some(expected.indexed_files), expected.indexed_files),
        "the walk found every indexed file and nothing else"
    );
    assert_eq!(
        (added_count, failed_count, deferred_count),
        (expected.indexed_files, 0, 0),
        "every file is indexed the first time, the broken ones included"
    );
    assert_eq!(
        (
            changed_count,
            unchanged_count,
            marked_missing_count,
            restored_count,
            relinked_count,
            purged_count
        ),
        (0, 0, 0, 0, 0, 0),
        "a first scan finds nothing it knew"
    );

    // File for file: what each file is, and which ones no probe could read.
    let files = admin.files(library).await;
    let count_of = |kind: api::types::FileContentType| {
        files
            .iter()
            .filter(|file| file.content_type == kind)
            .count()
    };
    assert_eq!(n(files.len()), expected.indexed_files);
    assert_eq!(
        (
            n(count_of(api::types::FileContentType::Movie)),
            n(count_of(api::types::FileContentType::Episode)),
            n(count_of(api::types::FileContentType::Unclassified)),
        ),
        (
            expected.movie_files,
            expected.episode_files,
            expected.unclassified_files
        ),
        "files by classification: (movie, episode, unclassified)"
    );
    let unreadable = files
        .iter()
        .filter(|file| file.duration_secs.is_none())
        .count();
    assert_eq!(
        n(unreadable),
        expected.broken_files,
        "exactly the broken files probed to no duration"
    );
    assert!(
        files.iter().all(|file| !file.path.starts_with(".sources")
            && !file.path.starts_with("Links/")
            && !file.path.contains("/Extras/")),
        "no hidden, linked or extras path is indexed"
    );

    // Title for title.
    let titles = admin.titles().await;
    let shows = titles.iter().filter(|title| title.is_show).count();
    assert_eq!(
        (n(titles.len()) - n(shows), n(shows)),
        (expected.movie_titles, expected.show_titles),
        "titles by kind: (movies, shows)"
    );

    // The same corpus again: found as it was, in bounded time and memory.
    let rescan_started = Instant::now();
    let started = admin
        .api
        .scan_library(library)
        .await
        .expect("start a rescan")
        .into_inner();
    let rescan_peak = Cell::new(after_first.rss);
    let rescan = scan_to_end(
        &admin,
        &base,
        library,
        Some(started.id),
        RESCAN_BOUND,
        &rescan_peak,
    )
    .await;
    let rescan_took = rescan_started.elapsed();
    // A file whose name is not valid UTF-8 is stored under a lossy path that
    // never matches the one the walk yields, so every rescan relinks it
    // rather than finding it unchanged (#541). Once that is fixed, every
    // file is unchanged and `relinked_count` is 0.
    assert_eq!(
        (
            rescan.progress.unchanged_count,
            rescan.progress.relinked_count,
            rescan.progress.added_count,
            rescan.progress.changed_count,
            rescan.progress.failed_count,
            rescan.progress.marked_missing_count,
        ),
        (
            expected.indexed_files - expected.invalid_utf8_files,
            expected.invalid_utf8_files,
            0,
            0,
            0,
            0
        ),
        "a rescan of an unchanged corpus finds every file as it was, but for #541"
    );
    let after_rescan = Metrics::read(&base).await;

    eprintln!(
        "scan_at_scale: {} entries, {} indexed; first scan {first_took:?}, rescan \
         {rescan_took:?}; RSS {} MiB before, {} MiB peak, {} MiB after, {} MiB peak on \
         rescan, {} MiB after it",
        expected.entries,
        expected.indexed_files,
        before.rss >> 20,
        peak_rss.get() >> 20,
        after_first.rss >> 20,
        rescan_peak.get() >> 20,
        after_rescan.rss >> 20,
    );
    assert!(
        first_took < FIRST_SCAN_BOUND && rescan_took < RESCAN_BOUND,
        "the scans finished in bounded time"
    );
    assert!(
        peak_rss.get().saturating_sub(before.rss) < PEAK_RSS_GROWTH,
        "the first scan held resident memory within {PEAK_RSS_GROWTH} bytes of its start: \
         {} before, {} at the peak",
        before.rss,
        peak_rss.get()
    );
    let rescan_high = rescan_peak.get().max(after_rescan.rss);
    assert!(
        rescan_high.saturating_sub(after_first.rss) < RESCAN_RSS_GROWTH,
        "a rescan left resident memory flat: {} after the first scan, {rescan_high} at most \
         after the second",
        after_first.rss
    );
    assert_eq!(
        after_rescan.server_errors,
        BTreeMap::new(),
        "no request was answered with a 5xx"
    );
    let log = admin.stack.server_log();
    assert!(
        !log.contains("panicked at"),
        "the server panicked:\n{}",
        log.lines()
            .filter(|line| line.contains("panicked at"))
            .collect::<Vec<_>>()
            .join("\n")
    );

    admin.finish().await;
}

/// Wait up to `bound` for the scan of `library` -- `job`, or the one its
/// creation started -- to succeed, sampling the server's resident memory
/// into `peak` at every poll.
async fn scan_to_end(
    admin: &Admin,
    base: &str,
    library: Uuid,
    job: Option<Uuid>,
    bound: Duration,
    peak: &Cell<u64>,
) -> api::types::ScanJob {
    let finished = wait::until("the scan of the corpus to finish", bound, || {
        let request = admin.api.get_library_scan(library);
        async move {
            let rss = Metrics::read(base).await.rss;
            peak.set(peak.get().max(rss));
            let current = request.await.map_err(|e| format!("{e:?}"))?.into_inner();
            if let Some(job) = job {
                assert_eq!(current.id, job, "another scan replaced the one awaited");
            }
            match current.state {
                api::types::ScanState::Succeeded | api::types::ScanState::Failed => Ok(current),
                other => Err(format!("{other:?} at {:?}", current.progress)),
            }
        }
    })
    .await;
    assert_eq!(
        finished.state,
        api::types::ScanState::Succeeded,
        "the scan succeeds: {:?}",
        finished.failure
    );
    finished
}

/// A count of things the test holds, as the wire's counts are typed.
fn n(count: usize) -> i64 {
    i64::try_from(count).expect("a count fits in an i64")
}

/// What the generator says the corpus holds.
#[derive(Debug)]
struct Expected {
    entries: i64,
    indexed_files: i64,
    movie_files: i64,
    episode_files: i64,
    unclassified_files: i64,
    broken_files: i64,
    invalid_utf8_files: i64,
    movie_titles: i64,
    show_titles: i64,
}

impl Expected {
    /// Read the generator's `name=value` lines; every count must be there.
    fn parse(printed: &str) -> Self {
        let counts: BTreeMap<&str, i64> = printed
            .lines()
            .map(|line| {
                let (name, value) = line
                    .split_once('=')
                    .unwrap_or_else(|| panic!("not a count: {line:?}"));
                let value = value
                    .parse()
                    .unwrap_or_else(|e| panic!("not a count: {line:?}: {e}"));
                (name, value)
            })
            .collect();
        let count = |name: &str| {
            *counts
                .get(name)
                .unwrap_or_else(|| panic!("the generator printed no {name}: {printed}"))
        };
        Self {
            entries: count("entries"),
            indexed_files: count("indexed_files"),
            movie_files: count("movie_files"),
            episode_files: count("episode_files"),
            unclassified_files: count("unclassified_files"),
            broken_files: count("broken_files"),
            invalid_utf8_files: count("invalid_utf8_files"),
            movie_titles: count("movie_titles"),
            show_titles: count("show_titles"),
        }
    }
}

/// What one render of `/metrics` says of the process.
struct Metrics {
    /// `process_resident_memory_bytes`.
    rss: u64,
    /// Every `beam_http_requests_total` series with a `5xx` status, by its
    /// labels, with its count.
    server_errors: BTreeMap<String, f64>,
}

impl Metrics {
    async fn read(base: &str) -> Self {
        let response = raw_get(base, "/metrics", None, None).await;
        assert_eq!(response.status().as_u16(), 200, "GET /metrics");
        let text = response.text().await.expect("read /metrics");
        let mut rss = None;
        let mut server_errors = BTreeMap::new();
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let Some((series, value)) = line.rsplit_once(' ') else {
                continue;
            };
            if series == "process_resident_memory_bytes" {
                let bytes: f64 = value.parse().expect("a resident memory size");
                rss = Some(bytes as u64);
            } else if series.starts_with("beam_http_requests_total{")
                && series.contains("status=\"5")
            {
                server_errors.insert(series.to_owned(), value.parse().expect("a count"));
            }
        }
        Self {
            rss: rss.unwrap_or_else(|| panic!("/metrics reports no resident memory:\n{text}")),
            server_errors,
        }
    }
}
