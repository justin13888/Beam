//! Keeping what a user watched the same on Beam and on a linked Stacks server
//! (issue #726), and where they stopped (issue #727).
//!
//! [`SyncedTitle`] is the one statement of how a change from Stacks meets what
//! Beam holds: a play is added once, and otherwise the newest change wins, for
//! whether a title is watched and, apart from that, for its position.
//! Both stores of [`crate::repositories::WatchSyncRepository`] read a title
//! into one, apply the change, and write it back.

use chrono::{DateTime, TimeDelta, Utc};
use uuid::Uuid;

use super::watch_state::WatchTarget;

/// How long a position waits to be sent, and so at least passes between two of
/// one title. Of those reported meanwhile only the last is sent.
pub const POSITION_INTERVAL: TimeDelta = TimeDelta::seconds(30);

/// How long before its position a title was finished, when only the time of the
/// position is known. Of one instant, the play would clear the position.
pub const BEFORE_POSITION: TimeDelta = TimeDelta::milliseconds(1);

/// Where a viewer stopped, in one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchPosition {
    /// `None` when the file is not known, or is gone.
    pub file_id: Option<Uuid>,
    /// Never zero: a title stopped at its start has no position.
    pub position_ms: u64,
    /// The length it was measured against.
    pub duration_ms: Option<u64>,
}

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
    /// Its resume position changed; `None` when it was cleared.
    Progress(Option<WatchPosition>),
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
    /// `None` for a title this server does not have, and for a position in no
    /// cut of it that this server has.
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

/// What Stacks answered for a title it was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleAnswer {
    pub asked: TitleToAsk,
    /// `None` when it never knew it watched or unwatched.
    pub state: Option<StacksWatchState>,
    /// When its position was last set or cleared, and what it is since. `None`
    /// when Stacks knows of no position, or of one in another cut.
    pub position: Option<(DateTime<Utc>, Option<WatchPosition>)>,
}

/// The part of a user's `watch_state` row that syncing changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncedRow {
    pub position_secs: f64,
    pub completed: bool,
    pub play_count: u32,
    /// Also when the position was reached, if there is one.
    pub last_played_at: DateTime<Utc>,
    pub duration_secs: Option<f64>,
    pub last_file_id: Option<Uuid>,
}

impl SyncedRow {
    /// Where to resume the title, if anywhere.
    fn position(&self) -> Option<WatchPosition> {
        WatchPosition::at(self.last_file_id, self.position_secs, self.duration_secs)
    }
}

impl WatchPosition {
    /// The position `position_secs` is, or `None` at the start.
    #[must_use]
    pub fn at(
        file_id: Option<Uuid>,
        position_secs: f64,
        duration_secs: Option<f64>,
    ) -> Option<Self> {
        let ms = |secs: f64| (secs * 1000.0).round() as u64;
        let position_ms = ms(position_secs);
        (position_ms > 0).then_some(Self {
            file_id,
            position_ms,
            duration_ms: duration_secs.map(ms).filter(|ms| *ms > 0),
        })
    }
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
    /// When its position was last cleared without either, as far as this link
    /// recorded it, so that an older position arriving late stays away.
    pub cleared_at: Option<DateTime<Utc>>,
}

impl SyncedTitle {
    fn watched(&self) -> Option<&SyncedRow> {
        self.row.as_ref().filter(|row| row.completed)
    }

    /// When it became what it is. A title watched before the link has only
    /// the date it was last played. If it has a position, that is when the
    /// position was reached, and it was finished before: [`BEFORE_POSITION`].
    fn changed(&self) -> Option<DateTime<Utc>> {
        let played = || {
            let row = self.watched()?;
            let since = row
                .position()
                .map_or(TimeDelta::zero(), |_| BEFORE_POSITION);
            Some(row.last_played_at - since)
        };
        self.changed_at.or_else(played)
    }

    /// When its position became what it is, `None` being one too. Each of
    /// these sets or clears it.
    fn position_changed(&self) -> Option<DateTime<Utc>> {
        let played = self.row.as_ref().map(|row| row.last_played_at);
        self.changed_at.max(self.cleared_at).max(played)
    }

    /// Applies a change made on Stacks at `at`. For two changes of one
    /// instant, the play wins, whichever arrives first, and a position loses
    /// to whatever else was done.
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
                let played_at = watched_at.unwrap_or(at);
                let row = self.row.get_or_insert(SyncedRow {
                    position_secs: 0.0,
                    completed: false,
                    play_count: 0,
                    last_played_at: played_at,
                    duration_secs: None,
                    last_file_id: None,
                });
                if row.last_played_at <= at {
                    row.position_secs = 0.0;
                }
                if watched && plays.is_some() {
                    return;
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
            WatchChange::Progress(position) => {
                if self.position_changed().is_some_and(|changed| changed >= at) {
                    return;
                }
                let Some(position) = position else {
                    self.cleared_at = Some(at);
                    self.row = self.row.filter(|row| row.completed).map(|row| SyncedRow {
                        position_secs: 0.0,
                        ..row
                    });
                    return;
                };
                let WatchPosition {
                    file_id,
                    position_ms,
                    duration_ms,
                } = position;
                let secs = |ms: u64| ms as f64 / 1000.0;
                // Until now it may have been known only from the date below.
                self.changed_at = self.changed();
                let before = self.row;
                self.row = Some(SyncedRow {
                    position_secs: secs(position_ms),
                    completed: before.is_some_and(|row| row.completed),
                    play_count: before.map_or(0, |row| row.play_count),
                    last_played_at: at,
                    duration_secs: duration_ms.map(secs),
                    last_file_id: file_id.or(before.and_then(|row| row.last_file_id)),
                });
            }
        }
    }

    /// Merges what Stacks answered for the title, of a link made at
    /// `linked_at`. Returns the changes Stacks is to be told of, and when each
    /// was made: what Beam holds that is newer or unknown to it, which may be
    /// that a position Stacks still has was cleared since.
    #[must_use]
    pub fn settle(
        &mut self,
        theirs: Option<StacksWatchState>,
        position: Option<(DateTime<Utc>, Option<WatchPosition>)>,
        linked_at: DateTime<Utc>,
    ) -> Vec<(DateTime<Utc>, WatchChange)> {
        let told = self.settle_watched(theirs, linked_at);
        if let Some((at, position)) = position {
            self.receive(at, WatchChange::Progress(position));
        }
        let ours = match position {
            None => self.progress(),
            Some((theirs, position)) => self
                .position_changed()
                .filter(|ours| *ours > theirs)
                .and_then(|ours| {
                    let outdated = position.map(|_| (ours, WatchChange::Progress(None)));
                    self.progress().or(outdated)
                }),
        };
        told.into_iter().chain(ours).collect()
    }

    /// The part of [`Self::settle`] that is about plays. Linking merges what
    /// either side watched, so what was unwatched on Stacks before it takes
    /// nothing away here.
    fn settle_watched(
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
        let at = self.changed()?;
        let whole = WatchChange::Play {
            watched_at: Some(row.last_played_at.min(at)),
            by_hand: false,
            plays: Some(row.play_count.max(1)),
        };
        Some((at, whole))
    }

    /// Where the title is to be resumed, as a change, and when that was
    /// reached. `None` for a title without a position.
    #[must_use]
    pub fn progress(&self) -> Option<(DateTime<Utc>, WatchChange)> {
        let row = self.row.as_ref()?;
        let position = row.position()?;
        Some((row.last_played_at, WatchChange::Progress(Some(position))))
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
                duration_secs: None,
                last_file_id: None,
            }),
            ..SyncedTitle::default()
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
        let rewatched = after(title(2, 9, 40.0), 11, history(7, 11));
        assert_eq!(rewatched.row, title(2, 9, 0.0).row, "finished since");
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
        assert_eq!(ours.settle_watched(None, linked_at), told);
        assert_eq!(ours, title(3, 5, 0.0));
        for nothing in [SyncedTitle::default(), title(0, 5, 40.0)] {
            assert_eq!({ nothing }.settle_watched(None, linked_at), None);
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
            changed_at: Some(at(20)),
            ..SyncedTitle::default()
        };
        // What they watched is taken, unless it was unwatched here since.
        let mut none = SyncedTitle::default();
        assert_eq!(none.settle_watched(state(4, 2), linked_at), None);
        assert_eq!(none.row, title(4, 2, 0.0).row);
        let told = Some((at(20), WatchChange::Unwatched));
        assert_eq!({ unwatched }.settle_watched(state(4, 19), linked_at), told);
        let mut again = unwatched;
        assert_eq!(again.settle_watched(state(4, 21), linked_at), None);
        assert_eq!(again.row, title(4, 21, 0.0).row);

        // What they unwatched is forgotten, unless it was watched here since.
        let mut ours = title(3, 15, 0.0);
        assert_eq!(ours.settle_watched(state(0, 16), linked_at), None);
        assert_eq!(ours.row, None);
        let told = Some((at(15), history(3, 15)));
        assert_eq!(
            title(3, 15, 0.0).settle_watched(state(0, 14), linked_at),
            told
        );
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
        assert_eq!(ours.settle_watched(Some(unwatched), at(10)), told);
        assert_eq!(ours, title(3, 5, 0.0));
    }

    fn stopped(position_ms: u64) -> WatchChange {
        WatchChange::Progress(Some(WatchPosition {
            file_id: None,
            position_ms,
            duration_ms: None,
        }))
    }

    const CLEARED: WatchChange = WatchChange::Progress(None);

    #[test]
    fn a_position_is_taken_only_when_nothing_is_newer() {
        let theirs = stopped(70_000);
        let none = SyncedTitle::default();
        assert_eq!(after(none, 6, theirs).row, title(0, 6, 70.0).row);
        for (ours, minute, expected) in [
            (title(0, 5, 40.0), 6, title(0, 6, 70.0)),
            (title(0, 5, 40.0), 5, title(0, 5, 40.0)),
            (title(0, 5, 40.0), 4, title(0, 5, 40.0)),
            // Finished: only what was watched since is a position.
            (title(2, 5, 0.0), 6, title(2, 6, 70.0)),
            (title(2, 5, 0.0), 5, title(2, 5, 0.0)),
            (title(2, 5, 0.0), 4, title(2, 5, 0.0)),
        ] {
            assert_eq!(after(ours, minute, theirs).row, expected.row, "{minute}");
        }
        let unwatched = after(title(1, 1, 0.0), 5, WatchChange::Unwatched);
        assert_eq!(after(unwatched, 4, theirs).row, None);
        assert_eq!(after(unwatched, 6, theirs).row, title(0, 6, 70.0).row);
    }

    #[test]
    fn clearing_a_position_forgets_a_title_never_finished_and_stays_cleared() {
        let gone = after(title(0, 5, 40.0), 6, CLEARED);
        assert_eq!(gone.row, None);
        assert_eq!(after(gone, 5, stopped(70_000)).row, None, "older");
        assert_eq!(
            after(gone, 7, stopped(70_000)).row,
            title(0, 7, 70.0).row,
            "newer"
        );
        let finished = after(title(2, 5, 40.0), 6, CLEARED);
        assert_eq!(finished.row, title(2, 5, 0.0).row);
        let newer = after(title(0, 5, 40.0), 4, CLEARED);
        assert_eq!(newer.row, title(0, 5, 40.0).row);
    }

    #[test]
    fn the_newer_position_wins_when_stacks_answers() {
        let linked_at = at(10);
        let theirs = |minute| {
            let WatchChange::Progress(position) = stopped(70_000) else {
                unreachable!("a position");
            };
            Some((at(minute), position))
        };
        let ours = title(0, 5, 40.0);
        let told = vec![(at(5), stopped(40_000))];
        assert_eq!({ ours }.settle(None, None, linked_at), told);
        let mut kept = ours;
        assert_eq!(kept.settle(None, theirs(4), linked_at), told);
        assert_eq!(kept, ours);
        let mut taken = ours;
        assert_eq!(taken.settle(None, theirs(6), linked_at), []);
        assert_eq!(taken.row, title(0, 6, 70.0).row);
        // One of Stacks' own is not told back to it.
        assert_eq!(taken.settle(None, theirs(6), linked_at), []);

        let rewatching = title(3, 5, 40.0);
        let told = { rewatching }.settle(None, None, linked_at);
        let [(finished, WatchChange::Play { watched_at, .. }), position] = told[..] else {
            panic!("the play and then the position: {told:?}");
        };
        assert_eq!(watched_at, Some(finished));
        assert_eq!(position, (at(5), stopped(40_000)));
        // So a server with the same rule keeps both.
        let mut there = SyncedTitle::default();
        for (at, change) in told {
            there.receive(at, change);
        }
        assert_eq!(there.row, rewatching.row);
    }

    #[test]
    fn an_older_position_on_stacks_is_told_to_be_outdated() {
        let linked_at = at(10);
        let theirs = |minute, secs: u64| {
            let WatchChange::Progress(position) = stopped(secs * 1000) else {
                unreachable!("a position");
            };
            Some((at(minute), position))
        };
        let cleared = after(title(0, 5, 40.0), 8, CLEARED);
        let told = [(at(8), CLEARED)];
        assert_eq!({ cleared }.settle(None, theirs(7, 70), linked_at), told);
        for nothing in [theirs(8, 70), Some((at(7), None)), None] {
            assert_eq!({ cleared }.settle(None, nothing, linked_at), []);
        }
        // Finished since, of which Stacks may know without the position being
        // gone there.
        let mut finished = title(2, 8, 0.0);
        let same = Some(StacksWatchState {
            plays: 2,
            last_watched_at: Some(at(8)),
            changed_at: at(8),
        });
        assert_eq!(finished.settle(same, theirs(7, 70), linked_at), told);
        assert_eq!(finished.row, title(2, 8, 0.0).row);
    }

    proptest! {
        /// Whatever order changes arrive in, the newest play or unwatching
        /// decides whether the title is watched, and the newest change of any
        /// kind where it is resumed.
        #[test]
        fn the_newest_change_wins_in_any_order(
            (in_order, arriving) in proptest::collection::vec(
                prop_oneof![
                    Just(play()),
                    Just(WatchChange::Unwatched),
                    Just(CLEARED),
                    (1..9_u64).prop_map(|secs| stopped(secs * 1000)),
                ],
                1..8,
            )
            .prop_map(|changes| (0..).zip(changes).collect::<Vec<_>>())
            .prop_flat_map(|changes| (Just(changes.clone()), Just(changes).prop_shuffle())),
        ) {
            let mut title = SyncedTitle::default();
            for (minute, change) in arriving {
                title.receive(at(minute), change);
            }
            let is_progress = |change| matches!(change, WatchChange::Progress(_));
            let watched = in_order.iter().rfind(|(_, change)| !is_progress(*change));
            let is_play = watched.is_some_and(|(_, change)| *change == play());
            prop_assert_eq!(title.watched().is_some(), is_play);
            let (_, newest) = *in_order.last().unwrap();
            let expected = match newest {
                WatchChange::Progress(position) => position,
                _ => None,
            };
            let position = title.row.and_then(|row| row.position());
            prop_assert_eq!(position, expected);
        }
    }
}
