use async_trait::async_trait;
use sea_orm::DbErr;

use crate::models::access::AccessPolicy;
use crate::models::catalog::{CatalogLanguages, CatalogPosition, CatalogQuery, CatalogSortField};

/// The catalogue read model: browse and search over movies and shows together
/// (issue #187).
///
/// Only **live** titles are listed -- a movie with a present file, a show with
/// an episode that has one (issues #179, #183). A title whose files are all
/// missing, or that never had one, is absent from every page and every filter,
/// though a read by id through its own repository still resolves it.
///
/// A page is ordered by `query.sort` with the `(id, kind)` tie-break, a missing
/// value after every present one in both directions (see
/// [`CatalogPosition::display_cmp`]). It is returned in that display order
/// whichever way `query.seek` runs, and holds at most `query.limit` rows: the
/// first ones after the seek position, or the last ones before it. The seek
/// position need not be a listed title any more -- a page after a title that
/// has since left the listing continues exactly where it was.
///
/// A seek position whose key is not a value of `query.sort.field` is refused,
/// and so is a [`CatalogSortField::Relevance`] sort with no `query` filter to
/// rank by.
///
/// [`CatalogSortField::Relevance`]: crate::models::catalog::CatalogSortField::Relevance
#[cfg_attr(any(test, feature = "test-utils"), mockall::automock)]
#[async_trait]
pub trait CatalogRepository: Send + Sync + std::fmt::Debug {
    /// One page of positions; the caller reads the titles themselves by id.
    async fn browse(&self, query: &CatalogQuery) -> Result<Vec<CatalogPosition>, DbErr>;

    /// The languages [`Self::browse`] can be narrowed to for a caller with
    /// `access`: a language is listed exactly when filtering by it lists
    /// some title. One only hidden titles or missing files carry is not.
    async fn languages(&self, access: &AccessPolicy) -> Result<CatalogLanguages, DbErr>;
}

/// The error a position keyed for another field is refused with.
#[must_use]
pub fn mismatched_position(query: &CatalogQuery) -> Option<DbErr> {
    let position = query.position()?;
    (position.key.field() != query.sort.field).then(|| {
        DbErr::Custom(format!(
            "a {:?} position cannot seek a listing sorted by {:?}",
            position.key.field(),
            query.sort.field
        ))
    })
}

/// The error a relevance sort with nothing to rank by is refused with.
#[must_use]
pub fn unranked_relevance(query: &CatalogQuery) -> Option<DbErr> {
    (query.sort.field == CatalogSortField::Relevance && query.filters.query.is_none()).then(|| {
        DbErr::Custom("a listing sorted by relevance needs a query to rank by".to_string())
    })
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use std::collections::{BTreeSet, HashMap};
    use std::sync::Arc;

    use uuid::Uuid;

    use super::*;
    use crate::models::catalog::{CatalogFilters, Seek, SortKey, TitleKind};
    use crate::models::file::MediaFileContent;
    use crate::models::language_preferences::LanguageCode;
    use crate::models::stream::StreamMetadata;
    use crate::repositories::file::in_memory::InMemoryFileRepository;
    use crate::repositories::genre::in_memory::InMemoryGenreRepository;
    use crate::repositories::movie::in_memory::InMemoryMovieRepository;
    use crate::repositories::show::in_memory::InMemoryShowRepository;
    use crate::repositories::sidecar_subtitle::in_memory::InMemorySidecarSubtitleRepository;
    use crate::repositories::stream::in_memory::InMemoryMediaStreamRepository;

    /// A rough, offline substitute for Postgres trigram similarity: scores how
    /// well `title` matches `query` so this double ranks results in the same
    /// *shape* the SQL catalogue does (exact > starts-with > contains > no
    /// match), without needing `pg_trgm`.
    ///
    /// Returns `0.0` for no match (the caller excludes these), `1.0` for an
    /// empty query or a substring match, `2.0` for a prefix match and `3.0`
    /// for an exact (case-insensitive) match -- a value in `[0.0, 3.0]`,
    /// higher is better.
    fn title_match_score(title: &str, query: &str) -> f64 {
        let title_lower = title.to_lowercase();
        let query_lower = query.to_lowercase();
        if query_lower.is_empty() {
            return 1.0;
        }
        if title_lower == query_lower {
            3.0
        } else if title_lower.starts_with(&query_lower) {
            2.0
        } else if title_lower.contains(&query_lower) {
            1.0
        } else {
            0.0
        }
    }

    /// The in-memory double, reading the movie, show and genre doubles a test
    /// writes through. Liveness comes from the file double those title doubles
    /// are linked to; an unlinked title double treats every title as live.
    /// No title has a language until [`Self::with_tracks`] links the doubles
    /// that know one.
    #[derive(Debug)]
    pub struct InMemoryCatalogRepository {
        movies: Arc<InMemoryMovieRepository>,
        shows: Arc<InMemoryShowRepository>,
        genres: Arc<InMemoryGenreRepository>,
        tracks: Option<Tracks>,
    }

    /// Where a title's files and their languages are read.
    #[derive(Debug)]
    struct Tracks {
        files: Arc<InMemoryFileRepository>,
        streams: Arc<InMemoryMediaStreamRepository>,
        sidecars: Arc<InMemorySidecarSubtitleRepository>,
    }

    /// The languages one file can be watched in.
    #[derive(Debug, Clone, Default)]
    struct FileLanguages {
        audio: BTreeSet<LanguageCode>,
        subtitle: BTreeSet<LanguageCode>,
    }

    impl InMemoryCatalogRepository {
        pub fn new(
            movies: Arc<InMemoryMovieRepository>,
            shows: Arc<InMemoryShowRepository>,
            genres: Arc<InMemoryGenreRepository>,
        ) -> Self {
            Self {
                movies,
                shows,
                genres,
                tracks: None,
            }
        }

        /// Read the language filters from these doubles.
        #[must_use]
        pub fn with_tracks(
            mut self,
            files: Arc<InMemoryFileRepository>,
            streams: Arc<InMemoryMediaStreamRepository>,
            sidecars: Arc<InMemorySidecarSubtitleRepository>,
        ) -> Self {
            self.tracks = Some(Tracks {
                files,
                streams,
                sidecars,
            });
            self
        }

        /// The languages of each present file, by the id of its title.
        fn languages_by_title(&self) -> HashMap<Uuid, Vec<FileLanguages>> {
            let mut by_title: HashMap<Uuid, Vec<FileLanguages>> = HashMap::new();
            let Some(tracks) = &self.tracks else {
                return by_title;
            };
            let files: Vec<_> = tracks
                .files
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|file| file.missing_since.is_none())
                .cloned()
                .collect();
            for file in files {
                let title = match file.content {
                    Some(MediaFileContent::Movie { movie_entry_id, .. }) => self
                        .movies
                        .entries
                        .lock()
                        .unwrap()
                        .get(&movie_entry_id)
                        .map(|entry| entry.movie_id),
                    Some(MediaFileContent::Episode { episode_id, .. }) => {
                        let episodes = self.shows.episodes.lock().unwrap();
                        let seasons = self.shows.seasons.lock().unwrap();
                        episodes
                            .get(&episode_id)
                            .and_then(|episode| seasons.get(&episode.season_id))
                            .map(|season| season.show_id)
                    }
                    None => None,
                };
                if let Some(title) = title {
                    by_title
                        .entry(title)
                        .or_default()
                        .push(tracks.languages_of(file.id));
                }
            }
            by_title
        }

        /// Every live title `access` admits.
        fn candidates(&self, access: &AccessPolicy) -> Vec<Candidate> {
            let live_movies = self.movies.live_movie_ids();
            let live_shows = self.shows.live_show_ids();
            let mut languages = self.languages_by_title();
            let mut candidates: Vec<Candidate> = Vec::new();
            for movie in self.movies.movies.lock().unwrap().values() {
                if live_movies
                    .as_ref()
                    .is_some_and(|live| !live.contains(&movie.id))
                {
                    continue;
                }
                if !access.admits_title(
                    &self.movies.libraries_of(movie.id),
                    movie.content_rating.as_deref(),
                ) {
                    continue;
                }
                candidates.push(Candidate {
                    kind: TitleKind::Movie,
                    id: movie.id,
                    languages: languages.remove(&movie.id).unwrap_or_default(),
                    title: movie.title.clone(),
                    year: movie.year,
                    rating: movie.rating_tmdb,
                    created_at: movie.created_at,
                    runtime_mins: movie.runtime.map(|d| (d.as_secs() / 60) as i32),
                    genre_slugs: self
                        .genres
                        .genres_for_movie(movie.id)
                        .into_iter()
                        .map(|g| g.slug)
                        .collect(),
                });
            }
            for show in self.shows.shows.lock().unwrap().values() {
                if live_shows
                    .as_ref()
                    .is_some_and(|live| !live.contains(&show.id))
                {
                    continue;
                }
                if !access.admits_title(
                    &self.shows.libraries_of(show.id),
                    show.content_rating.as_deref(),
                ) {
                    continue;
                }
                candidates.push(Candidate {
                    kind: TitleKind::Show,
                    id: show.id,
                    languages: languages.remove(&show.id).unwrap_or_default(),
                    title: show.title.clone(),
                    year: show.year,
                    rating: show.rating_tmdb,
                    created_at: show.created_at,
                    runtime_mins: None,
                    genre_slugs: self
                        .genres
                        .genres_for_show(show.id)
                        .into_iter()
                        .map(|g| g.slug)
                        .collect(),
                });
            }
            candidates
        }
    }

    impl Tracks {
        fn languages_of(&self, file_id: Uuid) -> FileLanguages {
            let code = |tag: &Option<String>| tag.as_deref().and_then(LanguageCode::parse);
            let mut languages = FileLanguages::default();
            let streams = self.streams.streams.lock().unwrap();
            for stream in streams.get(&file_id).into_iter().flatten() {
                match &stream.metadata {
                    StreamMetadata::Audio(audio) => languages.audio.extend(code(&audio.language)),
                    StreamMetadata::Subtitle(subtitle) if !subtitle.is_forced => {
                        languages.subtitle.extend(code(&subtitle.language));
                    }
                    StreamMetadata::Subtitle(_) | StreamMetadata::Video(_) => {}
                }
            }
            let sidecars = self.sidecars.rows.lock().unwrap();
            for row in sidecars.values() {
                if row.file_id == file_id && !row.info.is_forced {
                    languages.subtitle.extend(code(&row.info.language));
                }
            }
            languages
        }
    }

    /// The fields a filter or a sort reads, for either kind.
    struct Candidate {
        kind: TitleKind,
        id: uuid::Uuid,
        title: String,
        year: Option<u32>,
        rating: Option<f32>,
        created_at: chrono::DateTime<chrono::Utc>,
        runtime_mins: Option<i32>,
        genre_slugs: Vec<String>,
        /// Of each present file.
        languages: Vec<FileLanguages>,
    }

    fn admitted(candidate: &Candidate, filters: &CatalogFilters) -> bool {
        let CatalogFilters {
            kind,
            query,
            genre_slug,
            year,
            year_from,
            year_to,
            min_rating,
            audio_language,
            subtitle_language,
        } = filters;
        kind.is_none_or(|kind| kind == candidate.kind)
            && query
                .as_deref()
                .is_none_or(|q| title_match_score(&candidate.title, q) > 0.0)
            && genre_slug
                .as_deref()
                .is_none_or(|slug| candidate.genre_slugs.iter().any(|s| s == slug))
            && year.is_none_or(|y| candidate.year.is_some_and(|c| i64::from(c) == i64::from(y)))
            && year_from
                .is_none_or(|y| candidate.year.is_some_and(|c| i64::from(c) >= i64::from(y)))
            && year_to.is_none_or(|y| candidate.year.is_some_and(|c| i64::from(c) <= i64::from(y)))
            && min_rating.is_none_or(|min| candidate.rating.unwrap_or(0.0) >= min)
            && ((audio_language.is_none() && subtitle_language.is_none())
                || candidate.languages.iter().any(|file| {
                    audio_language
                        .as_ref()
                        .is_none_or(|wanted| file.audio.contains(wanted))
                        && subtitle_language
                            .as_ref()
                            .is_none_or(|wanted| file.subtitle.contains(wanted))
                }))
    }

    fn key(candidate: &Candidate, field: CatalogSortField, query: Option<&str>) -> SortKey {
        match field {
            // Not trigram distance, but a distance in the same sense: an
            // exact title at 0, then a prefix, then a title that only
            // contains the query. `unranked_relevance` has already refused a
            // relevance sort with no query.
            CatalogSortField::Relevance => SortKey::Relevance(
                1.0 - (title_match_score(&candidate.title, query.unwrap_or_default()) / 3.0) as f32,
            ),
            CatalogSortField::Title => SortKey::Title(candidate.title.to_lowercase()),
            CatalogSortField::Year => SortKey::Year(candidate.year.map(|y| y as i32)),
            CatalogSortField::Rating => SortKey::Rating(candidate.rating),
            CatalogSortField::DateAdded => SortKey::DateAdded(candidate.created_at),
            CatalogSortField::Runtime => SortKey::Runtime(candidate.runtime_mins),
        }
    }

    #[async_trait]
    impl CatalogRepository for InMemoryCatalogRepository {
        async fn browse(&self, query: &CatalogQuery) -> Result<Vec<CatalogPosition>, DbErr> {
            if let Some(err) = mismatched_position(query).or_else(|| unranked_relevance(query)) {
                return Err(err);
            }

            let candidates = self.candidates(&query.access);
            let direction = query.sort.direction;
            let mut positions: Vec<CatalogPosition> = candidates
                .iter()
                .filter(|c| admitted(c, &query.filters))
                .map(|c| CatalogPosition {
                    kind: c.kind,
                    id: c.id,
                    key: key(c, query.sort.field, query.filters.query.as_deref()),
                })
                .collect();
            positions.sort_by(|a, b| a.display_cmp(b, direction));

            let limit = query.limit.get() as usize;
            Ok(match &query.seek {
                Seek::Forward(after) => positions
                    .into_iter()
                    .filter(|p| {
                        after
                            .as_ref()
                            .is_none_or(|after| p.display_cmp(after, direction).is_gt())
                    })
                    .take(limit)
                    .collect(),
                Seek::Backward(before) => {
                    let earlier: Vec<CatalogPosition> = positions
                        .into_iter()
                        .filter(|p| {
                            before
                                .as_ref()
                                .is_none_or(|before| p.display_cmp(before, direction).is_lt())
                        })
                        .collect();
                    let skip = earlier.len().saturating_sub(limit);
                    earlier.into_iter().skip(skip).collect()
                }
            })
        }

        async fn languages(&self, access: &AccessPolicy) -> Result<CatalogLanguages, DbErr> {
            let mut all = CatalogLanguages::default();
            for file in self
                .candidates(access)
                .into_iter()
                .flat_map(|candidate| candidate.languages)
            {
                all.audio.extend(file.audio);
                all.subtitle.extend(file.subtitle);
            }
            Ok(all)
        }
    }
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory_fixture {
    use std::sync::Arc;

    use uuid::Uuid;

    use super::CatalogRepository;
    use super::in_memory::InMemoryCatalogRepository;
    use crate::repositories::contract::fixture::CatalogRepositoryFixture;
    use crate::repositories::file::in_memory::InMemoryFileRepository;
    use crate::repositories::genre::in_memory::InMemoryGenreRepository;
    use crate::repositories::movie::in_memory::InMemoryMovieRepository;
    use crate::repositories::show::in_memory::InMemoryShowRepository;
    use crate::repositories::sidecar_subtitle::in_memory::InMemorySidecarSubtitleRepository;
    use crate::repositories::stream::in_memory::InMemoryMediaStreamRepository;
    use crate::repositories::{
        FileRepository, GenreRepository, MediaStreamRepository, MovieRepository, ShowRepository,
        SidecarSubtitleRepository,
    };

    /// The hermetic instantiation of the catalogue contract: every double
    /// linked to one file double.
    #[derive(Debug)]
    pub struct InMemoryFixture {
        repo: InMemoryCatalogRepository,
        movies: Arc<InMemoryMovieRepository>,
        shows: Arc<InMemoryShowRepository>,
        genres: Arc<InMemoryGenreRepository>,
        files: Arc<InMemoryFileRepository>,
        streams: Arc<InMemoryMediaStreamRepository>,
        sidecars: Arc<InMemorySidecarSubtitleRepository>,
    }

    impl Default for InMemoryFixture {
        fn default() -> Self {
            let files = Arc::new(InMemoryFileRepository::default());
            let movies = Arc::new(InMemoryMovieRepository::with_files(files.clone()));
            let shows = Arc::new(InMemoryShowRepository::with_files(files.clone()));
            let genres = Arc::new(InMemoryGenreRepository::default());
            let streams = Arc::new(InMemoryMediaStreamRepository::default());
            let sidecars = Arc::new(InMemorySidecarSubtitleRepository::default());
            Self {
                repo: InMemoryCatalogRepository::new(movies.clone(), shows.clone(), genres.clone())
                    .with_tracks(files.clone(), streams.clone(), sidecars.clone()),
                movies,
                shows,
                genres,
                files,
                streams,
                sidecars,
            }
        }
    }

    #[async_trait::async_trait]
    impl CatalogRepositoryFixture for InMemoryFixture {
        fn repo(&self) -> &dyn CatalogRepository {
            &self.repo
        }

        fn movies(&self) -> &dyn MovieRepository {
            self.movies.as_ref()
        }

        fn shows(&self) -> &dyn ShowRepository {
            self.shows.as_ref()
        }

        fn genres(&self) -> &dyn GenreRepository {
            self.genres.as_ref()
        }

        fn files(&self) -> &dyn FileRepository {
            self.files.as_ref()
        }

        fn streams(&self) -> &dyn MediaStreamRepository {
            self.streams.as_ref()
        }

        fn sidecars(&self) -> &dyn SidecarSubtitleRepository {
            self.sidecars.as_ref()
        }

        async fn new_library(&self) -> Uuid {
            Uuid::new_v4()
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    async fn setup() -> super::in_memory_fixture::InMemoryFixture {
        super::in_memory_fixture::InMemoryFixture::default()
    }

    crate::catalog_repository_contract!(setup);
}
