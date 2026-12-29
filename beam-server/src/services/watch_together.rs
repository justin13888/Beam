//! The rooms people watch together in (ADR-0028).
//!
//! In memory and nothing more: a restart forgets them. A room is a position,
//! who shares it, and two choices of its host. What moves with time -- somebody
//! gone too long, a stall the others have waited out -- is settled whenever the
//! rooms are next read, so nothing runs in the background.
//!
//! Who may see a room's title is the caller's to check, before anything here
//! is asked: see [`WatchTogether::title`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use beam_domain::models::watch_state::TitleRef;
use beam_domain::services::Clock;
use tokio::sync::watch;
use uuid::Uuid;

use crate::models::{
    JoinedWatchRoom, WatchControls, WatchParticipant, WatchPlaybackRequest, WatchRoom,
    WatchRoomSettings, WatchStallPolicy,
};

/// How long somebody whose event stream is closed keeps their place: long
/// enough to reload a page or change networks.
pub const LINGER: Duration = Duration::from_secs(30);

/// The longest the others wait for one stall.
pub const STALL_LIMIT: Duration = Duration::from_secs(30);

/// How many rooms one user can have made that are still there.
pub const MAX_ROOMS_PER_USER: usize = 4;

/// How many a room holds. Everyone is told of every change, so what a change
/// costs grows with this.
pub const MAX_PARTICIPANTS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WatchTogetherError {
    /// The room does not exist, or the caller is not in it.
    #[error("no such watch room")]
    NotFound,
    #[error("only the host of this watch room can do that")]
    NotHost,
    #[error("a watch room holds at most {MAX_PARTICIPANTS} people")]
    Full,
    #[error("you already have {MAX_ROOMS_PER_USER} watch rooms open")]
    TooManyRooms,
}

/// What a room plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomTitle {
    /// The movie or episode.
    pub title_id: Uuid,
    /// The movie or show it is of: what access is decided by.
    pub media: TitleRef,
}

impl RoomTitle {
    fn media_id(self) -> Uuid {
        match self.media {
            TitleRef::Movie(id) | TitleRef::Show(id) => id,
        }
    }
}

/// Somebody joining.
#[derive(Debug, Clone)]
pub struct Joiner {
    pub user_id: Uuid,
    pub name: String,
}

#[derive(Debug)]
struct Participant {
    id: Uuid,
    user_id: Uuid,
    name: String,
    /// How many event streams they hold open: two for a duplicated tab.
    open: usize,
    /// When the last of them closed, or when they joined.
    last_open: Instant,
    stalled_since: Option<Instant>,
}

impl Participant {
    fn is_gone(&self, now: Instant) -> bool {
        self.open == 0 && now.saturating_duration_since(self.last_open) >= LINGER
    }

    /// Whether the others are to wait for them.
    fn holds(&self, now: Instant) -> bool {
        self.open > 0
            && self
                .stalled_since
                .is_some_and(|since| now.saturating_duration_since(since) < STALL_LIMIT)
    }
}

#[derive(Debug)]
struct Room {
    title: RoomTitle,
    created_by: Uuid,
    /// The user who chooses the settings.
    host: Uuid,
    settings: WatchRoomSettings,
    is_playing: bool,
    is_waiting: bool,
    position_secs: f64,
    /// When the film was at `position_secs`.
    as_of: Instant,
    /// Where the room's own clock starts.
    opened: Instant,
    /// Longest there first.
    participants: Vec<Participant>,
    /// Holds the revision, and wakes every open stream when it rises. Dropped
    /// with the room, which ends them.
    revision: watch::Sender<u64>,
}

impl Room {
    fn position_at(&self, now: Instant) -> f64 {
        if self.is_playing && !self.is_waiting {
            self.position_secs + now.saturating_duration_since(self.as_of).as_secs_f64()
        } else {
            self.position_secs
        }
    }

    /// Fixes the film where it is now, before what moves it changes.
    fn pin(&mut self, now: Instant) {
        self.position_secs = self.position_at(now);
        self.as_of = now;
    }

    /// Brings the room up to `now`. Whether anything about it changed.
    fn settle(&mut self, now: Instant) -> bool {
        let before = self.participants.len();
        self.participants
            .retain(|participant| !participant.is_gone(now));
        let mut changed = self.participants.len() != before;

        let host = self.host;
        if !self.participants.iter().any(|p| p.user_id == host) {
            // Somebody who is there over somebody who may not come back.
            let next = self
                .participants
                .iter()
                .find(|participant| participant.open > 0)
                .or(self.participants.first());
            if let Some(next) = next {
                self.host = next.user_id;
                changed = true;
            }
        }

        let is_waiting = self.is_playing
            && self.settings.on_stall == WatchStallPolicy::Wait
            && self.participants.iter().any(|p| p.holds(now));
        if is_waiting != self.is_waiting {
            self.pin(now);
            self.is_waiting = is_waiting;
            changed = true;
        }
        changed
    }

    /// Settles the room and tells everyone, after a change made at `now`.
    fn changed(&mut self, now: Instant) {
        self.settle(now);
        self.revision.send_modify(|revision| *revision += 1);
    }

    fn participant(&mut self, id: Uuid, user_id: Uuid) -> Option<&mut Participant> {
        self.participants
            .iter_mut()
            .find(|participant| participant.id == id && participant.user_id == user_id)
    }

    /// `Ok` when `user_id` is in the room, whichever participant they are.
    fn admits(&self, user_id: Uuid) -> Result<(), WatchTogetherError> {
        self.participants
            .iter()
            .any(|participant| participant.user_id == user_id)
            .then_some(())
            .ok_or(WatchTogetherError::NotFound)
    }

    fn view(&self, id: Uuid, now: Instant) -> WatchRoom {
        let since_opened = |at: Instant| {
            u64::try_from(at.saturating_duration_since(self.opened).as_millis()).unwrap_or(u64::MAX)
        };
        WatchRoom {
            id,
            title_id: self.title.title_id,
            media_id: self.title.media_id(),
            revision: *self.revision.borrow(),
            settings: self.settings,
            is_playing: self.is_playing,
            is_waiting: self.is_waiting,
            position_secs: self.position_secs,
            as_of_ms: since_opened(self.as_of),
            clock_ms: since_opened(now),
            participants: self
                .participants
                .iter()
                .map(|participant| WatchParticipant {
                    id: participant.id,
                    name: participant.name.clone(),
                    is_host: participant.user_id == self.host,
                    is_connected: participant.open > 0,
                    is_stalled: participant.stalled_since.is_some(),
                })
                .collect(),
        }
    }
}

/// See the module documentation.
#[derive(Debug)]
pub struct WatchTogether {
    clock: Arc<dyn Clock>,
    rooms: Mutex<HashMap<Uuid, Room>>,
}

impl WatchTogether {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            rooms: Mutex::default(),
        }
    }

    /// The rooms as of the returned moment, without those nobody is in.
    fn current(&self) -> (MutexGuard<'_, HashMap<Uuid, Room>>, Instant) {
        let mut rooms = self.rooms.lock().unwrap_or_else(PoisonError::into_inner);
        // Read under the lock, so that no room is ever taken back in time.
        let now = self.clock.monotonic();
        rooms.retain(|_, room| {
            if room.settle(now) {
                room.revision.send_modify(|revision| *revision += 1);
            }
            !room.participants.is_empty()
        });
        (rooms, now)
    }

    /// What the room plays, for its access to be checked. `None` when there is
    /// no such room.
    pub fn title(&self, id: Uuid) -> Option<RoomTitle> {
        self.current().0.get(&id).map(|room| room.title)
    }

    /// Makes a room with `host` in it, paused at `position_secs`.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::TooManyRooms`].
    pub fn create(
        &self,
        host: Joiner,
        title: RoomTitle,
        position_secs: f64,
    ) -> Result<JoinedWatchRoom, WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let user_id = host.user_id;
        if rooms.values().filter(|r| r.created_by == user_id).count() >= MAX_ROOMS_PER_USER {
            return Err(WatchTogetherError::TooManyRooms);
        }
        let id = Uuid::new_v4();
        let participant = arrival(host, now);
        let participant_id = participant.id;
        let room = Room {
            title,
            created_by: user_id,
            host: user_id,
            settings: WatchRoomSettings::default(),
            is_playing: false,
            is_waiting: false,
            position_secs,
            as_of: now,
            opened: now,
            participants: vec![participant],
            revision: watch::Sender::new(1),
        };
        let view = room.view(id, now);
        rooms.insert(id, room);
        Ok(JoinedWatchRoom {
            participant_id,
            room: view,
        })
    }

    /// Puts `joiner` in the room, in the place `returning` names where that is
    /// still theirs.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`] and [`WatchTogetherError::Full`].
    pub fn join(
        &self,
        id: Uuid,
        joiner: Joiner,
        returning: Option<Uuid>,
    ) -> Result<JoinedWatchRoom, WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        let returned = returning.and_then(|place| room.participant(place, joiner.user_id));
        let participant_id = if let Some(participant) = returned {
            participant.last_open = now;
            participant.id
        } else {
            if room.participants.len() >= MAX_PARTICIPANTS {
                return Err(WatchTogetherError::Full);
            }
            let participant = arrival(joiner, now);
            let participant_id = participant.id;
            room.participants.push(participant);
            room.changed(now);
            participant_id
        };
        Ok(JoinedWatchRoom {
            participant_id,
            room: room.view(id, now),
        })
    }

    /// Follows the room as `participant_id`, who is connected until the
    /// returned handle is dropped.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`].
    pub fn follow(
        self: &Arc<Self>,
        id: Uuid,
        participant_id: Uuid,
        user_id: Uuid,
    ) -> Result<RoomFollower, WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        let participant = room
            .participant(participant_id, user_id)
            .ok_or(WatchTogetherError::NotFound)?;
        participant.open += 1;
        if participant.open == 1 {
            room.changed(now);
        }
        Ok(RoomFollower {
            rooms: self.clone(),
            id,
            participant_id,
            user_id,
            revision: room.revision.subscribe(),
        })
    }

    /// Says whether the participant's film has stopped to load.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`].
    pub fn set_stalled(
        &self,
        id: Uuid,
        participant_id: Uuid,
        user_id: Uuid,
        is_stalled: bool,
    ) -> Result<WatchRoom, WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        let participant = room
            .participant(participant_id, user_id)
            .ok_or(WatchTogetherError::NotFound)?;
        if participant.stalled_since.is_some() != is_stalled {
            participant.stalled_since = is_stalled.then_some(now);
            room.changed(now);
        }
        Ok(room.view(id, now))
    }

    /// Plays, pauses or moves the film for everyone.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`], and [`WatchTogetherError::NotHost`]
    /// where the host kept that to themselves.
    pub fn set_playback(
        &self,
        id: Uuid,
        user_id: Uuid,
        playback: WatchPlaybackRequest,
    ) -> Result<WatchRoom, WatchTogetherError> {
        let WatchPlaybackRequest {
            is_playing,
            position_secs,
        } = playback;
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        room.admits(user_id)?;
        if room.settings.controls == WatchControls::Host && room.host != user_id {
            return Err(WatchTogetherError::NotHost);
        }
        room.is_playing = is_playing;
        room.position_secs = position_secs;
        room.as_of = now;
        room.changed(now);
        Ok(room.view(id, now))
    }

    /// Replaces the room's settings.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`] and [`WatchTogetherError::NotHost`].
    pub fn set_settings(
        &self,
        id: Uuid,
        user_id: Uuid,
        settings: WatchRoomSettings,
    ) -> Result<WatchRoom, WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        room.admits(user_id)?;
        if room.host != user_id {
            return Err(WatchTogetherError::NotHost);
        }
        if room.settings != settings {
            room.settings = settings;
            room.changed(now);
        }
        Ok(room.view(id, now))
    }

    /// Takes the participant out of the room.
    ///
    /// # Errors
    ///
    /// [`WatchTogetherError::NotFound`].
    pub fn leave(
        &self,
        id: Uuid,
        participant_id: Uuid,
        user_id: Uuid,
    ) -> Result<(), WatchTogetherError> {
        let (mut rooms, now) = self.current();
        let room = rooms.get_mut(&id).ok_or(WatchTogetherError::NotFound)?;
        room.participant(participant_id, user_id)
            .ok_or(WatchTogetherError::NotFound)?;
        room.participants.retain(|p| p.id != participant_id);
        self.after_departure(&mut rooms, id, now);
        Ok(())
    }

    /// Takes a user out of the room, whichever participants they are: they may
    /// no longer see what it plays.
    pub fn remove_user(&self, id: Uuid, user_id: Uuid) {
        let (mut rooms, now) = self.current();
        let Some(room) = rooms.get_mut(&id) else {
            return;
        };
        let before = room.participants.len();
        room.participants.retain(|p| p.user_id != user_id);
        if room.participants.len() != before {
            self.after_departure(&mut rooms, id, now);
        }
    }

    fn after_departure(&self, rooms: &mut HashMap<Uuid, Room>, id: Uuid, now: Instant) {
        if let Some(room) = rooms.get_mut(&id) {
            if room.participants.is_empty() {
                rooms.remove(&id);
            } else {
                room.changed(now);
            }
        }
    }

    /// One of the participant's event streams closed.
    fn unfollowed(&self, id: Uuid, participant_id: Uuid, user_id: Uuid) {
        let (mut rooms, now) = self.current();
        let Some(room) = rooms.get_mut(&id) else {
            return;
        };
        let Some(participant) = room.participant(participant_id, user_id) else {
            return;
        };
        participant.open -= 1;
        if participant.open == 0 {
            participant.last_open = now;
            // Whoever comes back says again whether they are loading.
            participant.stalled_since = None;
            room.changed(now);
        }
    }
}

fn arrival(Joiner { user_id, name }: Joiner, now: Instant) -> Participant {
    Participant {
        id: Uuid::new_v4(),
        user_id,
        name,
        open: 0,
        last_open: now,
        stalled_since: None,
    }
}

/// One open event stream of a participant.
#[derive(Debug)]
pub struct RoomFollower {
    rooms: Arc<WatchTogether>,
    id: Uuid,
    participant_id: Uuid,
    user_id: Uuid,
    revision: watch::Receiver<u64>,
}

impl RoomFollower {
    /// The room now, or `None` once it is gone or the participant is not in it.
    pub fn room(&mut self) -> Option<WatchRoom> {
        let (mut rooms, now) = self.rooms.current();
        let room = rooms.get_mut(&self.id)?;
        room.participant(self.participant_id, self.user_id)?;
        self.revision.mark_unchanged();
        Some(room.view(self.id, now))
    }

    /// Resolves once the room has changed since [`Self::room`], or is gone.
    pub async fn changed(&mut self) {
        // An error is the room's end, which the next `room` reports.
        let _ = self.revision.changed().await;
    }
}

impl Drop for RoomFollower {
    fn drop(&mut self) {
        self.rooms
            .unfollowed(self.id, self.participant_id, self.user_id);
    }
}

#[cfg(test)]
#[path = "watch_together_tests.rs"]
mod watch_together_tests;
