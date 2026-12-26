//! The order a scan indexes files in (issue #653): the pure rounds first,
//! then a scan of a real directory, seen through the order it probes in.

use proptest::prelude::*;
use tempfile::TempDir;

use super::test_harness::{
    IndexServiceBuilder, IndexStores, make_library_in_tempdir, make_video_metadata,
};
use super::*;
use crate::probe::metadata::MetadataError;
use beam_domain::models::watch_state::RecordProgress;
use beam_domain::repositories::watch_state::MockWatchStateRepository;
use beam_domain::repositories::watch_state::in_memory::InMemoryWatchStateRepository;
use beam_domain::services::TestClock;

// ─── The rounds ──────────────────────────────────────────────────────────────

fn root() -> PathBuf {
    PathBuf::from("/media")
}

fn unindexed(rel: &str, size: u64) -> OrderedFile {
    OrderedFile {
        path: root().join(rel),
        size,
        settled: false,
    }
}

fn indexed(rel: &str) -> OrderedFile {
    OrderedFile {
        settled: true,
        ..unindexed(rel, 1)
    }
}

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).expect("a valid instant")
}

fn watching(played: &[(&str, i64)]) -> Viewers {
    Viewers::new(
        played
            .iter()
            .map(|(rel, secs)| (Path::new(*rel), at(*secs))),
    )
}

fn round(order: &mut BrowseOrder, viewers: &Viewers) -> Vec<String> {
    order
        .next_round(viewers)
        .iter()
        .map(|path| relative_to(&root(), path).to_string_lossy().into_owned())
        .collect()
}

/// Every round of `files`, with nobody's place changing meanwhile.
fn rounds(files: Vec<OrderedFile>, viewers: &Viewers) -> Vec<Vec<String>> {
    let mut order = BrowseOrder::new(&root(), files);
    std::iter::from_fn(|| {
        let round = round(&mut order, viewers);
        (!round.is_empty()).then_some(round)
    })
    .collect()
}

fn episodes(show: &str, numbers: std::ops::RangeInclusive<u32>) -> Vec<OrderedFile> {
    numbers
        .map(|n| unindexed(&format!("{show}/Season 01/{show} S01E{n:02}.mkv"), 1))
        .collect()
}

fn episode(show: &str, n: u32) -> String {
    format!("{show}/Season 01/{show} S01E{n:02}.mkv")
}

/// A long show waits for every film and every other show's first episode,
/// then goes one episode a round.
#[test]
fn every_film_and_first_episode_comes_before_any_second_episode() {
    let mut files = episodes("Andor", 1..=3);
    files.reverse();
    files.push(unindexed("Zodiac (2007).mkv", 1));
    files.extend(episodes("Severance", 1..=2));
    files.push(unindexed("Heat (1995).mkv", 1));

    assert_eq!(
        rounds(files, &Viewers::default()),
        [
            vec![
                episode("Andor", 1),
                "Heat (1995).mkv".to_string(),
                episode("Severance", 1),
                "Zodiac (2007).mkv".to_string(),
            ],
            vec![episode("Andor", 2), episode("Severance", 2)],
            vec![episode("Andor", 3)],
        ]
    );
}

#[test]
fn a_shows_specials_come_after_its_seasons() {
    let files = vec![
        unindexed("Andor/Specials/Andor S00E01.mkv", 1),
        unindexed("Andor/Season 2/Andor S02E01.mkv", 1),
        unindexed("Andor/Season 1/Andor S01E10.mkv", 1),
        unindexed("Andor/Season 1/Andor S01E09.mkv", 1),
    ];

    assert_eq!(
        rounds(files, &Viewers::default()).concat(),
        [
            "Andor/Season 1/Andor S01E09.mkv",
            "Andor/Season 1/Andor S01E10.mkv",
            "Andor/Season 2/Andor S02E01.mkv",
            "Andor/Specials/Andor S00E01.mkv",
        ]
    );
}

/// The show watched last leads each round, a show being watched continues
/// from its viewer's episode, and what they passed over still follows.
#[test]
fn shows_being_watched_lead_from_where_their_viewers_are() {
    let mut files = episodes("Andor", 1..=2);
    files.extend(episodes("Lost", 1..=5));
    files.extend(episodes("Severance", 1..=2));
    let (lost, severance) = (episode("Lost", 3), episode("Severance", 1));

    assert_eq!(
        rounds(files, &watching(&[(&lost, 10), (&severance, 20)])),
        [
            vec![
                episode("Severance", 1),
                episode("Lost", 1),
                episode("Andor", 1)
            ],
            vec![
                episode("Severance", 2),
                episode("Lost", 4),
                episode("Andor", 2)
            ],
            vec![episode("Lost", 5)],
            vec![episode("Lost", 2)],
            vec![episode("Lost", 3)],
        ]
    );
}

/// With several viewers the latest play is the one followed; a bulk mark
/// stamps many episodes at once, and the furthest of them counts.
#[test]
fn the_latest_play_is_followed_then_the_furthest_in() {
    let (second, fourth, sixth) = (episode("Lost", 2), episode("Lost", 4), episode("Lost", 6));
    for played in [
        [(&*sixth, 5), (&*fourth, 10), (&*second, 10)],
        [(&*second, 10), (&*fourth, 10), (&*sixth, 5)],
    ] {
        assert_eq!(
            rounds(episodes("Lost", 1..=6), &watching(&played))[1],
            [episode("Lost", 5)]
        );
    }
}

/// Where the viewers are is read again before each round.
#[test]
fn a_show_taken_up_between_rounds_leads_the_next() {
    let mut files = episodes("Andor", 1..=4);
    files.extend(episodes("Lost", 1..=4));
    let mut order = BrowseOrder::new(&root(), files);
    round(&mut order, &Viewers::default());
    round(&mut order, &Viewers::default());

    let lost = episode("Lost", 2);
    assert_eq!(
        round(&mut order, &watching(&[(&lost, 1)])),
        [episode("Lost", 3), episode("Andor", 3)]
    );
}

/// Lower versions wait until every title has its best one.
#[test]
fn each_titles_best_version_comes_first_and_the_rest_after_every_best() {
    let mut files = vec![
        unindexed("Heat (1995)/Heat (1995) 720p.mkv", 900),
        unindexed("Heat (1995)/Heat (1995) 2160p.mkv", 500),
        unindexed("Heat (1995)/Heat (1995) 1080p.mkv", 800),
    ];
    files.extend(episodes("Lost", 1..=3));

    assert_eq!(
        rounds(files, &Viewers::default()).concat(),
        [
            "Heat (1995)/Heat (1995) 2160p.mkv".to_string(),
            episode("Lost", 1),
            episode("Lost", 2),
            episode("Lost", 3),
            "Heat (1995)/Heat (1995) 1080p.mkv".to_string(),
            "Heat (1995)/Heat (1995) 720p.mkv".to_string(),
        ]
    );
}

#[test]
fn versions_are_ordered_by_size_unless_every_name_states_a_resolution() {
    for (case, files, best) in [
        (
            "one name says nothing",
            [("Heat (1995).mkv", 900), ("Heat (1995) 1080p.mp4", 100)],
            "Heat (1995).mkv",
        ),
        (
            "the resolutions agree",
            [
                ("Heat (1995) 1080p x265.mkv", 100),
                ("Heat (1995) 1080p Remux.mkv", 900),
            ],
            "Heat (1995) 1080p Remux.mkv",
        ),
        (
            "a UHD source encoded at 1080p",
            [
                ("Heat (1995) UHD BluRay 1080p.mkv", 900),
                ("Heat (1995) 4K.mkv", 100),
            ],
            "Heat (1995) 4K.mkv",
        ),
        (
            "the folder states it",
            [
                ("Heat (1995) 2160p/heat.mkv", 100),
                ("Heat (1995) 720p/heat.mkv", 900),
            ],
            "Heat (1995) 2160p/heat.mkv",
        ),
    ] {
        let files = files
            .iter()
            .map(|(rel, size)| unindexed(rel, *size))
            .collect();
        assert_eq!(
            rounds(files, &Viewers::default()).concat()[0],
            best,
            "{case}"
        );
    }
}

/// Half a film cannot be watched, so its parts are one turn, in play order.
#[test]
fn a_film_split_across_files_is_indexed_whole() {
    let files = vec![
        unindexed("Heat (1995) - CD2.avi", 1),
        unindexed("Heat (1995) - CD1.avi", 1),
        unindexed("Ronin (1998)/Disc 2/VIDEO_TS/VTS_01_1.VOB", 1),
        unindexed("Ronin (1998)/Disc 1/VIDEO_TS/VTS_01_1.VOB", 1),
        unindexed("Ronin (1998)/Disc 1/VIDEO_TS/VTS_01_2.VOB", 1),
    ];

    assert_eq!(
        rounds(files, &Viewers::default()),
        [vec![
            "Heat (1995) - CD1.avi",
            "Heat (1995) - CD2.avi",
            "Ronin (1998)/Disc 1/VIDEO_TS/VTS_01_1.VOB",
            "Ronin (1998)/Disc 1/VIDEO_TS/VTS_01_2.VOB",
            "Ronin (1998)/Disc 2/VIDEO_TS/VTS_01_1.VOB",
        ]]
    );
}

/// A folder whose files name no episode cannot take the first round over.
#[test]
fn files_that_cannot_be_classified_take_turns_by_folder() {
    let files = vec![
        unindexed("Lost/Season 01/Pilot.mkv", 1),
        unindexed("Lost/Season 01/Tabula Rasa.mkv", 1),
        unindexed("Zodiac (2007).mkv", 1),
    ];

    assert_eq!(
        rounds(files, &Viewers::default()),
        [
            vec!["Lost/Season 01/Pilot.mkv", "Zodiac (2007).mkv"],
            vec!["Lost/Season 01/Tabula Rasa.mkv"],
        ]
    );
}

/// A scan that resumes an interrupted one evens the shows out: the one it
/// had got further into waits for the rest to catch up.
#[test]
fn episodes_already_indexed_still_count_towards_a_shows_turn() {
    let mut files: Vec<OrderedFile> = (1..=3).map(|n| indexed(&episode("Andor", n))).collect();
    files.extend(episodes("Andor", 4..=4));
    files.push(indexed(&episode("Lost", 1)));
    files.extend(episodes("Lost", 2..=4));

    assert_eq!(
        rounds(files, &Viewers::default()),
        [
            vec![episode("Lost", 2)],
            vec![episode("Lost", 3)],
            vec![episode("Andor", 4), episode("Lost", 4)],
        ]
    );
}

proptest! {
    /// Whatever the library holds, and however its viewers move about while
    /// the scan runs, every file not yet indexed is handed out exactly once
    /// and none of the others is.
    #[test]
    fn every_file_is_handed_out_exactly_once(
        files in proptest::collection::btree_map(
            prop_oneof![
                (0u32..4, 0u32..3, 0u32..6, 0u32..3).prop_map(|(show, season, episode, version)| {
                    format!("Show {show}/Season {season}/Show {show} S{season:02}E{episode:02} v{version}.mkv")
                }),
                (0u32..4, 0u32..3).prop_map(|(film, version)| format!("Film {film} (2001) v{version}.mkv")),
                (0u32..3, 1u32..4).prop_map(|(film, part)| format!("Split {film} (2001) - CD{part}.mkv")),
                (0u32..6).prop_map(|n| format!("Loose/Season 1/clip {}.mkv", ["a", "b", "c", "d", "e", "f"][n as usize])),
            ],
            (0u64..3, any::<bool>()),
            0..40,
        ),
        plays in proptest::collection::vec((0u32..4, 0u32..3, 0u32..6, 0i64..5), 0..20),
    ) {
        let expected: Vec<String> = files
            .iter()
            .filter(|(_, (_, settled))| !settled)
            .map(|(rel, _)| rel.clone())
            .collect();
        let mut order = BrowseOrder::new(
            &root(),
            files.iter().map(|(rel, (size, settled))| OrderedFile {
                settled: *settled,
                ..unindexed(rel, *size)
            }),
        );
        let mut plays = plays.into_iter();
        let mut handed_out = Vec::new();
        while !order.is_empty() {
            let viewers = match plays.next() {
                Some((show, season, episode, secs)) => {
                    let rel = format!("Show {show}/Season {season}/Show {show} S{season:02}E{episode:02}.mkv");
                    watching(&[(&rel, secs)])
                }
                None => Viewers::default(),
            };
            let files = round(&mut order, &viewers);
            prop_assert!(!files.is_empty(), "a round that hands out nothing never ends");
            handed_out.extend(files);
        }
        handed_out.sort();
        prop_assert_eq!(handed_out, expected);
    }
}

// ─── A scan ──────────────────────────────────────────────────────────────────

/// What the scan did, in order.
type Log = Arc<parking_lot::Mutex<Vec<String>>>;

/// A prober that notes the order files reach it in and, on reaching one a
/// test names, has a viewer play another: someone watching while the scan
/// runs.
#[derive(Debug)]
struct WatchedProber {
    root: PathBuf,
    probed: Log,
    /// While probing the first path, play the second.
    plays: Option<(String, String)>,
    files: Arc<dyn FileRepository>,
    watch_state: Arc<InMemoryWatchStateRepository>,
}

#[async_trait::async_trait]
impl MediaInfoService for WatchedProber {
    async fn get_video_metadata(
        &self,
        file: LibraryFile,
    ) -> Result<VideoFileMetadata, MetadataError> {
        let rel = relative_to(&self.root, file.path())
            .to_string_lossy()
            .into_owned();
        self.probed.lock().push(rel.clone());
        if let Some((during, played)) = &self.plays
            && *during == rel
        {
            play(
                self.files.as_ref(),
                self.watch_state.as_ref(),
                &self.root.join(played),
                Uuid::from_u128(2),
            )
            .await;
        }
        Ok(make_video_metadata())
    }
}

/// Play the indexed episode at `path`, of `show_id`, part of the way through.
async fn play(
    files: &dyn FileRepository,
    watch_state: &InMemoryWatchStateRepository,
    path: &Path,
    show_id: Uuid,
) {
    let file = files
        .find_by_path(path)
        .await
        .unwrap()
        .expect("only an indexed file is played");
    watch_state
        .record_progress(RecordProgress {
            user_id: Uuid::from_u128(1),
            target: WatchTarget::Episode {
                episode_id: file.id,
                show_id,
            },
            file_id: file.id,
            position_secs: 10.0,
            duration_secs: Some(100.0),
            finishes_title: true,
        })
        .await
        .unwrap();
}

/// Hashes a file to its size, noting it: files of one size have one content.
#[derive(Debug)]
struct SizeHasher {
    hashed: Log,
}

#[async_trait::async_trait]
impl HashService for SizeHasher {
    async fn hash_async(&self, file: std::fs::File) -> std::io::Result<u64> {
        let size = file.metadata()?.len();
        self.hashed.lock().push(format!("hash of {size} bytes"));
        Ok(size)
    }
}

struct Scanned {
    dir: TempDir,
    library: Library,
    stores: IndexStores,
    prober: Arc<WatchedProber>,
    clock: Arc<TestClock>,
    service: LocalIndexService,
}

impl Scanned {
    /// A library whose viewer plays `plays.1` while the scan probes
    /// `plays.0`.
    async fn new(plays: Option<(String, String)>) -> Self {
        Self::reading(plays, |watch_state| watch_state).await
    }

    /// The same, the scan reading where viewers are from what `read` makes
    /// of the store they play into.
    async fn reading(
        plays: Option<(String, String)>,
        read: impl FnOnce(Arc<InMemoryWatchStateRepository>) -> Arc<dyn WatchStateRepository>,
    ) -> Self {
        let clock = Arc::new(TestClock::starting_at(at(1_800_000_000)));
        let watch_state = Arc::new(InMemoryWatchStateRepository::new(clock.clone()));
        let dir = TempDir::new().unwrap();
        let stores = IndexStores::wired();
        let library = make_library_in_tempdir(&stores.library_repo, &dir).await;
        let prober = Arc::new(WatchedProber {
            root: dir.path().to_path_buf(),
            probed: Log::default(),
            plays,
            files: stores.file_repo.clone(),
            watch_state: watch_state.clone(),
        });
        let service = IndexServiceBuilder::new()
            .stores(&stores)
            .hash_service(Arc::new(SizeHasher {
                hashed: prober.probed.clone(),
            }))
            .media_info(prober.clone())
            .progress_repo(read(watch_state))
            .build();
        Self {
            dir,
            library,
            stores,
            prober,
            clock,
            service,
        }
    }

    fn write(&self, rel: &str, size: usize) {
        let path = self.dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0; size]).unwrap();
    }

    /// What one scan hashed and probed, in order.
    async fn scan_log(&self) -> Vec<String> {
        self.service.scan_library(self.library.id).await.unwrap();
        std::mem::take(&mut *self.prober.probed.lock())
    }

    /// The files probed by one scan, in order.
    async fn scan(&self) -> Vec<String> {
        let mut log = self.scan_log().await;
        log.retain(|entry| !entry.starts_with("hash of"));
        log
    }
}

/// Someone starts a show as soon as its first episodes are in: the rest of
/// the scan indexes that show ahead of the others, from where they are.
#[tokio::test]
async fn a_scan_follows_what_is_watched_while_it_runs() {
    let h = Scanned::new(Some((episode("Lost", 2), episode("Lost", 1)))).await;
    for (n, show) in ["Andor", "Lost"].iter().enumerate() {
        for e in 1..=3 {
            h.write(&episode(show, e), 10 * n + e as usize);
        }
    }
    h.write("Zodiac (2007).mkv", 100);

    assert_eq!(
        h.scan().await,
        [
            episode("Andor", 1),
            episode("Lost", 1),
            "Zodiac (2007).mkv".to_string(),
            episode("Andor", 2),
            episode("Lost", 2),
            episode("Lost", 3),
            episode("Andor", 3),
        ]
    );
}

/// A file played before the scan counts; a later play of another library's
/// file, whose path spells a show this one has too, does not.
#[tokio::test]
async fn a_rescan_continues_from_an_earlier_play_in_its_own_library_only() {
    let h = Scanned::new(None).await;
    for (n, show) in ["Andor", "Lost"].iter().enumerate() {
        h.write(&episode(show, 1), 10 * n + 1);
    }
    h.scan().await;
    let elsewhere = PathBuf::from("/elsewhere").join(episode("Andor", 1));
    let own = h
        .stores
        .file_repo
        .find_by_path(&h.dir.path().join(episode("Andor", 1)))
        .await
        .unwrap()
        .expect("indexed by the first scan");
    h.stores
        .file_repo
        .create(CreateMediaFile {
            library_id: Uuid::from_u128(9),
            path: elsewhere.clone(),
            hash: own.hash,
            size_bytes: own.size_bytes,
            mtime: own.mtime,
            identity: own.identity,
            mime_type: own.mime_type,
            duration: own.duration,
            container_format: own.container_format,
            content: own.content,
            status: own.status,
            classifier_version: own.classifier_version,
            container_tags: own.container_tags,
        })
        .await
        .unwrap();
    let files = h.stores.file_repo.as_ref();
    let watch_state = &h.prober.watch_state;
    let lost = h.dir.path().join(episode("Lost", 1));
    play(files, watch_state, &lost, Uuid::from_u128(2)).await;
    h.clock.advance(Duration::from_secs(60));
    play(files, watch_state, &elsewhere, Uuid::from_u128(3)).await;
    for (n, show) in ["Andor", "Lost"].iter().enumerate() {
        h.write(&episode(show, 2), 10 * n + 2);
    }

    assert_eq!(h.scan().await, [episode("Lost", 2), episode("Andor", 2)]);
}

/// What is already indexed is visited before anything new, as the walk
/// listed it: each such file costs only a stat.
#[tokio::test]
async fn files_already_indexed_are_visited_before_the_new_ones() {
    let h = Scanned::new(None).await;
    let rels = [
        ("Zodiac (2007).mkv", true),
        ("Andor/Season 01/Andor S01E01.mkv", false),
        ("Lost/Season 01/Lost S01E02.mkv", true),
        ("Heat (1995).mkv", false),
        ("Lost/Season 01/Lost S01E01.mkv", true),
    ];
    let files = rels
        .iter()
        .map(|(rel, settled)| OrderedFile {
            path: h.dir.path().join(rel),
            size: 1,
            settled: *settled,
        })
        .collect();
    let mut queue = BrowseQueue::new(&h.library, files);
    let mut visited = Vec::new();
    while let Some(path) = queue.next(&h.service).await {
        visited.push(
            relative_to(h.dir.path(), &path)
                .to_string_lossy()
                .into_owned(),
        );
    }

    assert_eq!(
        visited,
        [
            "Zodiac (2007).mkv",
            "Lost/Season 01/Lost S01E02.mkv",
            "Lost/Season 01/Lost S01E01.mkv",
            "Andor/Season 01/Andor S01E01.mkv",
            "Heat (1995).mkv",
        ]
    );
}

/// A row never hashed, or whose probe never succeeded, has its file read
/// again, so it waits its turn among the new files and does not hold them up.
#[tokio::test]
async fn a_row_still_to_hash_or_probe_takes_its_turn_with_the_new_files() {
    for (case, hash, probe) in [
        ("unhashed", Some(0), ProbeUpdate::Keep),
        ("unprobed", None, ProbeUpdate::Clear),
    ] {
        let h = Scanned::new(None).await;
        for e in 1..=2 {
            h.write(&episode("Andor", e), e as usize);
        }
        h.scan().await;
        for e in 1..=2 {
            let row = h
                .stores
                .file_repo
                .find_by_path(&h.dir.path().join(episode("Andor", e)))
                .await
                .unwrap()
                .expect("indexed by the first scan");
            h.stores
                .file_repo
                .update(UpdateMediaFile {
                    id: row.id,
                    hash,
                    size_bytes: None,
                    mtime: None,
                    identity: None,
                    probe: probe.clone(),
                    content: None,
                    status: None,
                })
                .await
                .unwrap();
        }
        h.write("Heat (1995).mkv", 20);

        assert_eq!(
            h.scan().await,
            [
                episode("Andor", 1),
                "Heat (1995).mkv".to_string(),
                episode("Andor", 2),
            ],
            "{case}"
        );
    }
}

/// Not knowing where the viewers are costs the scan its order, nothing else.
#[tokio::test]
async fn a_scan_that_cannot_read_watch_state_still_indexes_everything() {
    let mut unreadable = MockWatchStateRepository::new();
    unreadable
        .expect_files_of_shows_being_watched()
        .returning(|| Err(DbErr::Custom("the store is away".to_string())));
    let h = Scanned::reading(None, |_| Arc::new(unreadable)).await;
    for e in 1..=3 {
        h.write(&episode("Lost", e), e as usize);
    }

    assert_eq!(
        h.scan().await,
        [episode("Lost", 1), episode("Lost", 2), episode("Lost", 3)]
    );
}

/// A file gone from an unfinished library does not have everything new
/// hashed before any of it is added: only a new file of the size that went
/// could be the one that moved, and that one still keeps its row.
#[tokio::test]
async fn only_a_new_file_the_size_of_one_that_went_is_hashed_ahead() {
    let h = Scanned::new(None).await;
    h.write(&episode("Lost", 1), 7);
    h.scan().await;
    std::fs::remove_file(h.dir.path().join(episode("Lost", 1))).unwrap();
    h.write("Lost/Lost S01E01.mkv", 7);
    h.write("Heat (1995).mkv", 20);
    h.write("Ronin (1998).mkv", 30);

    assert_eq!(
        h.scan_log().await,
        [
            "hash of 7 bytes",
            "hash of 20 bytes",
            "Heat (1995).mkv",
            "hash of 30 bytes",
            "Ronin (1998).mkv",
        ],
        "the moved file is hashed ahead and, relinked, not probed"
    );
}
