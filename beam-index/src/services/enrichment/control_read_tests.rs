//! [`EnrichmentControl`]'s reads over the control tests' harness: one
//! title's detail, and the paged list of the queue.

use super::*;
use beam_domain::models::{CreateEpisode, CreateMediaFile, CreateMovieEntry, FileStatus};
use beam_domain::test_utils::create_media_file;
use beam_domain::utils::media_path::EpisodeNumbering;

// ── one title's detail ──────────────────────────────────────────────────────

/// A queued title's detail is its row: status, match, attempts and the
/// position it holds in the list, under the title's own name.
#[tokio::test]
async fn a_titles_detail_is_its_row_under_its_own_name() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    let movie = h.movie("Heat", Some(1995)).await;
    let show = h.show("The Office").await;
    let target = EnrichmentTargetId::Movie(movie);
    let row = h.state(target).await.id;
    h.states
        .mark_enriched(row, "tmdb:949", 0.875, Utc::now())
        .await
        .unwrap();
    let stored = h.state(target).await;

    let detail = h.control.detail(movie).await.unwrap();

    assert_eq!(detail.target, target);
    assert_eq!((detail.title.as_str(), detail.year), ("Heat", Some(1995)));
    assert_eq!(detail.status, EnrichmentStatus::Enriched);
    assert_eq!(detail.matched_ref.as_deref(), Some("tmdb:949"));
    assert_eq!(detail.match_confidence, Some(0.875));
    assert_eq!(detail.attempts, stored.attempts);
    assert_eq!(detail.enriched_at, stored.enriched_at);
    assert_eq!(detail.updated_at, Some(stored.updated_at));
    assert_eq!(detail.position, Some(stored.list_position()));

    let show_detail = h.control.detail(show).await.unwrap();
    assert_eq!(show_detail.target, EnrichmentTargetId::Show(show));
    assert_eq!(show_detail.title, "The Office");
    assert_eq!(show_detail.status, EnrichmentStatus::Pending);
}

/// A title indexed before enrichment existed has no row yet: it reads as
/// pending with nothing tried, and holds no place in the list, until the
/// startup backfill queues it.
#[tokio::test]
async fn a_title_with_no_row_reads_as_pending_and_unplaced() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    let movie = h
        .movies
        .find_or_create_by_identity(CreateMovie::new("Alien".to_string(), Some(1979), None))
        .await
        .unwrap();

    let detail = h.control.detail(movie.id).await.unwrap();

    assert_eq!(detail.target, EnrichmentTargetId::Movie(movie.id));
    assert_eq!(detail.status, EnrichmentStatus::Pending);
    assert_eq!(detail.attempts, 0);
    assert_eq!(detail.matched_ref, None);
    assert_eq!(detail.updated_at, None);
    assert_eq!(detail.position, None);
    assert_eq!(detail.locked_fields, FieldLocks::none());
}

/// An id that names no title is refused as not found, and the refusal --
/// which the API hands a client as it is -- names the id asked for.
#[tokio::test]
async fn the_detail_of_an_unknown_id_is_not_found_and_names_it() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    h.movie("Heat", None).await;
    let unknown = Uuid::new_v4();

    let err = h.control.detail(unknown).await.unwrap_err();

    assert!(
        matches!(err, ControlError::MediaNotFound(id) if id == unknown),
        "{err:?}"
    );
    assert_eq!(err.to_string(), format!("media {unknown} not found"));
}

// ── the list ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_list_names_each_title_and_says_whether_more_follow() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    let movie = h.movie("Heat", Some(1995)).await;
    let show = h.show("The Office").await;
    let enriched = h.movie("Alien", Some(1979)).await;
    let base = Utc::now();
    let movie_row = h.state(EnrichmentTargetId::Movie(movie)).await.id;
    let show_row = h.state(EnrichmentTargetId::Show(show)).await.id;
    let enriched_row = h.state(EnrichmentTargetId::Movie(enriched)).await.id;
    h.states
        .mark_unmatched(movie_row, "no candidate", base)
        .await
        .unwrap();
    h.states
        .mark_unmatched(
            show_row,
            "no candidate",
            base + chrono::Duration::seconds(1),
        )
        .await
        .unwrap();
    h.states
        .mark_enriched(enriched_row, "tmdb:348", 0.9, base)
        .await
        .unwrap();
    let unmatched = EnrichmentListFilter {
        status: Some(EnrichmentStatus::Unmatched),
        kind: None,
    };

    let first = h
        .control
        .list(unmatched, None, NonZeroU32::MIN)
        .await
        .unwrap();
    assert_eq!(first.total, 2);
    assert!(first.has_next_page);
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].title, "The Office");
    assert_eq!(first.items[0].target, EnrichmentTargetId::Show(show));
    assert_eq!(first.items[0].last_error.as_deref(), Some("no candidate"));

    let second = h
        .control
        .list(unmatched, first.items[0].position, NonZeroU32::MIN)
        .await
        .unwrap();
    assert!(!second.has_next_page);
    assert_eq!(second.items.len(), 1);
    assert_eq!(
        (second.items[0].title.as_str(), second.items[0].year),
        ("Heat", Some(1995))
    );

    let movies = h
        .control
        .list(
            EnrichmentListFilter {
                status: None,
                kind: Some(TitleKind::Movie),
            },
            None,
            NonZeroU32::new(10).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(movies.total, 2);
    assert!(!movies.has_next_page);
}

// ── the files a title came from ─────────────────────────────────────────────

impl Harness {
    async fn library(&self, name: &str) -> Uuid {
        let root_path = std::path::PathBuf::from(format!("/videos/{name}"));
        self.libraries
            .create(CreateLibrary {
                name: name.to_string(),
                root_path,
                description: None,
            })
            .await
            .unwrap()
            .id
    }

    async fn file(&self, library_id: Uuid, path: &str, content: MediaFileContent) -> Uuid {
        self.files
            .create(CreateMediaFile {
                content: Some(content),
                status: FileStatus::Known,
                ..create_media_file(library_id, path)
            })
            .await
            .unwrap()
            .id
    }

    async fn movie_file(&self, movie_id: Uuid, library_id: Uuid, path: &str) -> Uuid {
        let entry = self
            .movies
            .find_or_create_entry(CreateMovieEntry {
                library_id,
                movie_id,
                edition: None,
            })
            .await
            .unwrap();
        self.file(library_id, path, MediaFileContent::movie(entry.id))
            .await
    }

    async fn episode_file(&self, show_id: Uuid, library_id: Uuid, number: u32) {
        let season = self.shows.find_or_create_season(show_id, 1).await.unwrap();
        let episode = self
            .shows
            .find_or_create_episode(CreateEpisode {
                season_id: season.id,
                episode_number: number,
                title: format!("Episode {number}"),
                runtime: None,
                air_date: None,
                numbering: EpisodeNumbering::Standard,
            })
            .await
            .unwrap();
        self.file(
            library_id,
            &format!("/videos/TV/The Office/{number:03}.mkv"),
            MediaFileContent::episode(episode.id),
        )
        .await;
    }
}

fn located(files: &[SourceFile]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|file| (file.library_name.as_str(), file.path.to_str().unwrap()))
        .collect()
}

/// Two titles that read alike are told apart by their files, wherever each is
/// shown; a file gone from disk is not one of them.
#[tokio::test]
async fn a_title_names_the_library_and_path_of_each_present_file_behind_it() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    let films = h.library("Films").await;
    let archive = h.library("Archive").await;
    let twenty = h.movie("20", None).await;
    let other = h.movie("20", Some(2020)).await;
    h.movie_file(twenty, films, "/videos/Films/20/b.mkv").await;
    h.movie_file(twenty, films, "/videos/Films/20/a.mkv").await;
    h.movie_file(twenty, archive, "/videos/Archive/20.mkv")
        .await;
    let gone = h.movie_file(twenty, films, "/videos/Films/20/c.mkv").await;
    h.files.mark_missing(vec![gone], Utc::now()).await.unwrap();
    h.movie_file(other, films, "/videos/Films/20 (2020).mkv")
        .await;

    let expected = vec![
        ("Archive", "/videos/Archive/20.mkv"),
        ("Films", "/videos/Films/20/a.mkv"),
        ("Films", "/videos/Films/20/b.mkv"),
    ];
    let detail = h.control.detail(twenty).await.unwrap();
    assert_eq!(located(&detail.files), expected);
    assert_eq!(detail.file_count, 3);
    let locked = h.control.set_locks(twenty, &[], ADMIN).await.unwrap();
    assert_eq!(located(&locked.files), expected);

    let page = h
        .control
        .list(
            EnrichmentListFilter::default(),
            None,
            NonZeroU32::new(10).unwrap(),
        )
        .await
        .unwrap();
    let listed = |id| {
        let item = page.items.iter().find(|item| item.target.id() == id);
        located(&item.unwrap().files)
    };
    assert_eq!(listed(twenty), expected);
    assert_eq!(
        listed(other),
        vec![("Films", "/videos/Films/20 (2020).mkv")]
    );
}

#[tokio::test]
async fn the_list_gives_a_long_shows_first_files_and_its_detail_every_one() {
    let h = Harness::new(InMemoryEnrichmentProvider::new(&["tmdb"]));
    let library = h.library("TV").await;
    let show = h.show("The Office").await;
    let count = MAX_LISTED_FILES as u32 + 1;
    for number in (1..=count).rev() {
        h.episode_file(show, library, number).await;
    }

    let page = h
        .control
        .list(EnrichmentListFilter::default(), None, NonZeroU32::MIN)
        .await
        .unwrap();
    let listed = &page.items[0];
    assert_eq!(listed.files.len(), MAX_LISTED_FILES);
    assert_eq!(listed.file_count, u64::from(count));

    let detail = h.control.detail(show).await.unwrap();
    assert_eq!(detail.files.len(), count as usize);
    assert_eq!(detail.files[..MAX_LISTED_FILES], listed.files[..]);
}
