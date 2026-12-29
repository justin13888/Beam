//! TheTVDB-backed [`EnrichmentProvider`] adapter (issue #267), over cameo's
//! TheTVDB v4 client.
//!
//! cameo makes the requests -- the login, the bearer token and its renewal,
//! the pacing, the retries and the paging. This reads TheTVDB's own records
//! from it rather than the unified models the facade answers, which carry
//! neither a title's certifications, nor its ids on other providers, nor an
//! episode's absolute number: the three things TheTVDB is asked for. So
//! TheTVDB is not registered with the facade in
//! [`super::cameo::build_client`], and the composite in [`super::composite`]
//! asks this adapter after it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cameo::providers::tvdb::{
    TvdbArtwork, TvdbClient, TvdbConfig, TvdbContentRating, TvdbEpisode, TvdbError, TvdbGenre,
    TvdbMovie, TvdbRemoteId, TvdbSearchResult, TvdbSearchType, TvdbSeries, TvdbTranslations,
};

use beam_domain::models::access::choose_certification;
use beam_domain::models::country::CountryCode;
use beam_domain::providers::enrichment::{
    EnrichmentError, EnrichmentProvider, EpisodeEnrichment, ExternalMediaRef, MediaQuery,
    MovieEnrichment, MovieSearchHit, SeasonEnrichment, ShowEnrichment, ShowSearchHit,
};
use beam_domain::services::Clock;

use super::cameo::map_provider_error;
use super::request_metrics::observed;

/// The provider name: a TheTVDB match is stored as `tvdb:<id>`, as a
/// TheTVDB pin is.
pub const PROVIDER: &str = "tvdb";

/// The language metadata is read in, as TheTVDB spells it (ISO 639-2/T).
/// `BEAM_METADATA_LANGUAGE` applies to TMDB alone, as it always has; a
/// record with no English translation falls back to its own language.
const LANGUAGE: &str = "eng";

/// How long a series' episode list answers its seasons. One enrichment of a
/// show reads every season it has, and each would otherwise list the whole
/// series again.
const EPISODE_CACHE_TTL: Duration = Duration::from_secs(600);

/// How many series' episode lists are kept at once.
const EPISODE_CACHE_SERIES: usize = 16;

/// TheTVDB's artwork types: the backdrops of a series and of a movie.
const SERIES_BACKGROUND: i64 = 3;
const MOVIE_BACKGROUND: i64 = 15;

/// Configuration for the TheTVDB client. An absent or blank API key is not
/// configured, and [`build_client`] returns `None`.
#[derive(Clone)]
pub struct TvdbWiringConfig {
    pub api_key: Option<String>,
    /// The subscriber PIN a user-supported API key is issued with; a
    /// licensed project key has none.
    pub pin: Option<String>,
    /// The country whose certification a title is stored with, the US one
    /// standing in where that country has none.
    pub rating_country: CountryCode,
}

impl std::fmt::Debug for TvdbWiringConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            api_key,
            pin,
            rating_country,
        } = self;
        f.debug_struct("TvdbWiringConfig")
            .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
            .field("pin", &pin.as_ref().map(|_| "<redacted>"))
            .field("rating_country", rating_country)
            .finish()
    }
}

/// Build the TheTVDB provider, or `None` when no API key is configured.
/// Offline: the first lookup logs in.
pub fn build_client(
    config: TvdbWiringConfig,
    clock: Arc<dyn Clock>,
) -> Result<Option<TvdbEnrichmentProvider>, TvdbError> {
    let TvdbWiringConfig {
        api_key,
        pin,
        rating_country,
    } = config;
    let Some(api_key) = api_key
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
    else {
        return Ok(None);
    };
    let mut tvdb = TvdbConfig::new(api_key).with_language(LANGUAGE);
    if let Some(pin) = pin
        .map(|pin| pin.trim().to_string())
        .filter(|pin| !pin.is_empty())
    {
        tvdb = tvdb.with_pin(pin);
    }
    TvdbEnrichmentProvider::new(tvdb, rating_country, clock).map(Some)
}

/// [`EnrichmentProvider`] over TheTVDB's v4 API: shows, their seasons and
/// specials, their absolute numbering, and movies.
pub struct TvdbEnrichmentProvider {
    client: TvdbClient,
    rating_country: CountryCode,
    clock: Arc<dyn Clock>,
    episodes: parking_lot::Mutex<VecDeque<CachedEpisodes>>,
}

impl std::fmt::Debug for TvdbEnrichmentProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TvdbEnrichmentProvider")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

/// A series' episodes, as listed when.
struct CachedEpisodes {
    series: u64,
    fetched_at: Instant,
    episodes: Arc<Vec<TvdbEpisode>>,
}

impl TvdbEnrichmentProvider {
    fn new(
        config: TvdbConfig,
        rating_country: CountryCode,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, TvdbError> {
        Ok(Self {
            client: TvdbClient::new(config)?,
            rating_country,
            clock,
            episodes: parking_lot::Mutex::new(VecDeque::new()),
        })
    }

    /// `request`'s answer, recorded as one request to `tvdb` (issue #457),
    /// whatever logging in, retrying and paging it took.
    async fn asked<T>(
        &self,
        request: impl Future<Output = Result<T, TvdbError>>,
    ) -> Result<T, EnrichmentError> {
        observed(PROVIDER, &*self.clock, async {
            request.await.map_err(|err| map_provider_error(err.into()))
        })
        .await
    }

    /// Every episode of `series` in its default (aired) order, specials as
    /// season 0, from the cache while it is fresh.
    async fn episodes(&self, series: u64) -> Result<Arc<Vec<TvdbEpisode>>, EnrichmentError> {
        let now = self.clock.monotonic();
        {
            let mut cache = self.episodes.lock();
            cache.retain(|entry| now.duration_since(entry.fetched_at) < EPISODE_CACHE_TTL);
            if let Some(entry) = cache.iter().find(|entry| entry.series == series) {
                return Ok(entry.episodes.clone());
            }
        }
        let episodes = Arc::new(self.asked(self.client.all_series_episodes(series)).await?);
        let mut cache = self.episodes.lock();
        cache.retain(|entry| entry.series != series);
        if cache.len() >= EPISODE_CACHE_SERIES {
            cache.pop_front();
        }
        cache.push_back(CachedEpisodes {
            series,
            fetched_at: now,
            episodes: episodes.clone(),
        });
        Ok(episodes)
    }

    async fn search(
        &self,
        query: &MediaQuery,
        kind: TvdbSearchType,
    ) -> Result<Vec<SearchHit>, EnrichmentError> {
        let found = self
            .asked(self.client.search(&query.title, Some(kind), None))
            .await?;
        Ok(found.results.iter().filter_map(map_search_result).collect())
    }
}

/// The TheTVDB id `id` names, or why it names none.
fn native_id(id: &ExternalMediaRef) -> Result<u64, EnrichmentError> {
    if id.provider() != PROVIDER {
        return Err(EnrichmentError::NotConfigured);
    }
    id.native()
        .parse()
        .map_err(|_| EnrichmentError::Provider(format!("not a TheTVDB id: {id}")))
}

#[async_trait::async_trait]
impl EnrichmentProvider for TvdbEnrichmentProvider {
    fn available_providers(&self) -> Vec<String> {
        vec![PROVIDER.to_string()]
    }

    async fn search_movies(
        &self,
        query: &MediaQuery,
    ) -> Result<Vec<MovieSearchHit>, EnrichmentError> {
        Ok(self
            .search(query, TvdbSearchType::Movie)
            .await?
            .into_iter()
            .map(|hit| MovieSearchHit {
                external_ref: hit.external_ref,
                title: hit.title,
                original_title: hit.original_title,
                year: hit.year,
                popularity: None,
                vote_average: None,
            })
            .collect())
    }

    async fn search_shows(
        &self,
        query: &MediaQuery,
    ) -> Result<Vec<ShowSearchHit>, EnrichmentError> {
        Ok(self
            .search(query, TvdbSearchType::Series)
            .await?
            .into_iter()
            .map(|hit| ShowSearchHit {
                external_ref: hit.external_ref,
                title: hit.title,
                original_title: hit.original_title,
                year: hit.year,
                popularity: None,
                vote_average: None,
            })
            .collect())
    }

    async fn movie_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<MovieEnrichment, EnrichmentError> {
        let native = native_id(id)?;
        let record = self.asked(self.client.movie_extended(native)).await?;
        Ok(map_movie(&record, self.rating_country))
    }

    async fn show_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<ShowEnrichment, EnrichmentError> {
        let native = native_id(id)?;
        let record = self.asked(self.client.series_extended(native)).await?;
        Ok(map_show(&record, self.rating_country))
    }

    async fn season_enrichment(
        &self,
        show: &ExternalMediaRef,
        season_number: u32,
    ) -> Result<SeasonEnrichment, EnrichmentError> {
        let native = native_id(show)?;
        let episodes = self.episodes(native).await?;
        map_season(&episodes, season_number).ok_or(EnrichmentError::NotFound)
    }

    async fn invalidate(&self, id: &ExternalMediaRef) {
        if let Ok(series) = native_id(id) {
            self.episodes.lock().retain(|entry| entry.series != series);
        }
    }
}

/// A search result, for a movie or a show alike.
#[derive(Debug, PartialEq)]
struct SearchHit {
    external_ref: ExternalMediaRef,
    title: String,
    original_title: Option<String>,
    year: Option<u32>,
}

fn non_blank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The year a `YYYY` or `YYYY-MM-DD` value starts with.
fn year_of(value: Option<&str>) -> Option<u32> {
    value
        .and_then(|value| value.get(..4))
        .and_then(|year| year.parse().ok())
        .filter(|year| *year > 0)
}

fn date_of(value: Option<&str>) -> Option<chrono::NaiveDate> {
    value.and_then(|value| chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok())
}

/// The English title, and the record's own name beside it when that is
/// another: the matcher scores a query against both.
fn titles(english: Option<String>, own: Option<String>) -> Option<(String, Option<String>)> {
    match (english, own) {
        (Some(english), Some(own)) if english != own => Some((english, Some(own))),
        (Some(title), _) | (None, Some(title)) => Some((title, None)),
        (None, None) => None,
    }
}

/// A result with no numeric id or no name is not one Beam can match.
fn map_search_result(result: &TvdbSearchResult) -> Option<SearchHit> {
    let id: u32 = result.tvdb_id.as_deref()?.trim().parse().ok()?;
    let (title, original_title) = titles(
        non_blank(result.translations.get(LANGUAGE).map(String::as_str)),
        non_blank(result.name.as_deref()),
    )?;
    Some(SearchHit {
        external_ref: ExternalMediaRef::new(PROVIDER, &id.to_string()),
        title,
        original_title,
        year: year_of(result.year.as_deref()),
    })
}

/// The ids a record names on other providers, as `(tmdb, imdb)`.
fn other_ids(remote_ids: &[TvdbRemoteId]) -> (Option<u32>, Option<String>) {
    let mut tmdb = None;
    let mut imdb = None;
    for remote in remote_ids {
        match remote.source_name.as_deref() {
            Some("TheMovieDB.com") if tmdb.is_none() => tmdb = remote.id.trim().parse().ok(),
            Some("IMDB") if imdb.is_none() && remote.id.starts_with("tt") => {
                imdb = Some(remote.id.trim().to_string());
            }
            _ => {}
        }
    }
    (tmdb, imdb)
}

/// A record's title and original title, as [`titles`] pairs them.
fn record_titles(translations: &TvdbTranslations, name: &str) -> (String, Option<String>) {
    titles(
        non_blank(translations.name(LANGUAGE)),
        non_blank(Some(name)),
    )
    .unwrap_or_default()
}

/// The highest-scored artwork of `kind`.
fn best_artwork(artworks: &[TvdbArtwork], kind: i64) -> Option<String> {
    artworks
        .iter()
        .filter(|artwork| artwork.artwork_type == kind)
        .filter_map(|artwork| Some((non_blank(Some(&artwork.image))?, artwork.score)))
        .max_by(|(_, a), (_, b)| a.unwrap_or(0.0).total_cmp(&b.unwrap_or(0.0)))
        .map(|(image, _)| image)
}

/// The certification a title is stored with, among TheTVDB's per country
/// ([`choose_certification`]). TheTVDB spells a country in three letters.
fn certification(ratings: &[TvdbContentRating], country: CountryCode) -> Option<String> {
    choose_certification(country, |wanted| {
        ratings
            .iter()
            .filter(move |rating| {
                rating
                    .country
                    .as_deref()
                    .is_some_and(|country| country.eq_ignore_ascii_case(wanted.alpha3()))
            })
            .map(|rating| rating.name.as_str())
    })
}

fn genre_names(genres: &[TvdbGenre]) -> Vec<String> {
    genres
        .iter()
        .filter_map(|genre| non_blank(Some(&genre.name)))
        .collect()
}

fn map_show(record: &TvdbSeries, rating_country: CountryCode) -> ShowEnrichment {
    let (tmdb_id, imdb_id) = other_ids(&record.remote_ids);
    let (title, original_title) = record_titles(&record.translations, &record.name);
    ShowEnrichment {
        tmdb_id,
        imdb_id,
        anilist_id: None,
        tvdb_id: u32::try_from(record.id).ok(),
        title,
        original_title,
        description: non_blank(record.translations.overview(LANGUAGE))
            .or_else(|| non_blank(record.overview.as_deref())),
        year: year_of(record.year.as_deref()).or_else(|| year_of(record.first_aired.as_deref())),
        poster_url: non_blank(record.image.as_deref()),
        backdrop_url: best_artwork(&record.artworks, SERIES_BACKGROUND),
        // TheTVDB's `score` is a popularity count, not a 0-10 rating.
        rating: None,
        content_rating: certification(&record.content_ratings, rating_country),
        genres: genre_names(&record.genres),
        // TheTVDB's characters are not read: the stored credits are kept.
        credits: None,
    }
}

fn map_movie(record: &TvdbMovie, rating_country: CountryCode) -> MovieEnrichment {
    let (tmdb_id, imdb_id) = other_ids(&record.remote_ids);
    let (title, original_title) = record_titles(&record.translations, &record.name);
    let release_date = date_of(
        record
            .first_release
            .as_ref()
            .and_then(|release| release.date.as_deref()),
    );
    MovieEnrichment {
        tmdb_id,
        imdb_id,
        anilist_id: None,
        title,
        original_title,
        // A movie's record has no overview of its own, only translations.
        description: non_blank(record.translations.overview(LANGUAGE)),
        year: year_of(record.year.as_deref())
            .or_else(|| release_date.map(|date| chrono::Datelike::year(&date) as u32)),
        release_date,
        runtime_mins: record.runtime.filter(|minutes| *minutes > 0),
        poster_url: non_blank(record.image.as_deref()),
        backdrop_url: best_artwork(&record.artworks, MOVIE_BACKGROUND),
        rating: None,
        content_rating: certification(&record.content_ratings, rating_country),
        genres: genre_names(&record.genres),
        credits: None,
        // TheTVDB's lists are not collections Beam reads.
        collection: None,
    }
}

/// Season `season_number` of a series' episodes, or `None` when it has no
/// episode in it. Its first aired date is its earliest episode's.
fn map_season(episodes: &[TvdbEpisode], season_number: u32) -> Option<SeasonEnrichment> {
    let episodes: Vec<EpisodeEnrichment> = episodes
        .iter()
        .filter(|episode| episode.season_number == season_number)
        .filter_map(|episode| {
            Some(EpisodeEnrichment {
                episode_number: Some(episode.number).filter(|number| *number > 0)?,
                absolute_number: episode.absolute_number.filter(|number| *number > 0),
                title: non_blank(episode.name.as_deref()),
                description: non_blank(episode.overview.as_deref()),
                air_date: date_of(episode.aired.as_deref()),
                runtime_mins: episode.runtime.filter(|minutes| *minutes > 0),
                thumbnail_url: non_blank(episode.image.as_deref()),
            })
        })
        .collect();
    if episodes.is_empty() {
        return None;
    }
    Some(SeasonEnrichment {
        season_number,
        // A season's poster is a lookup of its own, which is not made.
        poster_url: None,
        air_date: episodes.iter().filter_map(|episode| episode.air_date).min(),
        episodes,
    })
}

#[cfg(test)]
#[path = "tvdb_tests.rs"]
mod tests;
