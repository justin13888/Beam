use async_trait::async_trait;
use sea_orm::DbErr;
use uuid::Uuid;

use crate::models::watch_sync::{ReceivedChange, TitleAnswer, TitleToAsk, WaitingChange};

/// What keeps linked users' watched titles the same on Beam and on Stacks
/// (issue #726).
///
/// The other half of it is in the writes themselves. For a user with an
/// active link, [`crate::repositories::WatchStateRepository`] stores each play
/// it counts and each title it unmarks as a [`WaitingChange`], in the
/// transaction that writes the row, and
/// [`crate::repositories::StacksLinkRepository::activate`] stores one for
/// every title its user has watched.
///
/// Nothing here is for a link that was ended, and no method looks at what the
/// user may see: nothing of it is shown to them.
#[async_trait]
pub trait WatchSyncRepository: Send + Sync + std::fmt::Debug {
    /// The active links.
    async fn links(&self) -> Result<Vec<Uuid>, DbErr>;

    /// At most `limit` of the changes the peer of `link` has yet to hear of,
    /// first made first.
    async fn waiting(&self, link: Uuid, limit: u64) -> Result<Vec<WaitingChange>, DbErr>;

    /// Forgets those of the waiting changes that `ids` names: they were
    /// delivered, or never can be.
    async fn forget_waiting(&self, ids: &[Uuid]) -> Result<(), DbErr>;

    /// Forgets those of the waiting changes that `ids` names, whose titles
    /// have no external id to be told by. Each title is asked for once it has
    /// one, whatever was known of it, and its history told then.
    async fn postpone(&self, ids: &[Uuid]) -> Result<(), DbErr>;

    /// Applies what the user of `link` did on Stacks, in order, as
    /// [`crate::models::watch_sync::SyncedTitle::receive`] says, and answers
    /// whether the link is active. All of it is kept, or none.
    ///
    /// An event whose id the link has seen changes nothing, and neither does
    /// one without a target. Nothing becomes a waiting change: it came from
    /// the peer.
    async fn receive(&self, link: Uuid, changes: Vec<ReceivedChange>) -> Result<bool, DbErr>;

    /// At most `limit` movies and episodes with external ids whose state the
    /// two servers have yet to compare for `link`, because Beam did not have
    /// them, or not by these ids, when it last could. Those that Beam had as
    /// the link was made are not among them: each side sends its own history
    /// then.
    async fn titles_to_ask(&self, link: Uuid, limit: u64) -> Result<Vec<TitleToAsk>, DbErr>;

    /// Merges what Stacks answered for titles, as
    /// [`crate::models::watch_sync::SyncedTitle::settle`] says, and does not
    /// ask for them again. What Stacks has to hear becomes a waiting change.
    /// Nothing is kept for a link that is not active.
    async fn settle(&self, link: Uuid, answers: Vec<TitleAnswer>) -> Result<(), DbErr>;
}

/// Test doubles. Gated behind `test-utils` so downstream crates can depend on
/// them without them reaching a release build. See
/// [`crate::services::clock::in_memory`] for why the `#[mutants::skip]` is
/// required.
#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    use chrono::{DateTime, Utc};

    use super::*;
    use crate::models::stacks_link::StacksAccountLink;
    use crate::models::watch_state::{WatchState, WatchTarget};
    use crate::models::watch_sync::{SyncedRow, SyncedTitle, WatchChange};
    use crate::repositories::movie::in_memory::InMemoryMovieRepository;
    use crate::repositories::show::in_memory::InMemoryShowRepository;
    use crate::repositories::watch_state::in_memory::{InMemoryWatchStateRepository, fresh, key};

    /// What the watched state's double keeps for linked users, by link and
    /// title.
    #[derive(Debug, Default)]
    pub struct SyncTables {
        /// The links whose user's history is in `waiting`.
        merging: HashSet<Uuid>,
        /// The links whose titles were noted in `asked` as they were made.
        noted: HashSet<Uuid>,
        waiting: Vec<(Uuid, WaitingChange)>,
        changed: HashMap<(Uuid, Uuid), DateTime<Utc>>,
        seen: HashSet<(Uuid, Uuid)>,
        asked: HashMap<(Uuid, Uuid), String>,
    }

    impl SyncTables {
        /// What activating each of `links` stores: a change for every title
        /// its user has watched. Called before anything else is written.
        pub(crate) fn begin(&mut self, links: &[StacksAccountLink], rows: &[WatchState]) {
            for link in links {
                if !self.merging.insert(link.id) {
                    continue;
                }
                let mut watched: Vec<_> = rows
                    .iter()
                    .filter(|row| row.user_id == link.user_id)
                    .filter_map(|row| Some((row.target, synced(row).history()?)))
                    .collect();
                watched.sort_by_key(|(target, (at, _))| (*at, key(*target)));
                for (target, (at, change)) in watched {
                    self.queue(link.id, target, at, change);
                }
            }
        }

        fn queue(&mut self, link: Uuid, target: WatchTarget, at: DateTime<Utc>, c: WatchChange) {
            let waiting = WaitingChange {
                id: Uuid::new_v4(),
                target,
                at,
                change: c,
            };
            self.waiting.push((link, waiting));
        }

        /// A change the user of `link` made here.
        pub(crate) fn made(
            &mut self,
            link: Uuid,
            target: WatchTarget,
            at: DateTime<Utc>,
            change: WatchChange,
        ) {
            self.queue(link, target, at, change);
            self.changed.insert((link, key(target)), at);
        }

        /// What [`crate::repositories::WatchStateRepository::carry`] does
        /// here, once `rows` are merged.
        pub(crate) fn carry(
            &mut self,
            from: WatchTarget,
            to: WatchTarget,
            links: &[StacksAccountLink],
            rows: &[WatchState],
        ) {
            for (_, waiting) in &mut self.waiting {
                if key(waiting.target) == key(from) {
                    waiting.target = to;
                }
            }
            let gone: Vec<_> = self
                .changed
                .extract_if(|(_, title), _| *title == key(from))
                .collect();
            for ((link, _), at) in gone {
                let kept = self.changed.entry((link, key(to))).or_insert(at);
                *kept = (*kept).max(at);
            }
            for link in links {
                let mut of_user = rows.iter().filter(|row| row.user_id == link.user_id);
                if of_user.any(|row| key(row.target) == key(to)) {
                    self.asked.remove(&(link.id, key(to)));
                }
            }
        }
    }

    fn synced(row: &WatchState) -> SyncedTitle {
        SyncedTitle {
            row: Some(SyncedRow {
                position_secs: row.position_secs,
                completed: row.completed,
                play_count: row.play_count,
                last_played_at: row.last_played_at,
            }),
            changed_at: None,
        }
    }

    /// In-memory stand-in for the SQL repository, over the doubles of the
    /// watched state and the titles.
    #[derive(Debug)]
    pub struct InMemoryWatchSyncRepository {
        watch: Arc<InMemoryWatchStateRepository>,
        movies: Arc<InMemoryMovieRepository>,
        shows: Arc<InMemoryShowRepository>,
    }

    impl InMemoryWatchSyncRepository {
        pub fn new(
            watch: Arc<InMemoryWatchStateRepository>,
            movies: Arc<InMemoryMovieRepository>,
            shows: Arc<InMemoryShowRepository>,
        ) -> Self {
            Self {
                watch,
                movies,
                shows,
            }
        }

        /// Every title with external ids.
        fn titles(&self) -> Vec<TitleToAsk> {
            let mut titles = Vec::new();
            for movie in self.movies.movies.lock().unwrap().values() {
                let ids = (movie.tmdb_id, &movie.imdb_id, movie.tvdb_id);
                let others = (movie.anilist_id, &movie.pinned_ref);
                if ids != (None, &None, None) || others != (None, &None) {
                    titles.push(TitleToAsk {
                        target: WatchTarget::Movie { movie_id: movie.id },
                        named: format!("{ids:?} {others:?}"),
                    });
                }
            }
            let episodes = self.shows.episodes.lock().unwrap();
            let seasons = self.shows.seasons.lock().unwrap();
            let shows = self.shows.shows.lock().unwrap();
            for episode in episodes.values() {
                let Some((season, show)) = seasons
                    .get(&episode.season_id)
                    .and_then(|season| Some((season, shows.get(&season.show_id)?)))
                else {
                    continue;
                };
                let ids = (show.tmdb_id, &show.imdb_id, show.tvdb_id);
                let others = (show.anilist_id, &show.pinned_ref);
                if ids != (None, &None, None) || others != (None, &None) {
                    let number = (season.season_number, episode.episode_number);
                    titles.push(TitleToAsk {
                        target: WatchTarget::Episode {
                            episode_id: episode.id,
                            show_id: show.id,
                        },
                        named: format!("{ids:?} {others:?} {number:?}"),
                    });
                }
            }
            titles
        }

        /// The tables, with what making the active links stores in them.
        fn with<T>(
            &self,
            f: impl FnOnce(&mut Vec<WatchState>, &mut SyncTables, &[StacksAccountLink]) -> T,
        ) -> T {
            let titles = self.titles();
            let links = self.watch.links.active();
            let mut rows = self.watch.rows();
            let mut tables = self.watch.sync.lock().unwrap();
            for link in &links {
                if tables.noted.insert(link.id) {
                    for TitleToAsk { target, named } in &titles {
                        tables
                            .asked
                            .insert((link.id, key(*target)), named.to_owned());
                    }
                }
            }
            f(&mut rows, &mut tables, &links)
        }
    }

    fn active(links: &[StacksAccountLink], link: Uuid) -> Option<&StacksAccountLink> {
        links.iter().find(|held| held.id == link)
    }

    /// Reads a title, lets `f` change it, and writes it back.
    fn update<T>(
        rows: &mut Vec<WatchState>,
        tables: &mut SyncTables,
        link: &StacksAccountLink,
        target: WatchTarget,
        f: impl FnOnce(&mut SyncedTitle) -> T,
    ) -> T {
        let title_key = (link.id, key(target));
        let found = rows
            .iter()
            .position(|row| row.user_id == link.user_id && key(row.target) == key(target));
        let mut title = SyncedTitle {
            row: found.and_then(|index| synced(&rows[index]).row),
            changed_at: tables.changed.get(&title_key).copied(),
        };
        let result = f(&mut title);
        if let Some(at) = title.changed_at {
            tables.changed.insert(title_key, at);
        }
        match (title.row, found) {
            (None, None) => {}
            (None, Some(index)) => {
                rows.remove(index);
            }
            (Some(after), found) => {
                let index = found.unwrap_or_else(|| {
                    rows.push(fresh(link.user_id, target, after.last_played_at));
                    rows.len() - 1
                });
                let row = &mut rows[index];
                row.position_secs = after.position_secs;
                row.completed = after.completed;
                row.play_count = after.play_count;
                row.last_played_at = after.last_played_at;
            }
        }
        result
    }

    #[async_trait]
    impl WatchSyncRepository for InMemoryWatchSyncRepository {
        async fn links(&self) -> Result<Vec<Uuid>, DbErr> {
            Ok(self.with(|_, _, links| links.iter().map(|link| link.id).collect()))
        }

        async fn waiting(&self, link: Uuid, limit: u64) -> Result<Vec<WaitingChange>, DbErr> {
            Ok(self.with(|_, tables, _| {
                let of_link = tables.waiting.iter().filter(|(held, _)| *held == link);
                of_link
                    .take(limit as usize)
                    .map(|(_, waiting)| waiting.clone())
                    .collect()
            }))
        }

        async fn forget_waiting(&self, ids: &[Uuid]) -> Result<(), DbErr> {
            self.with(|_, tables, _| tables.waiting.retain(|(_, it)| !ids.contains(&it.id)));
            Ok(())
        }

        async fn postpone(&self, ids: &[Uuid]) -> Result<(), DbErr> {
            self.with(|_, tables, _| {
                for (link, gone) in tables
                    .waiting
                    .extract_if(.., |(_, it)| ids.contains(&it.id))
                {
                    tables.asked.remove(&(link, key(gone.target)));
                }
            });
            Ok(())
        }

        async fn receive(&self, link: Uuid, changes: Vec<ReceivedChange>) -> Result<bool, DbErr> {
            Ok(self.with(|rows, tables, links| {
                let Some(link) = active(links, link) else {
                    return false;
                };
                for received in changes {
                    let ReceivedChange {
                        event_id,
                        target,
                        at,
                        change,
                    } = received;
                    if let (true, Some(target)) = (tables.seen.insert((link.id, event_id)), target)
                    {
                        update(rows, tables, link, target, |title| {
                            title.receive(at, change);
                        });
                    }
                }
                true
            }))
        }

        async fn titles_to_ask(&self, link: Uuid, limit: u64) -> Result<Vec<TitleToAsk>, DbErr> {
            let mut titles = self.titles();
            self.with(|_, tables, _| {
                titles.retain(|TitleToAsk { target, named }| {
                    tables.asked.get(&(link, key(*target))) != Some(named)
                });
            });
            titles.sort_by_key(|title| key(title.target));
            titles.truncate(limit as usize);
            Ok(titles)
        }

        async fn settle(&self, link: Uuid, answers: Vec<TitleAnswer>) -> Result<(), DbErr> {
            self.with(|rows, tables, links| {
                let Some(link) = active(links, link) else {
                    return;
                };
                for TitleAnswer { asked, state } in answers {
                    let TitleToAsk { target, named } = asked;
                    let told = update(rows, tables, link, target, |title| {
                        title.settle(state, link.linked_at)
                    });
                    if let Some((at, change)) = told {
                        tables.queue(link.id, target, at, change);
                    }
                    tables.asked.insert((link.id, key(target)), named);
                }
            });
            Ok(())
        }
    }
}

#[cfg(any(test, feature = "test-utils"))]
pub use in_memory::InMemoryWatchSyncRepository;

#[cfg(test)]
mod contract_over_in_memory {
    use std::sync::Arc;

    use uuid::Uuid as FixtureUuid;

    use crate::repositories::movie::in_memory::InMemoryMovieRepository;
    use crate::repositories::show::in_memory::InMemoryShowRepository;
    use crate::repositories::stacks_link::in_memory::InMemoryStacksLinkRepository;
    use crate::repositories::watch_state::in_memory::InMemoryWatchStateRepository;
    use crate::repositories::{MovieRepository, ShowRepository};
    use crate::services::TestClock;

    struct Fixture {
        watch: Arc<InMemoryWatchStateRepository>,
        sync: super::InMemoryWatchSyncRepository,
        links: Arc<InMemoryStacksLinkRepository>,
        movies: Arc<InMemoryMovieRepository>,
        shows: Arc<InMemoryShowRepository>,
        clock: Arc<TestClock>,
    }

    #[async_trait::async_trait]
    impl WatchSyncFixture for Fixture {
        fn sync(&self) -> &dyn crate::repositories::WatchSyncRepository {
            &self.sync
        }

        fn watch(&self) -> &dyn crate::repositories::WatchStateRepository {
            self.watch.as_ref()
        }

        fn links(&self) -> &dyn crate::repositories::StacksLinkRepository {
            self.links.as_ref()
        }

        fn movies(&self) -> &dyn MovieRepository {
            self.movies.as_ref()
        }

        fn shows(&self) -> &dyn ShowRepository {
            self.shows.as_ref()
        }

        fn clock(&self) -> &TestClock {
            &self.clock
        }

        async fn new_session(&self) -> (FixtureUuid, FixtureUuid) {
            (FixtureUuid::new_v4(), FixtureUuid::new_v4())
        }

        async fn new_file(&self) -> FixtureUuid {
            FixtureUuid::new_v4()
        }
    }

    async fn setup() -> Fixture {
        let clock = Arc::new(TestClock::new());
        let links = Arc::new(InMemoryStacksLinkRepository::default());
        let movies = Arc::new(InMemoryMovieRepository::default());
        let watch = Arc::new(InMemoryWatchStateRepository::syncing(
            clock.clone(),
            links.clone(),
        ));
        let shows = InMemoryShowRepository::default().linking_watch_state(watch.clone());
        let shows = Arc::new(shows);
        Fixture {
            sync: super::InMemoryWatchSyncRepository::new(
                watch.clone(),
                movies.clone(),
                shows.clone(),
            ),
            watch,
            links,
            movies,
            shows,
            clock,
        }
    }

    crate::watch_sync_repository_contract!(setup);
}
