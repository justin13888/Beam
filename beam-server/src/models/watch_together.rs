//! Wire types of watch together (ADR-0028).

use kynos::Schema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Who may play, pause and seek for everyone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum WatchControls {
    #[default]
    Everyone,
    Host,
}

/// What the others do while somebody's film has stopped to load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum WatchStallPolicy {
    /// They wait, for at most 30 seconds.
    #[default]
    Wait,
    CarryOn,
}

/// What the host of a room chooses: the body of
/// `PUT /v1/watch-rooms/{id}/settings`, which replaces both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct WatchRoomSettings {
    pub controls: WatchControls,
    pub on_stall: WatchStallPolicy,
}

/// Body of `POST /v1/watch-rooms`. Everyone may control a new room, and it
/// waits for whoever stalls.
#[derive(Clone, Debug, Serialize, Deserialize, Schema)]
pub struct CreateWatchRoomRequest {
    /// The movie or episode to watch.
    pub title_id: Uuid,
    /// Where to start, in seconds from the start of the title: 0 when absent.
    pub position_secs: Option<f64>,
}

/// Body of `POST /v1/watch-rooms/{id}/participants`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, Schema)]
pub struct JoinWatchRoomRequest {
    /// The caller's participant id from joining before, to take the same place
    /// again. One the room no longer has is ignored.
    pub participant_id: Option<Uuid>,
}

/// Body of `PUT /v1/watch-rooms/{id}/participants/{participant_id}`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Schema)]
pub struct WatchParticipantUpdate {
    /// Whether the participant's film has stopped to load.
    pub is_stalled: bool,
}

/// Body of `PUT /v1/watch-rooms/{id}/playback`: what should be true for
/// everyone, from now.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Schema)]
pub struct WatchPlaybackRequest {
    pub is_playing: bool,
    /// Seconds from the start of the title: at least 0.
    pub position_secs: f64,
}

/// One viewer in a room.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct WatchParticipant {
    pub id: Uuid,
    /// The user's display name.
    pub name: String,
    /// Whether they choose the room's settings.
    pub is_host: bool,
    /// Whether they hold the room's event stream open. One who does not for 30
    /// seconds has left.
    pub is_connected: bool,
    /// Whether their film has stopped to load.
    pub is_stalled: bool,
}

/// A room as it is now: what every event of the room carries, whole.
///
/// While `is_playing` and not `is_waiting`, the film is at
/// `position_secs + (now - as_of_ms) / 1000`, where `now` is the room's clock.
/// `clock_ms` is what that clock said as this was sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Schema)]
pub struct WatchRoom {
    pub id: Uuid,
    /// The movie or episode being watched.
    pub title_id: Uuid,
    /// The movie or show it is of, for its detail page.
    pub media_id: Uuid,
    /// Rises with every change. Of two of the same room, the higher is newer.
    pub revision: u64,
    pub settings: WatchRoomSettings,
    /// Whether the film should be playing.
    pub is_playing: bool,
    /// Whether it is held all the same, for somebody whose film is loading.
    pub is_waiting: bool,
    /// Where the film was at `as_of_ms`, in seconds from the start of the
    /// title.
    pub position_secs: f64,
    /// When it was there, in milliseconds on the room's own clock.
    pub as_of_ms: u64,
    /// The room's clock as this was sent, in milliseconds since it was made.
    pub clock_ms: u64,
    /// Everyone in the room, longest there first.
    pub participants: Vec<WatchParticipant>,
}

/// A place in a room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Schema)]
pub struct JoinedWatchRoom {
    /// Which of the room's participants the caller is.
    pub participant_id: Uuid,
    pub room: WatchRoom,
}
