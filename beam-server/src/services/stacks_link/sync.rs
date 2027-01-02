//! Keeping what linked users watched, and where they stopped, the same here and
//! on the Stacks server (issues #726 and #727): "Syncing watch data" and "Watch
//! states" in the peer protocol.
//!
//! What a user does here is stored for Stacks by the store that keeps it, in
//! the same transaction, and sent from the background ([`StacksSync::run`]):
//! nothing that plays or marks a title waits for Stacks, or fails with it. What
//! they do there arrives in [`StacksSync::receive`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};

use beam_domain::models::watch_state::WatchTarget;
use beam_domain::models::watch_sync::{
    ReceivedChange, StacksWatchState, TitleAnswer, TitleToAsk, WaitingChange, WatchChange,
    WatchPosition,
};
use beam_domain::repositories::{MovieRepository, ShowRepository, WatchSyncRepository};
use beam_domain::services::Clock;
use chrono::{DateTime, Utc};
use jiff::Timestamp;
use kynos::http::StatusCode;
use sea_orm::DbErr;
use stacks_link::ClientError;
use stacks_link::wire::{
    LinkChange, LinkEvent, LinkEventBatch, LinkPlay, LinkProgress, LinkTitle, LinkUnwatched,
    WatchState, WatchStateQuery, WatchStates,
};
use uuid::Uuid;

use super::accounts::{LinkUnusable, StacksAccounts, StacksPeer, is_unanswered};
use super::positions::Positions;
use super::titles::Titles;
use crate::models::time::{instant, timestamp};

/// How often there is a look for changes to send.
const SEND_INTERVAL: Duration = Duration::from_secs(5);

/// How often there is a look for titles to ask Stacks for, which reads all of
/// them.
const ASK_INTERVAL: Duration = Duration::from_secs(60);

/// How many changes or titles go in one request: the most the protocol allows.
const BATCH: u64 = 100;

/// How long a link waits after its first failure in a row. Each wait is twice
/// the last.
const FIRST_RETRY: Duration = Duration::from_secs(10);
/// The longest a link waits after a failure.
const LONGEST_RETRY: Duration = Duration::from_secs(300);

/// See the module documentation.
#[derive(Debug)]
pub struct StacksSync {
    accounts: Arc<StacksAccounts>,
    peer: Arc<dyn StacksPeer>,
    store: Arc<dyn WatchSyncRepository>,
    movies: Arc<dyn MovieRepository>,
    shows: Arc<dyn ShowRepository>,
    positions: Positions,
    clock: Arc<dyn Clock>,
    /// The links whose last request failed.
    failing: StdMutex<HashMap<Uuid, Failing>>,
}

#[derive(Clone, Copy, Debug)]
struct Failing {
    /// How often in a row.
    times: u32,
    retry_at: Instant,
}

/// Why a link's turn came to nothing.
enum Failure {
    /// Stacks did not do what it was asked. All of it is kept.
    Stacks(ClientError),
    Db(DbErr),
}

impl From<DbErr> for Failure {
    fn from(error: DbErr) -> Self {
        Self::Db(error)
    }
}

/// Whether Stacks would refuse the same request each time. With more than one
/// event or title in it, one of them may be to blame.
fn is_invalid(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::Status(
            StatusCode::BAD_REQUEST
                | StatusCode::PAYLOAD_TOO_LARGE
                | StatusCode::UNPROCESSABLE_ENTITY
        )
    )
}

/// What Stacks says of a title, or `None` when it knows only its position.
fn state_of(state: &WatchState, now: Timestamp) -> Option<StacksWatchState> {
    let changed_at = state.changed_at.or(state.last_watched_at)?;
    Some(StacksWatchState {
        plays: state.plays,
        last_watched_at: state.last_watched_at.map(|at| instant(at.min(now))),
        changed_at: instant(changed_at.min(now)),
    })
}

impl StacksSync {
    pub(super) fn new(
        accounts: Arc<StacksAccounts>,
        peer: Arc<dyn StacksPeer>,
        store: Arc<dyn WatchSyncRepository>,
        movies: Arc<dyn MovieRepository>,
        shows: Arc<dyn ShowRepository>,
        positions: Positions,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            accounts,
            peer,
            store,
            movies,
            shows,
            positions,
            clock,
            failing: StdMutex::default(),
        }
    }

    /// What `link` has yet to send.
    #[cfg(test)]
    pub(crate) async fn waiting(&self, link: Uuid) -> Vec<WaitingChange> {
        let now = self.clock.now();
        self.store.waiting(link, now, u64::MAX).await.unwrap()
    }

    fn titles(&self) -> Titles<'_> {
        Titles::new(self.movies.as_ref(), self.shows.as_ref())
    }

    /// Apply what the user of `link` did on Stacks, oldest first. When this
    /// succeeds every event is dealt with for good: applied, seen before, or
    /// of a title this server does not have.
    ///
    /// Whether the user may see a title makes no difference, and the answer
    /// says nothing of it. What is stored shows only where the title does.
    ///
    /// # Errors
    ///
    /// Why none of them was.
    pub async fn receive(&self, link: Uuid, events: Vec<LinkEvent>) -> Result<(), LinkUnusable> {
        let user = self.accounts.usable(link).await?.user_id;
        let now = timestamp(self.clock.now());
        let mut titles = self.titles();
        let mut changes = Vec::with_capacity(events.len());
        for event in events {
            let (event_id, at) = (event.id, event.effective_at(now));
            let mut at_position = None;
            let (title, mut change) = match event.into_change() {
                Some(LinkChange::Play(play)) => {
                    let LinkPlay {
                        title,
                        watched_at,
                        by_hand,
                        count,
                    } = play;
                    let change = WatchChange::Play {
                        watched_at: watched_at.map(|at| instant(at.min(now))),
                        by_hand,
                        plays: count,
                    };
                    (title, change)
                }
                Some(LinkChange::Unwatched(LinkUnwatched { title })) => {
                    (title, WatchChange::Unwatched)
                }
                Some(LinkChange::Progress(LinkProgress { title, position })) => {
                    at_position = position.filter(|it| it.position_ms > 0);
                    (title, WatchChange::Progress(None))
                }
                // This version does not know it.
                None => continue,
            };
            let mut target = titles.find(&title).await?;
            if let (Some(theirs), Some(title)) = (at_position, target) {
                let position = self.positions.place(user, title, theirs).await?;
                change = WatchChange::Progress(position);
                target = target.filter(|_| position.is_some());
            }
            changes.push(ReceivedChange {
                event_id,
                target,
                at: instant(at),
                change,
            });
        }
        if self.store.receive(link, changes).await? {
            Ok(())
        } else {
            Err(LinkUnusable::Ended)
        }
    }

    /// Send what waits, now and every few seconds, and ask for the titles that
    /// are new each minute.
    pub async fn run(&self) {
        let mut asked: Option<Instant> = None;
        loop {
            let now = self.clock.monotonic();
            let ask = asked.is_none_or(|at| now.saturating_duration_since(at) >= ASK_INTERVAL);
            if ask {
                asked = Some(now);
            }
            if let Err(error) = self.pass(ask).await {
                tracing::warn!(%error, "could not read or store what is synced with Stacks");
            }
            self.clock.sleep(SEND_INTERVAL).await;
        }
    }

    /// Serve every link that is due until nothing is left to do for it, one
    /// request at a time in turn.
    async fn pass(&self, ask: bool) -> Result<(), DbErr> {
        let now = self.clock.monotonic();
        let mut links = self.store.links().await?;
        {
            let mut failing = self.failing();
            failing.retain(|link, _| links.contains(link));
            links.retain(|link| failing.get(link).is_none_or(|it| it.retry_at <= now));
        }
        while !links.is_empty() {
            let mut left = Vec::new();
            for link in links {
                match self.serve(link, ask).await {
                    Ok(more) => {
                        if more {
                            self.failing().remove(&link);
                            left.push(link);
                        }
                    }
                    Err(Failure::Db(error)) => return Err(error),
                    Err(Failure::Stacks(ClientError::LinkEnded)) => {
                        self.accounts.ended_by_stacks(link).await?;
                    }
                    Err(Failure::Stacks(error)) => {
                        self.failed(link, &error);
                        if is_unanswered(&error) {
                            // Nor will it answer for the others.
                            return Ok(());
                        }
                    }
                }
            }
            links = left;
        }
        Ok(())
    }

    fn failing(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Failing>> {
        self.failing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn failed(&self, link: Uuid, error: &ClientError) {
        let mut failing = self.failing();
        let times = failing.get(&link).map_or(0, |it| it.times);
        let wait = FIRST_RETRY
            .saturating_mul(2_u32.saturating_pow(times))
            .min(LONGEST_RETRY);
        let retry_at = self.clock.monotonic() + wait;
        let times = times.saturating_add(1);
        failing.insert(link, Failing { times, retry_at });
        tracing::warn!(%link, times, retry_in = ?wait, %error, "watched titles wait for Stacks");
    }

    /// Make the next request for `link`, if there is one to make. Returns
    /// whether there may be another.
    async fn serve(&self, link: Uuid, ask: bool) -> Result<bool, Failure> {
        let waiting = self.store.waiting(link, self.clock.now(), BATCH).await?;
        let titles = if waiting.is_empty() && ask {
            self.store.titles_to_ask(link, BATCH).await?
        } else {
            Vec::new()
        };
        if waiting.is_empty() && titles.is_empty() {
            return Ok(false);
        }
        let user = match self.accounts.usable(link).await {
            Ok(link) => link.user_id,
            Err(LinkUnusable::Db(error)) => return Err(error.into()),
            // What a disabled user did waits until they are enabled.
            Err(LinkUnusable::Ended | LinkUnusable::Suspended | LinkUnusable::Pending) => {
                return Ok(false);
            }
        };
        if waiting.is_empty() {
            self.ask(link, user, titles).await
        } else {
            self.deliver(link, waiting).await?;
            Ok(true)
        }
    }

    async fn deliver(&self, link: Uuid, waiting: Vec<WaitingChange>) -> Result<(), Failure> {
        let mut titles = self.titles();
        let (mut events, mut unnamed, mut untold) = (Vec::new(), Vec::new(), Vec::new());
        for waiting in &waiting {
            let Some(title) = titles.name(waiting.target).await? else {
                unnamed.push(waiting.id);
                continue;
            };
            match self.change(waiting, title).await? {
                Some(change) => {
                    events.push(LinkEvent::new(waiting.id, timestamp(waiting.at), change));
                }
                None => untold.push(waiting.id),
            }
        }
        self.store.postpone(&unnamed).await?;
        self.store.forget_waiting(&untold).await?;
        if events.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = events.iter().map(|event| event.id).collect();
        let batch = LinkEventBatch { link, events };
        match self.peer.deliver(&batch).await {
            Ok(()) => return Ok(self.store.forget_waiting(&ids).await?),
            Err(error) if is_invalid(&error) => {}
            Err(error) => return Err(Failure::Stacks(error)),
        }
        // Each again on its own, to find the one that is refused.
        for event in batch.events {
            let id = event.id;
            let events = vec![event];
            match self.peer.deliver(&LinkEventBatch { link, events }).await {
                Ok(()) => {}
                Err(error) if is_invalid(&error) => {
                    tracing::error!(%link, event = %id, %error,
                        "dropped a change that Stacks refuses");
                }
                Err(error) => return Err(Failure::Stacks(error)),
            }
            self.store.forget_waiting(&[id]).await?;
        }
        Ok(())
    }

    /// What to tell Stacks of a change, or `None` for a position that is not
    /// known well enough.
    async fn change(
        &self,
        waiting: &WaitingChange,
        title: LinkTitle,
    ) -> Result<Option<LinkChange>, DbErr> {
        Ok(Some(match waiting.change {
            WatchChange::Play {
                watched_at,
                by_hand,
                plays,
            } => LinkChange::Play(LinkPlay {
                title,
                watched_at: watched_at.map(timestamp),
                by_hand,
                count: plays,
            }),
            WatchChange::Unwatched => LinkChange::Unwatched(LinkUnwatched { title }),
            WatchChange::Progress(position) => {
                let position = match position {
                    None => None,
                    Some(ours) => match self.positions.whole(waiting.target, ours).await? {
                        None => return Ok(None),
                        told => told,
                    },
                };
                LinkChange::Progress(LinkProgress { title, position })
            }
        }))
    }

    /// Ask Stacks for the state of titles, and merge it.
    async fn ask(&self, link: Uuid, user: Uuid, asked: Vec<TitleToAsk>) -> Result<bool, Failure> {
        let mut names = self.titles();
        let (mut titles, mut named) = (Vec::new(), Vec::new());
        for title in asked {
            // One without a name lost its ids since it was read.
            if let Some(name) = names.name(title.target).await? {
                titles.push(title);
                named.push(name);
            }
        }
        if titles.is_empty() {
            return Ok(false);
        }
        let query = WatchStateQuery {
            link,
            titles: named,
        };
        match self.peer.watch_states(&query).await {
            Ok(states) => {
                self.settle(link, user, titles, &states).await?;
                return Ok(true);
            }
            Err(error) if is_invalid(&error) => {}
            Err(error) => return Err(Failure::Stacks(error)),
        }
        for (title, name) in titles.into_iter().zip(query.titles) {
            let titles = vec![name];
            let states = match self
                .peer
                .watch_states(&WatchStateQuery { link, titles })
                .await
            {
                Ok(states) => states,
                Err(error) if is_invalid(&error) => {
                    tracing::error!(%link, title = ?title.target, %error,
                        "Stacks refuses to be asked for a title");
                    WatchStates { states: Vec::new() }
                }
                Err(error) => return Err(Failure::Stacks(error)),
            };
            self.settle(link, user, vec![title], &states).await?;
        }
        Ok(true)
    }

    async fn settle(
        &self,
        link: Uuid,
        user: Uuid,
        asked: Vec<TitleToAsk>,
        states: &WatchStates,
    ) -> Result<(), DbErr> {
        let arrived = self.clock.now();
        let now = timestamp(arrived);
        let by_index: HashMap<u32, &WatchState> = states
            .states
            .iter()
            .map(|state| (state.index, state))
            .collect();
        let mut answers = Vec::with_capacity(asked.len());
        for (index, asked) in (0..).zip(asked) {
            let state = by_index.get(&index);
            let position = match state {
                Some(state) => self.position_of(user, asked.target, state, now).await?,
                None => None,
            };
            answers.push(TitleAnswer {
                asked,
                state: state.and_then(|state| state_of(state, now)),
                position,
            });
        }
        self.store.settle(link, arrived, answers).await
    }

    /// The position in Stacks' answer, as [`TitleAnswer::position`] has it.
    async fn position_of(
        &self,
        user: Uuid,
        target: WatchTarget,
        state: &WatchState,
        now: Timestamp,
    ) -> Result<Option<(DateTime<Utc>, Option<WatchPosition>)>, DbErr> {
        let Some(changed_at) = state.position_changed_at else {
            return Ok(None);
        };
        let at = instant(changed_at.min(now));
        let Some(theirs) = state.position.filter(|it| it.position_ms > 0) else {
            return Ok(Some((at, None)));
        };
        let position = self.positions.place(user, target, theirs).await?;
        Ok(position.map(|position| (at, Some(position))))
    }
}
