//! Titles as the peer protocol names them: by every external id Beam has for
//! them, and never by anything else.

use std::collections::HashMap;

use beam_domain::models::ProviderPin;
use beam_domain::models::watch_state::WatchTarget;
use beam_domain::repositories::{MovieRepository, ShowRepository};
use sea_orm::DbErr;
use stacks_link::wire::{LinkTitle, LinkTitleIds};
use uuid::Uuid;

use crate::models::time::date;

/// The titles of one batch, either way. Each show is read once.
pub(super) struct Titles<'a> {
    movies: &'a dyn MovieRepository,
    shows: &'a dyn ShowRepository,
    /// The ids of the shows that were named.
    named: HashMap<Uuid, Option<LinkTitleIds>>,
    /// The shows that were looked for, and the episodes of each by season and
    /// number.
    found: Vec<(LinkTitleIds, Option<FoundShow>)>,
}

struct FoundShow {
    id: Uuid,
    episodes: HashMap<(u32, u32), Uuid>,
}

/// The external ids of a movie or a show, or `None` when it has none. A pin is
/// one too: where no provider is configured it is the only one.
fn ids(
    tmdb_id: Option<u32>,
    imdb_id: Option<String>,
    tvdb_id: Option<u32>,
    anilist_id: Option<u32>,
    pinned_ref: Option<&str>,
) -> Option<LinkTitleIds> {
    let mut ids = LinkTitleIds {
        tmdb: tmdb_id.map(u64::from),
        imdb: imdb_id,
        tvdb: tvdb_id.map(u64::from),
        anilist: anilist_id.map(u64::from),
    };
    match pinned_ref.and_then(ProviderPin::parse) {
        Some(ProviderPin::Tmdb(id)) => ids.tmdb = ids.tmdb.or(Some(id.into())),
        Some(ProviderPin::Imdb(id)) => ids.imdb = ids.imdb.or(Some(id)),
        Some(ProviderPin::Tvdb(id)) => ids.tvdb = ids.tvdb.or(Some(id.into())),
        Some(ProviderPin::Anilist(id)) => ids.anilist = ids.anilist.or(Some(id.into())),
        None => {}
    }
    (ids != LinkTitleIds::default()).then_some(ids)
}

/// The ids as what a title is looked up by, the surest first. One that Beam
/// could not hold is left out.
fn pins(ids: &LinkTitleIds) -> impl Iterator<Item = ProviderPin> {
    let LinkTitleIds {
        tmdb,
        imdb,
        tvdb,
        anilist,
    } = ids;
    let number = |id: &Option<u64>| id.and_then(|id| u32::try_from(id).ok());
    [
        number(tmdb).map(ProviderPin::Tmdb),
        imdb.clone().map(ProviderPin::Imdb),
        number(tvdb).map(ProviderPin::Tvdb),
        number(anilist).map(ProviderPin::Anilist),
    ]
    .into_iter()
    .flatten()
}

impl<'a> Titles<'a> {
    pub(super) fn new(movies: &'a dyn MovieRepository, shows: &'a dyn ShowRepository) -> Self {
        Self {
            movies,
            shows,
            named: HashMap::new(),
            found: Vec::new(),
        }
    }

    /// The name of a title, or `None` for one without external ids.
    pub(super) async fn name(&mut self, target: WatchTarget) -> Result<Option<LinkTitle>, DbErr> {
        let (episode_id, show_id) = match target {
            WatchTarget::Movie { movie_id } => {
                let movie = self.movies.find_by_id(movie_id).await?;
                let ids = movie.and_then(|movie| {
                    ids(
                        movie.tmdb_id,
                        movie.imdb_id,
                        movie.tvdb_id,
                        movie.anilist_id,
                        movie.pinned_ref.as_deref(),
                    )
                });
                return Ok(ids.map(|ids| LinkTitle::Movie { ids }));
            }
            WatchTarget::Episode {
                episode_id,
                show_id,
            } => (episode_id, show_id),
        };
        let Some(show) = self.show_ids(show_id).await? else {
            return Ok(None);
        };
        let Some(episode) = self.shows.find_episode_by_id(episode_id).await? else {
            return Ok(None);
        };
        let season = self.shows.find_season_by_id(episode.season_id).await?;
        Ok(season.map(|season| LinkTitle::Episode {
            show,
            season: season.season_number,
            number: episode.episode_number,
            air_date: episode.air_date.map(date),
        }))
    }

    async fn show_ids(&mut self, show_id: Uuid) -> Result<Option<LinkTitleIds>, DbErr> {
        if let Some(named) = self.named.get(&show_id) {
            return Ok(named.clone());
        }
        let show = self.shows.find_by_id(show_id).await?;
        let ids = show.and_then(|show| {
            ids(
                show.tmdb_id,
                show.imdb_id,
                show.tvdb_id,
                show.anilist_id,
                show.pinned_ref.as_deref(),
            )
        });
        self.named.insert(show_id, ids.clone());
        Ok(ids)
    }

    /// The movie or the episode that a title names, or `None` when this server
    /// does not have it. A whole show is neither.
    pub(super) async fn find(&mut self, title: &LinkTitle) -> Result<Option<WatchTarget>, DbErr> {
        match title {
            LinkTitle::Movie { ids } => {
                for pin in pins(ids) {
                    if let Some(movie) = self.movies.find_by_pin(&pin).await? {
                        return Ok(Some(WatchTarget::Movie { movie_id: movie.id }));
                    }
                }
                Ok(None)
            }
            LinkTitle::Show { .. } => Ok(None),
            LinkTitle::Episode {
                show,
                season,
                number,
                air_date: _,
            } => {
                let show = self.find_show(show).await?;
                Ok(show.and_then(|show| {
                    let episode_id = *show.episodes.get(&(*season, *number))?;
                    Some(WatchTarget::Episode {
                        episode_id,
                        show_id: show.id,
                    })
                }))
            }
        }
    }

    async fn find_show(&mut self, ids: &LinkTitleIds) -> Result<Option<&FoundShow>, DbErr> {
        let known = self.found.iter().position(|(asked, _)| asked == ids);
        let index = match known {
            Some(index) => index,
            None => {
                let found = self.read_show(ids).await?;
                self.found.push((ids.clone(), found));
                self.found.len() - 1
            }
        };
        Ok(self.found[index].1.as_ref())
    }

    async fn read_show(&self, ids: &LinkTitleIds) -> Result<Option<FoundShow>, DbErr> {
        for pin in pins(ids) {
            let Some(show) = self.shows.find_by_pin(&pin).await? else {
                continue;
            };
            let episodes = self.shows.episode_outline(show.id).await?;
            return Ok(Some(FoundShow {
                id: show.id,
                episodes: episodes
                    .into_iter()
                    .map(|it| ((it.season_number, it.episode_number), it.episode_id))
                    .collect(),
            }));
        }
        Ok(None)
    }
}
