//! Keeping what a user watched the same on Beam and on a linked Stacks server
//! (issue #726).
//!
//! [`SyncedTitle`] is the one statement of how a change from Stacks meets what
//! Beam holds: a play is added once, and otherwise the newest change wins.
//! Both stores of [`crate::repositories::WatchSyncRepository`] read a title
//! into one, apply the change, and write it back.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::watch_state::WatchTarget;

/// What was done to a title, on either server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchChange {
    Play {
        /// When it was watched; `None` when the user only said that it was.
        watched_at: Option<DateTime<Utc>>,
        /// The user marked it, and did not play it.
        by_hand: bool,
        /// Set for a whole history told at once, rather than one play: how
        /// often the title was watched. It adds nothing to a title that is
        /// already watched.
        plays: Option<u32>,
    },
    Unwatched,
}

/// A change made here that Stacks has yet to hear of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingChange {
    /// What Stacks knows it by, so that a repeated delivery counts once.
    pub id: Uuid,
    pub target: WatchTarget,
    pub at: DateTime<Utc>,
    pub change: WatchChange,
}

/// A change made on Stacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedChange {
    pub event_id: Uuid,
    /// `None` for a title this server does not have.
    pub target: Option<WatchTarget>,
    /// Never later than its arrival.
    pub at: DateTime<Utc>,
    pub change: WatchChange,
}

/// A title whose state Stacks is to be asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleToAsk {
    pub target: WatchTarget,
    /// The external ids it has now. Once it has others it is asked for again.
    pub named: String,
}

/// What Stacks holds of a title it knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StacksWatchState {
    /// Zero for a title that was unwatched.
    pub plays: u32,
    pub last_watched_at: Option<DateTime<Utc>>,
    pub changed_at: DateTime<Utc>,
}

/// What Stacks answered for a title it was asked for; `None` when it knows
/// nothing of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleAnswer {
    pub asked: TitleToAsk,
    pub state: Option<StacksWatchState>,
}

/// The part of a user's `watch_state` row that syncing changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncedRow {
    pub position_secs: f64,
    pub completed: bool,
    pub play_count: u32,
    pub last_played_at: DateTime<Utc>,
}

/// What Beam holds of one title of a linked user.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SyncedTitle {
    /// `None` when there is no row.
    pub row: Option<SyncedRow>,
    /// When the title was last watched or unwatched on either server, as far
    /// as this link recorded it. It outlives the row, so that an older play
    /// arriving late does not undo an unwatching.
    pub changed_at: Option<DateTime<Utc>>,
}

impl SyncedTitle {
    fn watched(&self) -> Option<&SyncedRow> {
        self.row.as_ref().filter(|row| row.completed)
    }

    /// When it became what it is. A title watched before the link has only
    /// the date it was last played.
    fn changed(&self) -> Option<DateTime<Utc>> {
        let played = || self.watched().map(|row| row.last_played_at);
        self.changed_at.or_else(played)
    }

    /// Applies a change made on Stacks at `at`. For two changes of one
    /// instant, the play wins, whichever arrives first.
    pub fn receive(&mut self, at: DateTime<Utc>, change: WatchChange) {
        let changed = self.changed();
        match change {
            WatchChange::Play {
                watched_at,
                by_hand: _,
                plays,
            } => {
                let watched = self.watched().is_some();
                if !watched && changed.is_some_and(|changed| changed > at) {
                    return;
                }
                self.changed_at = changed.max(Some(at));
                if watched && plays.is_some() {
                    return;
                }
                let played_at = watched_at.unwrap_or(at);
                let row = self.row.get_or_insert(SyncedRow {
                    position_secs: 0.0,
                    completed: false,
                    play_count: 0,
                    last_played_at: played_at,
                });
                if row.last_played_at <= at {
                    row.position_secs = 0.0;
                }
                row.completed = true;
                row.play_count = row.play_count.saturating_add(plays.unwrap_or(1).max(1));
                row.last_played_at = row.last_played_at.max(played_at);
            }
            WatchChange::Unwatched => {
                if self.watched().is_some() && changed.is_some_and(|changed| changed >= at) {
                    return;
                }
                self.changed_at = changed.max(Some(at));
                // Only a position the user reached since is kept.
                self.row = self
                    .row
                    .filter(|row| row.position_secs > 0.0 && row.last_played_at > at)
                    .map(|row| SyncedRow {
                        completed: false,
                        play_count: 0,
                        ..row
                    });
            }
        }
    }

    /// Merges what Stacks answered for the title, of a link made at
    /// `linked_at`. Returns the change Stacks is to be told of, and when it
    /// was made, if what Beam holds is newer or unknown to it.
    ///
    /// Linking merges what either side watched, so what was unwatched on
    /// Stacks before it takes nothing away here.
    #[must_use]
    pub fn settle(
        &mut self,
        theirs: Option<StacksWatchState>,
        linked_at: DateTime<Utc>,
    ) -> Option<(DateTime<Utc>, WatchChange)> {
        let changed = self.changed();
        match theirs {
            Some(StacksWatchState {
                plays,
                last_watched_at,
                changed_at,
            }) if plays > 0 => match changed {
                Some(unwatched) if self.watched().is_none() && unwatched > changed_at => {
                    Some((unwatched, WatchChange::Unwatched))
                }
                _ => {
                    let theirs = WatchChange::Play {
                        watched_at: last_watched_at,
                        by_hand: false,
                        plays: Some(plays),
                    };
                    self.receive(changed_at, theirs);
                    None
                }
            },
            Some(StacksWatchState { changed_at, .. })
                if changed_at > linked_at && changed.is_none_or(|ours| changed_at > ours) =>
            {
                self.receive(changed_at, WatchChange::Unwatched);
                None
            }
            _ => self.history(),
        }
    }

    /// Everything Beam knows of a watched title, as one change, and when the
    /// title became watched. `None` for any other title.
    #[must_use]
    pub fn history(&self) -> Option<(DateTime<Utc>, WatchChange)> {
        let row = self.watched()?;
        let whole = WatchChange::Play {
            watched_at: Some(row.last_played_at),
            by_hand: false,
            plays: Some(row.play_count.max(1)),
        };
        Some((self.changed().unwrap_or(row.last_played_at), whole))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn at(minute: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_900_000_000 + minute * 60, 0).unwrap()
    }

    const fn play() -> WatchChange {
        WatchChange::Play {
            watched_at: None,
            by_hand: true,
            plays: None,
        }
    }

    fn history(plays: u32, last: i64) -> WatchChange {
        WatchChange::Play {
            watched_at: Some(at(last)),
            by_hand: false,
            plays: Some(plays),
        }
    }

    /// A title last played at `last`, `plays` times, and stopped at
    /// `position_secs` since.
    fn title(plays: u32, last: i64, position_secs: f64) -> SyncedTitle {
        SyncedTitle {
            row: Some(SyncedRow {
                position_secs,
                completed: plays > 0,
                play_count: plays,
                last_played_at: at(last),
            }),
            changed_at: None,
        }
    }

    fn after(mut title: SyncedTitle, minute: i64, change: WatchChange) -> SyncedTitle {
        title.receive(at(minute), change);
        title
    }

    #[test]
    fn a_play_is_added_and_dated_by_when_it_was_watched() {
        let first = after(SyncedTitle::default(), 5, history(1, 3));
        assert_eq!(first.row, title(1, 3, 0.0).row);
        assert_eq!(first.changed_at, Some(at(5)));

        let late = after(title(2, 9, 0.0), 5, play());
        assert_eq!(late.row, title(3, 9, 0.0).row, "an older play still counts");
    }

    #[test]
    fn a_whole_history_adds_nothing_to_a_watched_title() {
        let watched = after(title(2, 9, 0.0), 11, history(7, 11));
        assert_eq!(watched.row, title(2, 9, 0.0).row);
        let started = after(title(0, 9, 40.0), 11, history(7, 11));
        assert_eq!(started.row, title(7, 11, 0.0).row);
    }

    #[test]
    fn a_change_clears_the_position_unless_that_is_newer() {
        assert_eq!(
            after(title(0, 5, 40.0), 6, play()).row,
            title(1, 6, 0.0).row
        );
        assert_eq!(
            after(title(0, 5, 40.0), 4, play()).row,
            title(1, 5, 40.0).row
        );
        let recorded = |minute, title| SyncedTitle {
            changed_at: Some(at(minute)),
            ..title
        };
        let rewatching = recorded(1, title(3, 5, 40.0));
        let unwatched = after(rewatching, 4, WatchChange::Unwatched);
        assert_eq!(unwatched.row, title(0, 5, 40.0).row);
        assert_eq!(after(rewatching, 6, WatchChange::Unwatched).row, None);
    }

    #[test]
    fn what_stacks_does_not_know_is_told_to_it() {
        let linked_at = at(10);
        let mut ours = title(3, 5, 0.0);
        let told = Some((at(5), history(3, 5)));
        assert_eq!(ours.settle(None, linked_at), told);
        assert_eq!(ours, title(3, 5, 0.0));
        for nothing in [SyncedTitle::default(), title(0, 5, 40.0)] {
            assert_eq!({ nothing }.settle(None, linked_at), None);
        }
    }

    #[test]
    fn the_newer_side_wins_when_stacks_answers() {
        let linked_at = at(10);
        let state = |plays, minute| {
            Some(StacksWatchState {
                plays,
                last_watched_at: (plays > 0).then(|| at(minute)),
                changed_at: at(minute),
            })
        };
        let unwatched = SyncedTitle {
            row: None,
            changed_at: Some(at(20)),
        };
        // What they watched is taken, unless it was unwatched here since.
        let mut none = SyncedTitle::default();
        assert_eq!(none.settle(state(4, 2), linked_at), None);
        assert_eq!(none.row, title(4, 2, 0.0).row);
        let told = Some((at(20), WatchChange::Unwatched));
        assert_eq!({ unwatched }.settle(state(4, 19), linked_at), told);
        let mut again = unwatched;
        assert_eq!(again.settle(state(4, 21), linked_at), None);
        assert_eq!(again.row, title(4, 21, 0.0).row);

        // What they unwatched is forgotten, unless it was watched here since.
        let mut ours = title(3, 15, 0.0);
        assert_eq!(ours.settle(state(0, 16), linked_at), None);
        assert_eq!(ours.row, None);
        let told = Some((at(15), history(3, 15)));
        assert_eq!(title(3, 15, 0.0).settle(state(0, 14), linked_at), told);
    }

    #[test]
    fn linking_takes_nothing_away_that_was_unwatched_before_it() {
        let unwatched = StacksWatchState {
            plays: 0,
            last_watched_at: None,
            changed_at: at(9),
        };
        let mut ours = title(3, 5, 0.0);
        let told = Some((at(5), history(3, 5)));
        assert_eq!(ours.settle(Some(unwatched), at(10)), told);
        assert_eq!(ours, title(3, 5, 0.0));
    }

    proptest! {
        /// Whatever order changes arrive in, the newest decides whether the
        /// title is watched.
        #[test]
        fn the_newest_change_wins_in_any_order(
            plays in proptest::collection::vec(any::<bool>(), 1..8),
            order in any::<prop::sample::Index>(),
            reversed in any::<bool>(),
        ) {
            let mut changes: Vec<(i64, bool)> = (0..).zip(plays).collect();
            let newest = changes.last().unwrap().1;
            let by = order.index(changes.len());
            changes.rotate_left(by);
            if reversed {
                changes.reverse();
            }
            let mut title = SyncedTitle::default();
            for (minute, is_play) in changes {
                let change = if is_play { play() } else { WatchChange::Unwatched };
                title.receive(at(minute), change);
            }
            prop_assert_eq!(title.watched().is_some(), newest);
        }
    }
}
