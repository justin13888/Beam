//! `cameo`-backed [`EnrichmentProvider`] adapter over TMDB and AniList. This
//! and [`super::tvdb`] are the only modules in the workspace that name the
//! `cameo` crate's records -- every cameo type is mapped to beam-domain's
//! provider-agnostic DTOs here and there and nowhere else, mirroring how
//! ffmpeg is confined to this crate's `probe` module.

use std::sync::Arc;

use tracing::warn;

use beam_domain::models::access::choose_certification;
use beam_domain::models::country::CountryCode;
use beam_domain::services::Clock;

use super::composite::search_in_turn;
use super::request_metrics::observed;

use beam_domain::providers::enrichment::{
    CollectionEnrichment, CreditEnrichment, CreditRole, EnrichmentError, EnrichmentProvider,
    ExternalMediaRef, MediaQuery, MovieEnrichment, MovieSearchHit, SeasonEnrichment,
    ShowEnrichment, ShowSearchHit,
};

/// Configuration for constructing the production `cameo` client. Absent TMDB
/// token / disabled AniList are valid states -- `build_client` returns `None`
/// when neither is configured, and the caller falls back to
/// `NoopEnrichmentProvider`.
///
/// Note: cameo's `cache` feature (a bundled-SQLite response cache) is
/// deliberately not enabled. Its `rusqlite` dependency hard-pins
/// `libsqlite3-sys` to a version range that conflicts with the one
/// `sea-orm-migration`'s CLI tooling pulls in transitively (via
/// `sqlx-sqlite`, always compiled in regardless of our postgres-only
/// `sea-orm` feature selection) -- two crates cannot link the same native
/// `sqlite3` library at two different versions. Every request hits the
/// provider directly; the worker's own backoff/retry (`EnrichmentPolicy`)
/// plus cameo's built-in per-provider rate limiting cover the resulting
/// extra request volume. See
/// docs/architecture/decisions/ADR-0006-cameo-enrichment.md.
#[derive(Debug, Clone)]
pub struct CameoWiringConfig {
    pub tmdb_api_token: Option<String>,
    pub anilist_enabled: bool,
    /// Preferred metadata language as a BCP-47 tag (e.g. `"en-US"`). Applied
    /// to the TMDB client only -- cameo's language support is client-level
    /// configuration (`TmdbConfig::with_language`), not a per-search
    /// parameter, and AniList has no language concept. `None` (or an
    /// empty/whitespace value, filtered out defensively) keeps the provider
    /// default. cameo validates the tag at client construction; an invalid
    /// tag fails `build_client` with a message naming the tag, which
    /// beam-server escalates to a fatal startup error when this knob was
    /// explicitly set (an explicit knob is never silently ignored).
    pub metadata_language: Option<String>,
    /// The country whose certification a title is stored with, the US one
    /// standing in where that country has none. TMDB only: AniList reports
    /// no certifications.
    pub rating_country: CountryCode,
}

/// Build the `cameo`-backed provider from config, or `None` if no provider
/// is configured (absent TMDB token and AniList disabled).
///
/// The TMDB client is built here rather than by the facade's `with_tmdb`, and
/// registered with the facade for each capability Beam asks the facade for, so
/// the details lookups -- which are made on the `TmdbClient`, because only it
/// can ask for certifications in the same request -- share one connection pool
/// and one rate-limit budget with every other TMDB request.
///
/// `clock` times each request for the provider metrics.
pub fn build_client(
    config: CameoWiringConfig,
    clock: Arc<dyn Clock>,
) -> Result<Option<CameoEnrichmentProvider>, cameo::CameoClientError> {
    let CameoWiringConfig {
        tmdb_api_token,
        anilist_enabled,
        metadata_language,
        rating_country,
    } = config;
    let tmdb = tmdb_api_token.filter(|t| !t.is_empty()).map(|token| {
        let tmdb = cameo::TmdbConfig::new(token);
        match metadata_language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            Some(language) => tmdb.with_language(language),
            None => tmdb,
        }
    });
    let anilist = anilist_enabled.then(cameo::AniListConfig::new);
    connect(tmdb, anilist, rating_country, clock)
}

/// [`build_client`], from cameo's own configuration of each provider.
fn connect(
    tmdb_config: Option<cameo::TmdbConfig>,
    anilist_config: Option<cameo::AniListConfig>,
    rating_country: CountryCode,
    clock: Arc<dyn Clock>,
) -> Result<Option<CameoEnrichmentProvider>, cameo::CameoClientError> {
    let mut builder = cameo::CameoClient::builder();
    let mut tmdb = None;
    let mut any = false;

    if let Some(tmdb_config) = tmdb_config {
        let client = cameo::TmdbClient::new(tmdb_config).map_err(cameo::ProviderError::from)?;
        let shared = std::sync::Arc::new(client.clone());
        builder = builder
            .register_search_provider(shared.clone())
            .register_detail_provider(shared.clone())
            .register_credits_provider(shared.clone())
            .register_season_provider(shared);
        tmdb = Some(client);
        any = true;
    }
    if let Some(anilist_config) = anilist_config {
        builder = builder.with_anilist(anilist_config);
        any = true;
    }
    if !any {
        return Ok(None);
    }

    builder = builder.with_priority(["tmdb", "anilist"]);
    Ok(Some(CameoEnrichmentProvider {
        client: builder.build()?,
        tmdb,
        rating_country,
        clock,
    }))
}

/// [`EnrichmentProvider`] backed by a configured `cameo::CameoClient`.
///
/// Every request to one of its providers is recorded under that provider's
/// id (`tmdb`, `anilist`) by [`observed`].
#[derive(Debug)]
pub struct CameoEnrichmentProvider {
    client: cameo::CameoClient,
    /// The TMDB client the facade dispatches to, kept for the certifications
    /// the facade cannot ask for; `None` when no TMDB token is configured.
    tmdb: Option<cameo::TmdbClient>,
    rating_country: CountryCode,
    clock: Arc<dyn Clock>,
}

impl CameoEnrichmentProvider {
    /// The ids of the providers this dispatches to, in priority order.
    pub fn provider_ids(&self) -> Vec<&str> {
        self.client.provider_ids()
    }

    /// The TMDB client and the TMDB id, when `id` is one: the details lookup
    /// that asks for certifications too. `None` sends the lookup through the
    /// facade, which routes any other provider's id, and refuses a malformed
    /// or unconfigured one.
    fn tmdb_title(&self, id: &cameo::MediaId) -> Option<(&cameo::TmdbClient, u64)> {
        let native = id.as_u64().filter(|_| id.provider() == "tmdb")?;
        Some((self.tmdb.as_ref()?, native))
    }

    /// A title's credits from the provider that matched it, or `None` --
    /// leave the stored credits alone -- when the lookup fails. A credits
    /// failure never fails the enrichment it belongs to: the title's own
    /// metadata is still worth applying.
    async fn credits(&self, id: &cameo::MediaId, kind: CreditsOf) -> Option<Vec<CreditEnrichment>> {
        let fetched = observed(id.provider(), &*self.clock, async {
            match kind {
                CreditsOf::Movie => self.client.movie_credits(id).await,
                CreditsOf::Show => self.client.tv_show_credits(id).await,
            }
            .map_err(map_client_error)
        })
        .await;
        match fetched {
            Ok(credits) => Some(map_credits(&credits)),
            Err(err) => {
                warn!(id = %id, error = %err, "fetching a title's credits failed; its stored credits are kept");
                None
            }
        }
    }
}

/// Whether a title's credits are a movie's or a show's.
#[derive(Debug, Clone, Copy)]
enum CreditsOf {
    Movie,
    Show,
}

/// The most cast credits stored per title: the top of the billing, which is
/// what a detail page shows, rather than every extra a provider lists.
pub const MAX_CAST: usize = 50;

/// The crew jobs stored: those a title is known by. A provider lists hundreds
/// of crew on a feature; the rest are not what anyone browses by. The first
/// eleven are TMDB's names; the rest are AniList's for the same places on an
/// anime, which it spells its own way beside a shared `Director` and
/// `Producer`.
pub const KEY_CREW_JOBS: [&str; 18] = [
    "Director",
    "Screenplay",
    "Writer",
    "Story",
    "Novel",
    "Characters",
    "Producer",
    "Executive Producer",
    "Original Music Composer",
    "Director of Photography",
    "Editor",
    "Original Creator",
    "Original Story",
    "Chief Director",
    "Series Composition",
    "Script",
    "Character Design",
    "Music",
];

/// A title's credits as Beam stores them: the first [`MAX_CAST`] cast by
/// billing order, and the crew whose job is one of [`KEY_CREW_JOBS`]. A
/// credit with no name names no one and is dropped; cameo drops one with no
/// person id.
fn map_credits(credits: &cameo::UnifiedCredits) -> Vec<CreditEnrichment> {
    let mut cast: Vec<&cameo::UnifiedCastCredit> = credits
        .cast
        .iter()
        .filter(|member| !member.name.trim().is_empty())
        .collect();
    // One the provider gives no place comes after those it does.
    cast.sort_by_key(|member| member.order.unwrap_or(u32::MAX));
    let mut next_place = 0;
    let cast = cast.into_iter().take(MAX_CAST).map(|member| {
        let billing_order = member.order.unwrap_or(next_place);
        next_place = billing_order.saturating_add(1);
        CreditEnrichment {
            person_ref: external_ref_for(&member.person_id),
            name: member.name.clone(),
            profile_url: member.profile_url.clone(),
            role: CreditRole::Cast {
                character: member
                    .character
                    .as_deref()
                    .map(str::trim)
                    .filter(|character| !character.is_empty())
                    .map(str::to_string),
                billing_order,
            },
        }
    });
    let crew = credits
        .crew
        .iter()
        .filter(|member| !member.name.trim().is_empty())
        .filter_map(|member| {
            let job = member.job.as_deref()?;
            KEY_CREW_JOBS.contains(&job).then(|| CreditEnrichment {
                person_ref: external_ref_for(&member.person_id),
                name: member.name.clone(),
                profile_url: member.profile_url.clone(),
                role: CreditRole::Crew {
                    job: job.to_string(),
                    department: member.department.clone(),
                },
            })
        });
    cast.chain(crew).collect()
}

#[async_trait::async_trait]
impl EnrichmentProvider for CameoEnrichmentProvider {
    fn available_providers(&self) -> Vec<String> {
        self.provider_ids()
            .into_iter()
            .map(|s| s.to_string())
            .collect()
    }

    async fn search_movies(
        &self,
        query: &MediaQuery,
    ) -> Result<Vec<MovieSearchHit>, EnrichmentError> {
        search_in_turn(
            self.client
                .provider_ids()
                .into_iter()
                .map(|provider| {
                    (
                        provider,
                        observed(provider, &*self.clock, async move {
                            self.client
                                .search_movies_with(provider, &query.title, None)
                                .await
                                .map(|page| page.results.iter().map(map_movie_hit).collect())
                                .map_err(map_client_error)
                        }),
                    )
                })
                .collect(),
        )
        .await
    }

    async fn search_shows(
        &self,
        query: &MediaQuery,
    ) -> Result<Vec<ShowSearchHit>, EnrichmentError> {
        search_in_turn(
            self.client
                .provider_ids()
                .into_iter()
                .map(|provider| {
                    (
                        provider,
                        observed(provider, &*self.clock, async move {
                            self.client
                                .search_tv_shows_with(provider, &query.title, None)
                                .await
                                .map(|page| page.results.iter().map(map_show_hit).collect())
                                .map_err(map_client_error)
                        }),
                    )
                })
                .collect(),
        )
        .await
    }

    async fn movie_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<MovieEnrichment, EnrichmentError> {
        let media_id = to_media_id(id)?;
        let details = observed(id.provider(), &*self.clock, async {
            match self.tmdb_title(&media_id) {
                // The certifications come only with the block appended.
                Some((tmdb, native)) => tmdb
                    .movie_details_with_append(native, "release_dates")
                    .await
                    .map_err(|err| map_provider_error(err.into())),
                None => self
                    .client
                    .movie_details(&media_id)
                    .await
                    .map_err(map_client_error),
            }
        })
        .await?;
        let mut enrichment = map_movie_enrichment(&details, self.rating_country);
        enrichment.credits = self.credits(&media_id, CreditsOf::Movie).await;
        Ok(enrichment)
    }

    async fn show_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<ShowEnrichment, EnrichmentError> {
        let media_id = to_media_id(id)?;
        let details = observed(id.provider(), &*self.clock, async {
            match self.tmdb_title(&media_id) {
                // The certifications come only with the block appended.
                Some((tmdb, native)) => tmdb
                    .tv_show_details_with_append(native, "content_ratings")
                    .await
                    .map_err(|err| map_provider_error(err.into())),
                None => self
                    .client
                    .tv_show_details(&media_id)
                    .await
                    .map_err(map_client_error),
            }
        })
        .await?;
        let mut enrichment = map_show_enrichment(&details, self.rating_country);
        enrichment.credits = self.credits(&media_id, CreditsOf::Show).await;
        Ok(enrichment)
    }

    async fn season_enrichment(
        &self,
        show: &ExternalMediaRef,
        season_number: u32,
    ) -> Result<SeasonEnrichment, EnrichmentError> {
        let media_id = to_media_id(show)?;
        let details = observed(show.provider(), &*self.clock, async {
            self.client
                .season_details(&media_id, season_number)
                .await
                .map_err(map_client_error)
        })
        .await?;
        Ok(map_season_enrichment(&details))
    }

    async fn invalidate(&self, _id: &ExternalMediaRef) {
        // Nothing to forget: Beam builds cameo without its `cache` feature
        // (ADR-0006), so every lookup already asks the provider.
    }
}

fn to_media_id(id: &ExternalMediaRef) -> Result<cameo::MediaId, EnrichmentError> {
    cameo::MediaId::parse(id.as_str())
        .map_err(|e| EnrichmentError::Provider(format!("invalid external ref {id}: {e}")))
}

fn map_client_error(err: cameo::CameoClientError) -> EnrichmentError {
    match err {
        cameo::CameoClientError::NotConfigured => EnrichmentError::NotConfigured,
        cameo::CameoClientError::Unsupported => {
            EnrichmentError::Provider("no configured provider supports this operation".to_string())
        }
        cameo::CameoClientError::Provider(provider_err) => map_provider_error(provider_err),
        other => EnrichmentError::Provider(other.to_string()),
    }
}

pub(super) fn map_provider_error(err: cameo::ProviderError) -> EnrichmentError {
    match err {
        cameo::ProviderError::NotFound => EnrichmentError::NotFound,
        cameo::ProviderError::Unsupported => {
            EnrichmentError::Provider("operation not supported by this provider".to_string())
        }
        cameo::ProviderError::RateLimited { retry_after } => {
            EnrichmentError::RateLimited { retry_after }
        }
        cameo::ProviderError::Auth(msg) => EnrichmentError::Provider(format!("auth error: {msg}")),
        cameo::ProviderError::Api { status, message } => {
            EnrichmentError::Provider(format!("api error (HTTP {status}): {message}"))
        }
        cameo::ProviderError::Transport(msg) => EnrichmentError::Transport(msg),
        cameo::ProviderError::Deserialization(msg) => {
            EnrichmentError::Provider(format!("deserialization error: {msg}"))
        }
        cameo::ProviderError::InvalidInput(msg) => {
            EnrichmentError::Provider(format!("invalid input: {msg}"))
        }
        cameo::ProviderError::Other(msg) => EnrichmentError::Provider(msg),
        other => EnrichmentError::Provider(other.to_string()),
    }
}

fn external_ref_for(provider_id: &cameo::MediaId) -> ExternalMediaRef {
    ExternalMediaRef::new(provider_id.provider(), &provider_id.native().to_string())
}

fn year_of(date: Option<&cameo::PartialDate>) -> Option<u32> {
    date.and_then(|d| u32::try_from(d.year()).ok())
}

/// A provider's date as Beam stores it, when it names a real calendar day.
fn naive_date(date: &cameo::PartialDate) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::from_ymd_opt(date.year(), date.month()?.into(), date.day()?.into())
}

fn map_movie_hit(m: &cameo::UnifiedMovie) -> MovieSearchHit {
    MovieSearchHit {
        external_ref: external_ref_for(&m.provider_id),
        title: m.title.clone(),
        original_title: m.original_title.clone(),
        year: year_of(m.release_date.as_ref()),
        popularity: m.popularity,
        vote_average: m.vote_average,
    }
}

fn map_show_hit(s: &cameo::UnifiedTvShow) -> ShowSearchHit {
    ShowSearchHit {
        external_ref: external_ref_for(&s.provider_id),
        title: s.name.clone(),
        original_title: s.original_name.clone(),
        year: year_of(s.first_air_date.as_ref()),
        popularity: s.popularity,
        vote_average: s.vote_average,
    }
}

/// The certification a title is stored with, among those cameo reports per
/// country ([`choose_certification`]).
fn certification(listed: &[cameo::Certification], country: CountryCode) -> Option<String> {
    choose_certification(country, |wanted| {
        listed
            .iter()
            .filter(move |one| one.country == wanted.alpha2())
            .map(|one| one.rating.as_str())
    })
}

fn map_movie_enrichment(
    details: &cameo::UnifiedMovieDetails,
    rating_country: CountryCode,
) -> MovieEnrichment {
    let movie = &details.movie;
    let is_tmdb = movie.provider_id.provider() == "tmdb";
    let is_anilist = movie.provider_id.provider() == "anilist";
    let native_id = movie.provider_id.as_u64().map(|id| id as u32);

    MovieEnrichment {
        tmdb_id: is_tmdb.then_some(native_id).flatten(),
        anilist_id: is_anilist.then_some(native_id).flatten(),
        imdb_id: details.imdb_id.clone(),
        title: movie.title.clone(),
        original_title: movie.original_title.clone(),
        description: movie.overview.clone(),
        year: year_of(movie.release_date.as_ref()),
        release_date: movie.release_date.as_ref().and_then(naive_date),
        runtime_mins: details.runtime,
        poster_url: movie.poster_url.clone(),
        backdrop_url: movie.backdrop_url.clone(),
        rating: movie.vote_average.map(|v| v as f32),
        content_rating: certification(&details.certifications, rating_country),
        genres: movie.genres.iter().map(|g| g.name().to_string()).collect(),
        // Read by a lookup of their own: `CameoEnrichmentProvider::credits`.
        credits: None,
        collection: details
            .belongs_to_collection
            .as_ref()
            .and_then(|collection| map_collection(movie.provider_id.provider(), collection)),
    }
}

/// A movie's collection as Beam stores it, keyed by the matching provider's
/// id for it. One with no id, or no name, is not one Beam can key or show,
/// and is dropped.
fn map_collection(provider: &str, collection: &cameo::Collection) -> Option<CollectionEnrichment> {
    let id = collection.id?;
    let name = collection.name.trim();
    if name.is_empty() {
        return None;
    }
    Some(CollectionEnrichment {
        collection_ref: ExternalMediaRef::new(provider, &id.to_string()),
        name: name.to_string(),
        poster_url: collection.poster_url.clone(),
        backdrop_url: collection.backdrop_url.clone(),
    })
}

fn map_show_enrichment(
    details: &cameo::UnifiedTvShowDetails,
    rating_country: CountryCode,
) -> ShowEnrichment {
    let show = &details.show;
    let is_tmdb = show.provider_id.provider() == "tmdb";
    let is_anilist = show.provider_id.provider() == "anilist";
    let native_id = show.provider_id.as_u64().map(|id| id as u32);

    ShowEnrichment {
        tmdb_id: is_tmdb.then_some(native_id).flatten(),
        anilist_id: is_anilist.then_some(native_id).flatten(),
        // cameo's show details carry none, and Beam does not use its separate
        // external-id lookup; TheTVDB's own adapter does set it
        // (`providers::tvdb`).
        tvdb_id: None,
        // cameo's UnifiedTvShowDetails doesn't surface an external IMDB id at
        // this level (TMDB's TV endpoints don't map one to the unified model).
        imdb_id: None,
        title: show.name.clone(),
        original_title: show.original_name.clone(),
        description: show.overview.clone(),
        year: year_of(show.first_air_date.as_ref()),
        poster_url: show.poster_url.clone(),
        backdrop_url: show.backdrop_url.clone(),
        rating: show.vote_average.map(|v| v as f32),
        content_rating: certification(&details.certifications, rating_country),
        genres: show.genres.iter().map(|g| g.name().to_string()).collect(),
        // Read by a lookup of their own: `CameoEnrichmentProvider::credits`.
        credits: None,
    }
}

fn map_season_enrichment(details: &cameo::UnifiedSeasonDetails) -> SeasonEnrichment {
    SeasonEnrichment {
        season_number: details.season_number,
        poster_url: details.poster_url.clone(),
        air_date: details.air_date.as_ref().and_then(naive_date),
        episodes: details
            .episodes
            .iter()
            .map(|ep| beam_domain::providers::enrichment::EpisodeEnrichment {
                episode_number: ep.episode_number,
                // cameo's unified episode carries no absolute number; the
                // absolute order is read from the seasons' order instead.
                absolute_number: None,
                title: ep.name.clone(),
                description: ep.overview.clone(),
                air_date: ep.air_date.as_ref().and_then(naive_date),
                runtime_mins: ep.runtime,
                thumbnail_url: ep.still_url.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::stand_in::{Answer, Received, ok, stand_in};
    use super::*;
    use cameo::{
        MediaId, PartialDate, UnifiedEpisode, UnifiedMovie, UnifiedMovieDetails,
        UnifiedSeasonDetails, UnifiedTvShow, UnifiedTvShowDetails,
    };

    fn test_clock() -> Arc<dyn Clock> {
        Arc::new(beam_domain::services::TestClock::new())
    }

    #[test]
    fn maps_movie_hit_fields() {
        let movie = UnifiedMovie::new(MediaId::tmdb(603), "The Matrix")
            .with_original_title("The Matrix")
            .with_release_date(PartialDate::from_year(1999))
            .with_popularity(80.0)
            .with_vote_average(8.7);
        let hit = map_movie_hit(&movie);
        assert_eq!(hit.external_ref.as_str(), "tmdb:603");
        assert_eq!(hit.title, "The Matrix");
        assert_eq!(hit.year, Some(1999));
        assert_eq!(hit.popularity, Some(80.0));
        assert_eq!(hit.vote_average, Some(8.7));
    }

    #[test]
    fn maps_show_hit_fields() {
        let show = UnifiedTvShow::new(MediaId::anilist(5114), "Arcane")
            .with_first_air_date(PartialDate::from_year(2021));
        let hit = map_show_hit(&show);
        assert_eq!(hit.external_ref.as_str(), "anilist:5114");
        assert_eq!(hit.title, "Arcane");
        assert_eq!(hit.year, Some(2021));
    }

    #[test]
    fn maps_movie_enrichment_tmdb_id_and_fields() {
        let movie = UnifiedMovie::new(MediaId::tmdb(603), "The Matrix")
            .with_overview("A hacker discovers reality is a simulation.")
            .with_release_date(PartialDate::ymd(1999, 3, 31).unwrap())
            .with_poster_url("https://image.tmdb.org/poster.jpg")
            .with_vote_average(8.7);
        let details = UnifiedMovieDetails::new(movie)
            .with_runtime(136)
            .with_imdb_id("tt0133093");

        let enrichment = map_movie_enrichment(&details, CountryCode::US);
        assert_eq!(enrichment.tmdb_id, Some(603));
        assert_eq!(enrichment.anilist_id, None);
        assert_eq!(enrichment.imdb_id.as_deref(), Some("tt0133093"));
        assert_eq!(enrichment.year, Some(1999));
        assert_eq!(
            enrichment.release_date,
            chrono::NaiveDate::from_ymd_opt(1999, 3, 31)
        );
        assert_eq!(enrichment.runtime_mins, Some(136));
        assert_eq!(enrichment.rating, Some(8.7_f32));
        assert_eq!(enrichment.collection, None, "a movie in no collection");
    }

    #[test]
    fn maps_a_movies_collection_keyed_by_the_providers_id_for_it() {
        let movie = UnifiedMovie::new(MediaId::tmdb(603), "The Matrix");
        let details = UnifiedMovieDetails::new(movie).with_collection(
            cameo::Collection::new("The Matrix Collection")
                .with_id(2344)
                .with_poster_url("https://image.tmdb.org/collection.jpg"),
        );

        assert_eq!(
            map_movie_enrichment(&details, CountryCode::US).collection,
            Some(CollectionEnrichment {
                collection_ref: ExternalMediaRef::new("tmdb", "2344"),
                name: "The Matrix Collection".to_string(),
                poster_url: Some("https://image.tmdb.org/collection.jpg".to_string()),
                backdrop_url: None,
            })
        );
    }

    #[test]
    fn a_collection_with_no_id_or_no_name_is_dropped() {
        for collection in [
            cameo::Collection::new("Unkeyed Collection"),
            cameo::Collection::new("  ").with_id(1),
        ] {
            let movie = UnifiedMovie::new(MediaId::tmdb(603), "The Matrix");
            let details = UnifiedMovieDetails::new(movie).with_collection(collection.clone());
            assert_eq!(
                map_movie_enrichment(&details, CountryCode::US).collection,
                None,
                "{collection:?}"
            );
        }
    }

    #[test]
    fn maps_show_enrichment_anilist_id() {
        let show = UnifiedTvShow::new(MediaId::anilist(5114), "Cowboy Bebop")
            .with_first_air_date(PartialDate::from_year(1998));
        let details = UnifiedTvShowDetails::new(show);

        let enrichment = map_show_enrichment(&details, CountryCode::US);
        assert_eq!(enrichment.anilist_id, Some(5114));
        assert_eq!(enrichment.tmdb_id, None);
        assert_eq!(enrichment.imdb_id, None);
        assert_eq!(enrichment.title, "Cowboy Bebop");
        assert_eq!(enrichment.rating, None, "an unrated show stays unrated");
    }

    /// A show's rating is carried on the provider's 0-10 scale, as a movie's
    /// is, so the two sort and filter by rating together (issue #187).
    #[test]
    fn maps_show_enrichment_rating() {
        let show =
            UnifiedTvShow::new(MediaId::tmdb(1399), "Game of Thrones").with_vote_average(8.4);
        let details = UnifiedTvShowDetails::new(show);

        assert_eq!(
            map_show_enrichment(&details, CountryCode::US).rating,
            Some(8.4_f32)
        );
    }

    /// A title's credits as cameo reports them, each person named by `id`.
    /// Built through serde because cameo marks the credit types
    /// `#[non_exhaustive]`.
    fn unified_credits(cast: serde_json::Value, crew: serde_json::Value) -> cameo::UnifiedCredits {
        let people = |mut members: serde_json::Value| {
            for member in members.as_array_mut().expect("a list") {
                member["person_id"] = member["id"].take();
            }
            members
        };
        serde_json::from_value(serde_json::json!({
            "provider_id": "tmdb:603", "cast": people(cast), "crew": people(crew)
        }))
        .expect("a credits document")
    }

    #[test]
    fn maps_the_billed_cast_and_the_key_crew() {
        let credits = unified_credits(
            serde_json::json!([
                {"id": "tmdb:6384", "name": "Keanu Reeves", "character": "Neo", "order": 0,
                 "profile_url": "https://image.tmdb.org/t/p/h632/neo.jpg"},
                {"id": "tmdb:2975", "name": "Laurence Fishburne", "character": " ", "order": 1},
                {"id": "tmdb:530", "name": "  ", "character": "Blank", "order": 3}
            ]),
            serde_json::json!([
                {"id": "tmdb:9339", "name": "Lana Wachowski", "job": "Director", "department": "Directing"},
                {"id": "tmdb:1091", "name": "Key Grip", "job": "Key Grip", "department": "Crew"},
                {"id": "tmdb:9340", "name": "Lilly Wachowski", "job": "Screenplay", "department": "Writing"},
                {"id": "tmdb:1092", "name": "No Job"}
            ]),
        );

        let mapped = map_credits(&credits);
        let summary: Vec<(&str, &str, &CreditRole)> = mapped
            .iter()
            .map(|c| (c.person_ref.as_str(), c.name.as_str(), &c.role))
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "tmdb:6384",
                    "Keanu Reeves",
                    &CreditRole::Cast {
                        character: Some("Neo".to_string()),
                        billing_order: 0,
                    }
                ),
                (
                    "tmdb:2975",
                    "Laurence Fishburne",
                    // A blank character is no character.
                    &CreditRole::Cast {
                        character: None,
                        billing_order: 1,
                    }
                ),
                (
                    "tmdb:9339",
                    "Lana Wachowski",
                    &CreditRole::Crew {
                        job: "Director".to_string(),
                        department: Some("Directing".to_string()),
                    }
                ),
                (
                    "tmdb:9340",
                    "Lilly Wachowski",
                    &CreditRole::Crew {
                        job: "Screenplay".to_string(),
                        department: Some("Writing".to_string()),
                    }
                ),
            ],
            "nameless credits are dropped, and only the key crew jobs kept"
        );
        assert_eq!(
            mapped[0].profile_url.as_deref(),
            Some("https://image.tmdb.org/t/p/h632/neo.jpg")
        );
    }

    #[test]
    fn keeps_only_the_top_of_the_billing() {
        let cast: Vec<serde_json::Value> = (0..(MAX_CAST as u32 + 10))
            .rev()
            .map(|order| {
                serde_json::json!({"id": format!("tmdb:{}", 1000 + order), "name": format!("Actor {order}"), "order": order})
            })
            .collect();
        let mapped = map_credits(&unified_credits(
            serde_json::Value::from(cast),
            serde_json::json!([]),
        ));
        assert_eq!(mapped.len(), MAX_CAST);
        let orders: Vec<u32> = mapped
            .iter()
            .map(|c| match &c.role {
                CreditRole::Cast { billing_order, .. } => *billing_order,
                CreditRole::Crew { .. } => panic!("no crew was listed"),
            })
            .collect();
        let expected: Vec<u32> = (0..MAX_CAST as u32).collect();
        assert_eq!(orders, expected, "the lowest billing orders, in order");
    }

    /// Were an unplaced member given place 0, it would head the cast.
    #[test]
    fn cast_without_a_place_follows_the_billed_cast() {
        let mapped = map_credits(&unified_credits(
            serde_json::json!([
                {"id": "tmdb:1", "name": "Unplaced", "order": null},
                {"id": "tmdb:2", "name": "Also Unplaced", "order": null},
                {"id": "tmdb:3", "name": "Third", "order": 4},
                {"id": "tmdb:4", "name": "Lead", "order": 0}
            ]),
            serde_json::json!([]),
        ));
        let billing: Vec<(&str, u32)> = mapped
            .iter()
            .map(|c| match &c.role {
                CreditRole::Cast { billing_order, .. } => (c.name.as_str(), *billing_order),
                CreditRole::Crew { .. } => panic!("no crew was listed"),
            })
            .collect();
        assert_eq!(
            billing,
            [
                ("Lead", 0),
                ("Third", 4),
                ("Unplaced", 5),
                ("Also Unplaced", 6)
            ]
        );
    }

    #[test]
    fn only_a_whole_real_date_is_a_day() {
        let day = |date: Option<PartialDate>| naive_date(&date.expect("cameo accepts it"));
        assert_eq!(
            day(PartialDate::ymd(1999, 3, 31)),
            chrono::NaiveDate::from_ymd_opt(1999, 3, 31)
        );
        assert_eq!(day(PartialDate::year_month(1999, 3)), None);
        assert_eq!(day(PartialDate::ymd(1999, 2, 30)), None);
    }

    // ── Against stand-ins for TMDB and AniList ─────────────────────────────

    /// The adapter over TMDB and AniList answered by `routes`, storing
    /// `country`'s certifications.
    async fn provider_over(
        country: &str,
        routes: impl Fn(&Received) -> Answer + Send + Sync + 'static,
    ) -> (
        CameoEnrichmentProvider,
        Arc<std::sync::Mutex<Vec<Received>>>,
    ) {
        let (origin, received) = stand_in(Arc::new(routes)).await;
        let tmdb = cameo::TmdbConfig::new("test-token")
            .with_base_url(origin.as_str())
            .with_retry(cameo::RetryPolicy::disabled());
        let anilist = cameo::AniListConfig::new()
            .with_base_url(format!("{origin}/graphql"))
            .with_retry(cameo::RetryPolicy::disabled());
        let country = CountryCode::parse(country).expect("a country");
        let provider = connect(Some(tmdb), Some(anilist), country, test_clock())
            .expect("the client builds")
            .expect("both providers are configured");
        (provider, received)
    }

    /// TMDB with one film and one series, each certified in two countries:
    /// what it answers depends on the certifications having been asked for.
    fn certified_tmdb(request: &Received) -> Answer {
        let (path, query) = request
            .target
            .split_once('?')
            .unwrap_or((&request.target, ""));
        match path {
            "/3/movie/603" if query.contains("append_to_response=release_dates") => {
                ok(serde_json::json!({
                    "id": 603, "title": "The Matrix",
                    "release_dates": {"results": [
                        {"iso_3166_1": "GB", "release_dates": [
                            {"certification": "", "type": 1},
                            {"certification": "15", "type": 3}
                        ]},
                        {"iso_3166_1": "FR", "release_dates": [{"certification": "", "type": 3}]},
                        {"iso_3166_1": "US", "release_dates": [{"certification": "R", "type": 3}]}
                    ]}
                }))
            }
            "/3/tv/1399" if query.contains("append_to_response=content_ratings") => {
                ok(serde_json::json!({
                    "id": 1399, "name": "Game of Thrones",
                    "content_ratings": {"results": [
                        {"iso_3166_1": "DE", "rating": "16"},
                        {"iso_3166_1": "US", "rating": "TV-MA"}
                    ]}
                }))
            }
            "/3/movie/603" => ok(serde_json::json!({"id": 603, "title": "The Matrix"})),
            "/3/tv/1399" => ok(serde_json::json!({"id": 1399, "name": "Game of Thrones"})),
            _ => ok(serde_json::json!({"id": 1, "cast": [], "crew": []})),
        }
    }

    /// A movie and a show enriched from TMDB store the operator's country's
    /// certification, and the US one where that country has none (issue
    /// #723).
    #[tokio::test]
    async fn a_tmdb_title_is_certified_by_the_operators_country_then_the_us() {
        for (country, movie, show) in [
            ("US", "R", "TV-MA"),
            ("GB", "15", "TV-MA"),
            ("DE", "R", "16"),
            ("FR", "R", "TV-MA"),
        ] {
            let (provider, _) = provider_over(country, certified_tmdb).await;
            let film = provider
                .movie_enrichment(&ExternalMediaRef::new("tmdb", "603"))
                .await
                .expect("the film");
            let series = provider
                .show_enrichment(&ExternalMediaRef::new("tmdb", "1399"))
                .await
                .expect("the series");
            assert_eq!(film.title, "The Matrix");
            assert_eq!(film.content_rating.as_deref(), Some(movie), "{country}");
            assert_eq!(series.title, "Game of Thrones");
            assert_eq!(series.content_rating.as_deref(), Some(show), "{country}");
        }
    }

    #[test]
    fn a_title_certified_in_neither_country_stays_unrated() {
        let movie = UnifiedMovie::new(MediaId::tmdb(603), "The Matrix");
        let listed: Vec<cameo::Certification> =
            serde_json::from_value(serde_json::json!([{"country": "DE", "rating": "16"}]))
                .expect("certifications");
        let details = UnifiedMovieDetails::new(movie).with_certifications(listed);
        let britain = CountryCode::parse("GB").unwrap();
        assert_eq!(map_movie_enrichment(&details, britain).content_rating, None);
    }

    /// An AniList title is credited too: the voice of each character, and the
    /// staff whose role is one a title is known by (issue #723).
    #[tokio::test]
    async fn an_anilist_title_gets_its_voice_cast_and_key_staff() {
        let (provider, _) = provider_over("US", |request| {
            let staff = |id: u32, name: &str| {
                serde_json::json!({"id": id, "name": {"full": name},
                    "image": {"large": format!("https://s4.anilist.co/{id}.jpg")}})
            };
            if !request.body.contains("MediaCredits") {
                return ok(serde_json::json!({"data": {"Media": {
                    "id": 5114, "title": {"romaji": "Hagane no Renkinjutsushi"}, "format": "TV"
                }}}));
            }
            ok(serde_json::json!({"data": {"Media": {
                "id": 5114,
                "characters": {"pageInfo": {"hasNextPage": false}, "edges": [
                    {"node": {"name": {"full": "Edward Elric"}},
                     "voiceActors": [staff(95061, "Romi Park")]}
                ]},
                "staff": {"pageInfo": {"hasNextPage": false}, "edges": [
                    {"role": "Director", "node": staff(100, "Yasuhiro Irie")},
                    {"role": "Original Creator", "node": staff(101, "Hiromu Arakawa")},
                    {"role": "Key Animation (ep 5)", "node": staff(102, "An Animator")}
                ]}
            }}}))
        })
        .await;

        let show = provider
            .show_enrichment(&ExternalMediaRef::new("anilist", "5114"))
            .await
            .expect("the show");
        assert_eq!(show.content_rating, None, "AniList reports none");
        let credits = show.credits.expect("AniList credits it");
        let crew = |job: &str| CreditRole::Crew {
            job: job.to_string(),
            department: None,
        };
        assert_eq!(
            credits
                .iter()
                .map(|c| (c.person_ref.as_str(), c.name.as_str(), c.role.clone()))
                .collect::<Vec<_>>(),
            [
                (
                    "anilist:staff:95061",
                    "Romi Park",
                    CreditRole::Cast {
                        character: Some("Edward Elric".to_string()),
                        billing_order: 0,
                    }
                ),
                ("anilist:staff:100", "Yasuhiro Irie", crew("Director")),
                (
                    "anilist:staff:101",
                    "Hiromu Arakawa",
                    crew("Original Creator")
                ),
            ]
        );
        assert_eq!(
            credits[0].profile_url.as_deref(),
            Some("https://s4.anilist.co/95061.jpg")
        );
    }

    /// A title is worth applying without its credits, and `None` leaves the
    /// stored ones alone where an empty list would erase them.
    #[tokio::test]
    async fn a_failed_credits_lookup_keeps_the_title_and_the_stored_credits() {
        let (provider, _) = provider_over("US", |request| {
            if request.target.contains("/credits") {
                (500, Vec::new(), "{}".to_string())
            } else {
                certified_tmdb(request)
            }
        })
        .await;
        let film = provider
            .movie_enrichment(&ExternalMediaRef::new("tmdb", "603"))
            .await
            .expect("the film");
        assert_eq!(film.title, "The Matrix");
        assert_eq!(film.credits, None);
    }

    /// Nothing is asked of a provider for an id that is not one of its ids.
    #[tokio::test]
    async fn a_malformed_tmdb_id_is_refused_unsent() {
        let (provider, received) = provider_over("US", certified_tmdb).await;
        let malformed = ExternalMediaRef::new("tmdb", "not-a-number");
        assert!(provider.movie_enrichment(&malformed).await.is_err());
        assert!(received.lock().unwrap().is_empty());
    }

    #[test]
    fn tmdb_keeps_priority_over_anilist() {
        let provider = build_client(
            CameoWiringConfig {
                tmdb_api_token: Some("test-token".to_string()),
                anilist_enabled: true,
                metadata_language: None,
                rating_country: CountryCode::US,
            },
            test_clock(),
        )
        .unwrap()
        .expect("both providers configured");
        assert_eq!(provider.provider_ids(), ["tmdb", "anilist"]);
    }

    #[test]
    fn maps_season_and_episode_enrichment() {
        let episode = UnifiedEpisode::new(1)
            .with_name("Pilot")
            .with_overview("The beginning.")
            .with_runtime(45)
            .with_still_url("https://example.com/still.jpg");
        let details = UnifiedSeasonDetails::new(MediaId::tmdb(1399), 1)
            .with_poster_url("https://example.com/poster.jpg")
            .with_episodes(vec![episode]);

        let enrichment = map_season_enrichment(&details);
        assert_eq!(enrichment.season_number, 1);
        assert_eq!(
            enrichment.poster_url.as_deref(),
            Some("https://example.com/poster.jpg")
        );
        assert_eq!(enrichment.episodes.len(), 1);
        assert_eq!(enrichment.episodes[0].title.as_deref(), Some("Pilot"));
        assert_eq!(enrichment.episodes[0].runtime_mins, Some(45));
    }

    #[test]
    fn to_media_id_roundtrips_external_ref() {
        let external_ref = ExternalMediaRef::new("tmdb", "603");
        let media_id = to_media_id(&external_ref).unwrap();
        assert_eq!(media_id.provider(), "tmdb");
        assert_eq!(media_id.as_u64(), Some(603));
    }

    /// A reference cameo cannot read as one of its ids is the provider's
    /// error, naming the reference, rather than a lookup of nothing.
    #[test]
    fn to_media_id_rejects_a_ref_with_no_native_id() {
        let err = to_media_id(&ExternalMediaRef::new("tmdb", "")).unwrap_err();
        assert!(
            matches!(&err, EnrichmentError::Provider(m) if m.contains("invalid external ref tmdb:")),
            "{err:?}"
        );
    }

    /// Every error cameo reports, and what enrichment reads it as: the
    /// variant decides whether a title is retried, given up on or left
    /// alone, so each one is named here.
    #[test]
    fn every_cameo_error_maps_to_its_enrichment_error() {
        use cameo::{CameoClientError as Client, ProviderError as Provider};
        let five = Some(std::time::Duration::from_secs(5));
        let cases: Vec<(Client, EnrichmentError)> = vec![
            (Client::NotConfigured, EnrichmentError::NotConfigured),
            (
                Client::Unsupported,
                EnrichmentError::Provider(
                    "no configured provider supports this operation".to_string(),
                ),
            ),
            (
                Client::Provider(Provider::NotFound),
                EnrichmentError::NotFound,
            ),
            (
                Client::Provider(Provider::Unsupported),
                EnrichmentError::Provider("operation not supported by this provider".to_string()),
            ),
            (
                Client::Provider(Provider::RateLimited { retry_after: five }),
                EnrichmentError::RateLimited { retry_after: five },
            ),
            (
                Client::Provider(Provider::RateLimited { retry_after: None }),
                EnrichmentError::RateLimited { retry_after: None },
            ),
            (
                Client::Provider(Provider::Auth("bad token".to_string())),
                EnrichmentError::Provider("auth error: bad token".to_string()),
            ),
            (
                Client::Provider(Provider::Api {
                    status: 502,
                    message: "bad gateway".to_string(),
                }),
                EnrichmentError::Provider("api error (HTTP 502): bad gateway".to_string()),
            ),
            (
                Client::Provider(Provider::Transport("connection reset".to_string())),
                EnrichmentError::Transport("connection reset".to_string()),
            ),
            (
                Client::Provider(Provider::Deserialization("eof".to_string())),
                EnrichmentError::Provider("deserialization error: eof".to_string()),
            ),
            (
                Client::Provider(Provider::InvalidInput("empty query".to_string())),
                EnrichmentError::Provider("invalid input: empty query".to_string()),
            ),
            (
                Client::Provider(Provider::Other("odd".to_string())),
                EnrichmentError::Provider("odd".to_string()),
            ),
        ];
        for (cameo_error, expected) in cases {
            let shown = format!("{cameo_error:?}");
            assert_eq!(
                format!("{:?}", map_client_error(cameo_error)),
                format!("{expected:?}"),
                "{shown}"
            );
        }
    }

    // ── Searching every provider ───────────────────────────────────────────
    //
    // The facade is cameo's own, with scripted search providers registered
    // in it, so what is under test is this adapter's walk over them.

    type ScriptedFailure = fn() -> cameo::ProviderError;

    /// A search provider answering every search with `hits` titles, or
    /// failing it with `fails`.
    struct ScriptedSearch {
        id: &'static str,
        hits: Vec<&'static str>,
        fails: Option<ScriptedFailure>,
        asked: std::sync::atomic::AtomicUsize,
    }

    impl ScriptedSearch {
        fn answering(id: &'static str, hits: Vec<&'static str>) -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self {
                id,
                hits,
                fails: None,
                asked: Default::default(),
            })
        }

        fn failing(id: &'static str, fails: ScriptedFailure) -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self {
                id,
                hits: Vec::new(),
                fails: Some(fails),
                asked: Default::default(),
            })
        }

        fn asked(&self) -> usize {
            self.asked.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn answer<T>(
            &self,
            make: impl Fn(MediaId, &'static str) -> T,
        ) -> Result<cameo::Page<T>, cameo::ProviderError> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(fails) = self.fails {
                return Err(fails());
            }
            let results = self
                .hits
                .iter()
                .copied()
                .enumerate()
                .map(|(n, title)| {
                    make(
                        MediaId::new(self.id, cameo::NativeId::Num(n as u64 + 1)),
                        title,
                    )
                })
                .collect();
            Ok(cameo::Page::offset(1, results, 1, self.hits.len() as u32))
        }
    }

    impl cameo::Provider for ScriptedSearch {
        fn id(&self) -> &str {
            self.id
        }

        fn capabilities(&self) -> &[cameo::Capability] {
            &[cameo::Capability::Search]
        }
    }

    #[cameo::async_trait::async_trait]
    impl cameo::SearchProvider for ScriptedSearch {
        async fn search_movies(
            &self,
            _query: &str,
            _page: Option<u32>,
        ) -> Result<cameo::Page<UnifiedMovie>, cameo::ProviderError> {
            self.answer(UnifiedMovie::new)
        }

        async fn search_tv_shows(
            &self,
            _query: &str,
            _page: Option<u32>,
        ) -> Result<cameo::Page<UnifiedTvShow>, cameo::ProviderError> {
            self.answer(UnifiedTvShow::new)
        }

        async fn search_people(
            &self,
            _query: &str,
            _page: Option<u32>,
        ) -> Result<cameo::Page<cameo::UnifiedPerson>, cameo::ProviderError> {
            Err(cameo::ProviderError::Unsupported)
        }

        async fn search_multi(
            &self,
            _query: &str,
            _page: Option<u32>,
        ) -> Result<cameo::Page<cameo::UnifiedSearchResult>, cameo::ProviderError> {
            Err(cameo::ProviderError::Unsupported)
        }
    }

    /// The adapter over a facade dispatching to `providers`, in that order.
    fn searching(providers: &[std::sync::Arc<ScriptedSearch>]) -> CameoEnrichmentProvider {
        let mut builder = cameo::CameoClient::builder();
        for provider in providers {
            builder = builder.register_search_provider(provider.clone());
        }
        let order: Vec<&str> = providers.iter().map(|provider| provider.id).collect();
        CameoEnrichmentProvider {
            client: builder.with_priority(order).build().unwrap(),
            tmdb: None,
            rating_country: CountryCode::US,
            clock: test_clock(),
        }
    }

    /// Each provider a search reaches is counted under its own id, by
    /// result, and a rate limit is counted as one too (issue #457).
    #[tokio::test]
    async fn each_providers_search_is_counted_under_its_own_id() {
        use crate::test_metrics::MetricsCapture;

        let capture = MetricsCapture::new();
        let _recorder = capture.install();
        let working = ScriptedSearch::answering("tmdb", vec!["Frieren"]);
        let limited = ScriptedSearch::failing("anilist", || cameo::ProviderError::RateLimited {
            retry_after: None,
        });
        let adapter = searching(&[working, limited]);

        assert!(matches!(
            adapter.search_shows(&query()).await,
            Err(EnrichmentError::RateLimited { .. })
        ));

        let recorded = capture.snapshot();
        let requests = |provider, result| {
            recorded.counter(
                "beam_provider_requests_total",
                &[("provider", provider), ("result", result)],
            )
        };
        assert_eq!(requests("tmdb", "ok"), Some(1));
        assert_eq!(requests("anilist", "rate_limited"), Some(1));
        assert_eq!(
            recorded.counter(
                "beam_provider_rate_limited_total",
                &[("provider", "anilist")]
            ),
            Some(1)
        );
        assert_eq!(
            recorded.counter("beam_provider_rate_limited_total", &[("provider", "tmdb")]),
            None
        );
        for provider in ["tmdb", "anilist"] {
            assert_eq!(
                recorded
                    .histogram(
                        "beam_provider_request_duration_seconds",
                        &[("provider", provider)]
                    )
                    .map(|samples| samples.len()),
                Some(1),
                "{provider} is timed once"
            );
        }
    }

    fn query() -> MediaQuery {
        MediaQuery {
            title: "Frieren".to_string(),
            year: None,
        }
    }

    /// A provider that fails is passed over: the others' hits are the
    /// answer, for movies and shows alike.
    #[tokio::test]
    async fn a_failing_provider_is_passed_over_for_the_next_ones_hits() {
        let broken = ScriptedSearch::failing("tmdb", || {
            cameo::ProviderError::Transport("connection reset".to_string())
        });
        let working = ScriptedSearch::answering("anilist", vec!["Frieren"]);
        let adapter = searching(&[broken.clone(), working.clone()]);

        let movies = adapter.search_movies(&query()).await.unwrap();
        assert_eq!(
            movies
                .iter()
                .map(|hit| hit.external_ref.as_str())
                .collect::<Vec<_>>(),
            ["anilist:1"]
        );
        let shows = adapter.search_shows(&query()).await.unwrap();
        assert_eq!(
            shows
                .iter()
                .map(|hit| hit.external_ref.as_str())
                .collect::<Vec<_>>(),
            ["anilist:1"]
        );
        assert_eq!((broken.asked(), working.asked()), (2, 2));
    }

    /// Every provider's hits are kept, in priority order.
    #[tokio::test]
    async fn every_providers_hits_are_kept_in_priority_order() {
        let first = ScriptedSearch::answering("tmdb", vec!["Frieren", "Frieren 2"]);
        let second = ScriptedSearch::answering("anilist", vec!["Frieren"]);
        let adapter = searching(&[first, second]);

        let movies = adapter.search_movies(&query()).await.unwrap();
        assert_eq!(
            movies
                .iter()
                .map(|hit| hit.external_ref.as_str())
                .collect::<Vec<_>>(),
            ["tmdb:1", "tmdb:2", "anilist:1"]
        );
    }

    /// With no hits from anyone, a failure is reported -- the last one -- so
    /// a passing fault is retried rather than read as "no such title".
    #[tokio::test]
    async fn no_hits_and_a_failure_is_the_last_failure() {
        let unauthorised =
            ScriptedSearch::failing("tmdb", || cameo::ProviderError::Auth("bad".to_string()));
        let unreachable = ScriptedSearch::failing("anilist", || {
            cameo::ProviderError::Transport("timed out".to_string())
        });
        let adapter = searching(&[unauthorised, unreachable]);
        let movies = adapter.search_movies(&query()).await;
        assert!(
            matches!(&movies, Err(EnrichmentError::Transport(m)) if m == "timed out"),
            "{movies:?}"
        );

        let empty = ScriptedSearch::answering("tmdb", Vec::new());
        let unreachable = ScriptedSearch::failing("anilist", || {
            cameo::ProviderError::Transport("timed out".to_string())
        });
        let adapter = searching(&[empty, unreachable]);
        let shows = adapter.search_shows(&query()).await;
        assert!(
            matches!(&shows, Err(EnrichmentError::Transport(_))),
            "an empty answer beside a failure is the failure: {shows:?}"
        );

        let empty = ScriptedSearch::answering("tmdb", Vec::new());
        let adapter = searching(&[empty]);
        assert!(
            adapter.search_movies(&query()).await.unwrap().is_empty(),
            "no hits and no failure is no match"
        );
    }

    /// A rate limit stops the search at once, carrying its delay: the next
    /// provider is not asked, and the hits before it are not answered.
    #[tokio::test]
    async fn a_rate_limit_stops_the_search_at_once() {
        let before = ScriptedSearch::answering("tmdb", vec!["Frieren"]);
        let limited = ScriptedSearch::failing("anilist", || cameo::ProviderError::RateLimited {
            retry_after: Some(std::time::Duration::from_secs(3)),
        });
        let after = ScriptedSearch::answering("other", vec!["Frieren"]);
        let adapter = searching(&[before, limited, after.clone()]);

        for searched in [
            adapter.search_movies(&query()).await.map(|hits| hits.len()),
            adapter.search_shows(&query()).await.map(|hits| hits.len()),
        ] {
            assert!(
                matches!(
                    searched,
                    Err(EnrichmentError::RateLimited { retry_after: Some(after) })
                        if after.as_secs() == 3
                ),
                "{searched:?}"
            );
        }
        assert_eq!(after.asked(), 0);
    }

    #[test]
    fn build_client_returns_none_when_nothing_configured() {
        let config = CameoWiringConfig {
            tmdb_api_token: None,
            anilist_enabled: false,
            metadata_language: None,
            rating_country: CountryCode::US,
        };
        let client = build_client(config, test_clock()).unwrap();
        assert!(client.is_none());
    }

    #[test]
    fn build_client_returns_some_when_anilist_enabled() {
        let config = CameoWiringConfig {
            tmdb_api_token: None,
            anilist_enabled: true,
            metadata_language: None,
            rating_country: CountryCode::US,
        };
        let client = build_client(config, test_clock())
            .unwrap()
            .expect("AniList is configured");
        assert_eq!(client.provider_ids(), ["anilist"]);
    }

    #[test]
    fn build_client_accepts_valid_metadata_language_for_tmdb() {
        // Client construction is offline (no discovery request); cameo only
        // validates the config, so a valid BCP-47 tag must build fine.
        let config = CameoWiringConfig {
            tmdb_api_token: Some("test-token".to_string()),
            anilist_enabled: false,
            metadata_language: Some("en-US".to_string()),
            rating_country: CountryCode::US,
        };
        let client = build_client(config, test_clock())
            .unwrap()
            .expect("TMDB is configured");
        assert_eq!(client.provider_ids(), ["tmdb"]);
    }

    #[test]
    fn build_client_rejects_invalid_metadata_language_with_clear_error() {
        // cameo validates BCP-47 at construction; the startup fallback path
        // logs this error before disabling enrichment, so it must name the
        // language problem rather than something opaque.
        let config = CameoWiringConfig {
            tmdb_api_token: Some("test-token".to_string()),
            anilist_enabled: false,
            metadata_language: Some("english".to_string()),
            rating_country: CountryCode::US,
        };
        let err = build_client(config, test_clock())
            .expect_err("an invalid language tag must fail the build");
        let message = err.to_string();
        assert!(
            message.contains("language") && message.contains("english"),
            "error must name the bad language tag, got: {message}"
        );
    }

    #[test]
    fn build_client_ignores_whitespace_only_metadata_language() {
        // Defense in depth: beam-server normalizes empty -> None, but the
        // wiring config is a public seam, so a stray whitespace value must
        // not reach cameo's validator and kill enrichment.
        let config = CameoWiringConfig {
            tmdb_api_token: Some("test-token".to_string()),
            anilist_enabled: false,
            metadata_language: Some("   ".to_string()),
            rating_country: CountryCode::US,
        };
        let client = build_client(config, test_clock())
            .unwrap()
            .expect("TMDB is configured");
        assert_eq!(client.provider_ids(), ["tmdb"]);
    }
}
