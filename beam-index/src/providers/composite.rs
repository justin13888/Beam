//! One [`EnrichmentProvider`] over several (issue #267): the cameo-backed
//! TMDB and AniList adapter, and TheTVDB's own, which does not go through
//! cameo (see [`super::tvdb`]).
//!
//! Searches ask every provider, in order, and answer every hit, so the
//! matcher ranks them together -- and an earlier provider wins a tie. A
//! lookup by id goes to the one provider whose name the id carries.

use std::sync::Arc;

use tracing::warn;

use beam_domain::providers::enrichment::{
    EnrichmentError, EnrichmentProvider, ExternalMediaRef, MediaQuery, MovieEnrichment,
    MovieSearchHit, SeasonEnrichment, ShowEnrichment, ShowSearchHit,
};

/// [`EnrichmentProvider`] dispatching to several, in priority order.
#[derive(Debug)]
pub struct CompositeEnrichmentProvider {
    providers: Vec<Arc<dyn EnrichmentProvider>>,
}

impl CompositeEnrichmentProvider {
    /// `providers` in priority order: the first is asked first, and wins a
    /// tie between equally good matches.
    pub fn new(providers: Vec<Arc<dyn EnrichmentProvider>>) -> Self {
        Self { providers }
    }

    /// The provider that resolves `id`, or `NotConfigured` when none does:
    /// a match made through a provider since unconfigured stays pending
    /// rather than being searched away.
    fn owner(&self, id: &ExternalMediaRef) -> Result<&dyn EnrichmentProvider, EnrichmentError> {
        self.providers
            .iter()
            .find(|provider| {
                provider
                    .available_providers()
                    .iter()
                    .any(|name| name == id.provider())
            })
            .map(|provider| &**provider)
            .ok_or(EnrichmentError::NotConfigured)
    }
}

/// Every source's hits, asked in turn and kept in that order: `searches`
/// pairs each source -- named for the log -- with its search, a future that
/// does nothing until awaited, so each runs only once the source before it
/// has answered. (A `Vec` rather than an iterator: a lazily mapped iterator
/// held across an `.await` keeps an `async_trait` future from being proven
/// `Send`.) A rate limit stops the
/// search at once -- the sweep backs off rather than ask anyone else
/// meanwhile -- and another failure only fails the search when no source
/// found a hit, as the last failure.
///
/// The composite asks its providers this way, and the cameo provider its
/// own TMDB and AniList clients.
pub(crate) async fn search_in_turn<S, T, F>(
    searches: Vec<(S, F)>,
) -> Result<Vec<T>, EnrichmentError>
where
    S: std::fmt::Debug,
    F: std::future::Future<Output = Result<Vec<T>, EnrichmentError>>,
{
    let mut hits = Vec::new();
    let mut last_err = None;
    for (source, search) in searches {
        match search.await {
            Ok(found) => hits.extend(found),
            Err(err @ EnrichmentError::RateLimited { .. }) => return Err(err),
            Err(err) => {
                warn!(source = ?source, error = %err, "a provider's search failed; asking the next");
                last_err = Some(err);
            }
        }
    }
    match last_err {
        Some(err) if hits.is_empty() => Err(err),
        _ => Ok(hits),
    }
}

#[async_trait::async_trait]
impl EnrichmentProvider for CompositeEnrichmentProvider {
    fn available_providers(&self) -> Vec<String> {
        self.providers
            .iter()
            .flat_map(|provider| provider.available_providers())
            .collect()
    }

    async fn search_movies(
        &self,
        query: &MediaQuery,
    ) -> Result<Vec<MovieSearchHit>, EnrichmentError> {
        search_in_turn(
            self.providers
                .iter()
                .map(|provider| {
                    (
                        provider.available_providers(),
                        provider.search_movies(query),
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
            self.providers
                .iter()
                .map(|provider| (provider.available_providers(), provider.search_shows(query)))
                .collect(),
        )
        .await
    }

    async fn movie_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<MovieEnrichment, EnrichmentError> {
        self.owner(id)?.movie_enrichment(id).await
    }

    async fn show_enrichment(
        &self,
        id: &ExternalMediaRef,
    ) -> Result<ShowEnrichment, EnrichmentError> {
        self.owner(id)?.show_enrichment(id).await
    }

    async fn season_enrichment(
        &self,
        show: &ExternalMediaRef,
        season_number: u32,
    ) -> Result<SeasonEnrichment, EnrichmentError> {
        self.owner(show)?
            .season_enrichment(show, season_number)
            .await
    }

    async fn invalidate(&self, id: &ExternalMediaRef) {
        if let Ok(provider) = self.owner(id) {
            provider.invalidate(id).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beam_domain::providers::enrichment::test_utils::InMemoryEnrichmentProvider;

    fn show_hit(provider: &str, id: &str, title: &str) -> ShowSearchHit {
        ShowSearchHit {
            external_ref: ExternalMediaRef::new(provider, id),
            title: title.to_string(),
            original_title: None,
            year: None,
            popularity: None,
            vote_average: None,
        }
    }

    fn query(title: &str) -> MediaQuery {
        MediaQuery {
            title: title.to_string(),
            year: None,
        }
    }

    fn composite(providers: Vec<InMemoryEnrichmentProvider>) -> CompositeEnrichmentProvider {
        CompositeEnrichmentProvider::new(
            providers
                .into_iter()
                .map(|provider| Arc::new(provider) as Arc<dyn EnrichmentProvider>)
                .collect(),
        )
    }

    #[tokio::test]
    async fn a_search_answers_every_providers_hits_in_priority_order() {
        let provider = composite(vec![
            InMemoryEnrichmentProvider::new(&["tmdb", "anilist"])
                .with_show_search("Frieren", vec![show_hit("tmdb", "209867", "Frieren")]),
            InMemoryEnrichmentProvider::new(&["tvdb"])
                .with_show_search("Frieren", vec![show_hit("tvdb", "424536", "Frieren")]),
        ]);

        assert_eq!(provider.available_providers(), ["tmdb", "anilist", "tvdb"]);
        let hits = provider.search_shows(&query("Frieren")).await.unwrap();
        let refs: Vec<&str> = hits.iter().map(|hit| hit.external_ref.as_str()).collect();
        assert_eq!(refs, ["tmdb:209867", "tvdb:424536"]);
    }

    #[tokio::test]
    async fn a_failing_provider_fails_the_search_only_when_nothing_was_found() {
        let failing = || {
            InMemoryEnrichmentProvider::new(&["tmdb"])
                .with_search_error(|| EnrichmentError::Transport("connection reset".into()))
        };
        let found = composite(vec![
            failing(),
            InMemoryEnrichmentProvider::new(&["tvdb"])
                .with_show_search("Frieren", vec![show_hit("tvdb", "424536", "Frieren")]),
        ]);
        assert_eq!(
            found.search_shows(&query("Frieren")).await.unwrap().len(),
            1
        );

        // Nothing found anywhere, and one provider failed: the failure is
        // the answer, so the title is retried rather than left unmatched.
        let nothing = composite(vec![failing(), InMemoryEnrichmentProvider::new(&["tvdb"])]);
        assert!(matches!(
            nothing.search_movies(&query("Frieren")).await,
            Err(EnrichmentError::Transport(_))
        ));
    }

    #[tokio::test]
    async fn a_rate_limit_stops_the_search_whatever_was_found() {
        let provider = composite(vec![
            InMemoryEnrichmentProvider::new(&["tmdb"])
                .with_show_search("Frieren", vec![show_hit("tmdb", "209867", "Frieren")]),
            InMemoryEnrichmentProvider::new(&["tvdb"]).with_search_error(|| {
                EnrichmentError::RateLimited {
                    retry_after: Some(std::time::Duration::from_secs(5)),
                }
            }),
        ]);
        assert!(matches!(
            provider.search_shows(&query("Frieren")).await,
            Err(EnrichmentError::RateLimited { retry_after: Some(after) })
                if after.as_secs() == 5
        ));
    }

    /// A provider holding a title under every id, named `who`, so an answer
    /// says which provider gave it.
    fn answering_as(
        names: &[&str],
        who: &str,
        ids: &[&ExternalMediaRef],
    ) -> InMemoryEnrichmentProvider {
        let mut provider = InMemoryEnrichmentProvider::new(names);
        for id in ids {
            provider = provider
                .with_movie_enrichment_at(
                    (*id).clone(),
                    MovieEnrichment {
                        title: who.to_string(),
                        ..Default::default()
                    },
                )
                .with_show_enrichment(
                    (*id).clone(),
                    ShowEnrichment {
                        title: who.to_string(),
                        ..Default::default()
                    },
                )
                .with_season_enrichment(
                    (*id).clone(),
                    SeasonEnrichment {
                        season_number: 1,
                        poster_url: Some(who.to_string()),
                        ..Default::default()
                    },
                );
        }
        provider
    }

    /// Both providers could answer either id, so only the routing decides
    /// who does: each lookup reaches the provider the id names, and only it.
    #[tokio::test]
    async fn every_lookup_is_answered_by_the_provider_the_id_names_and_no_other() {
        let tmdb_ref = ExternalMediaRef::new("tmdb", "1399");
        let tvdb_ref = ExternalMediaRef::new("tvdb", "121361");
        let both = [&tmdb_ref, &tvdb_ref];
        let tmdb = Arc::new(answering_as(&["tmdb"], "tmdb", &both));
        let tvdb = Arc::new(answering_as(&["tvdb"], "tvdb", &both));
        let provider = CompositeEnrichmentProvider::new(vec![tmdb.clone(), tvdb.clone()]);

        for (id, owner) in [(&tmdb_ref, "tmdb"), (&tvdb_ref, "tvdb")] {
            assert_eq!(provider.movie_enrichment(id).await.unwrap().title, owner);
            assert_eq!(provider.show_enrichment(id).await.unwrap().title, owner);
            assert_eq!(
                provider
                    .season_enrichment(id, 1)
                    .await
                    .unwrap()
                    .poster_url
                    .as_deref(),
                Some(owner)
            );
            provider.invalidate(id).await;
        }
        // An id no provider resolves invalidates nothing, and fails nothing.
        provider
            .invalidate(&ExternalMediaRef::new("imdb", "tt0944947"))
            .await;
        assert_eq!(tmdb.invalidated_refs(), ["tmdb:1399"]);
        assert_eq!(tvdb.invalidated_refs(), ["tvdb:121361"]);
    }

    /// Where two providers claim the same name, the first in priority order
    /// answers for it.
    #[tokio::test]
    async fn the_first_provider_to_claim_a_name_answers_for_it() {
        let id = ExternalMediaRef::new("tmdb", "603");
        let first = Arc::new(answering_as(&["anilist", "tmdb"], "first", &[&id]));
        let second = Arc::new(answering_as(&["tmdb"], "second", &[&id]));
        let provider = CompositeEnrichmentProvider::new(vec![first.clone(), second.clone()]);

        assert_eq!(provider.movie_enrichment(&id).await.unwrap().title, "first");
        assert_eq!(provider.show_enrichment(&id).await.unwrap().title, "first");
        provider.invalidate(&id).await;
        assert_eq!(first.invalidated_refs(), ["tmdb:603"]);
        assert!(second.invalidated_refs().is_empty());
    }

    /// The shared contract, over a composite whose second provider knows
    /// the titles and whose first knows nothing: a lookup by id reaches the
    /// provider the id names, and a search every provider.
    mod contract {
        use super::*;
        use crate::providers::contract::{enrichment_provider_contract, knowing, subject};

        async fn setup() -> crate::providers::contract::ContractSubject {
            subject(
                Arc::new(composite(vec![
                    InMemoryEnrichmentProvider::new(&["anilist"]),
                    knowing("tmdb"),
                ])),
                "tmdb",
            )
        }

        enrichment_provider_contract!(setup);
    }

    #[tokio::test]
    async fn an_id_no_provider_resolves_is_not_configured() {
        let provider = composite(vec![InMemoryEnrichmentProvider::new(&["tmdb"])]);
        let anilist = ExternalMediaRef::new("anilist", "5114");
        assert!(matches!(
            provider.movie_enrichment(&anilist).await,
            Err(EnrichmentError::NotConfigured)
        ));
        assert!(matches!(
            provider.show_enrichment(&anilist).await,
            Err(EnrichmentError::NotConfigured)
        ));
    }
}
