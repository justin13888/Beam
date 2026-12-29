//! `/v1/watch-rooms` -- watching a title in step with other signed-in users
//! (ADR-0028). A participant opens the room's event stream, which carries the
//! whole room at each change, and acts on it with ordinary requests.
//!
//! Every operation holds the caller to their own access policy before it asks
//! the room anything (FR-610): a room whose title it hides answers as one that
//! does not exist.

use std::convert::Infallible;
use std::time::Duration;

use async_stream::stream;
use beam_domain::models::watch_state::TitleRef;
use kynos::prelude::*;
use kynos::response::headers::WithHeaders;
use kynos::response::status::NoContent;
use kynos::response::stream::Stream;
use kynos::response::stream::sse::{Event, KeepAlive, Sse};
use kynos::server::lifecycle::Draining;
use uuid::Uuid;

use crate::models::{
    CreateWatchRoomRequest, FieldError, JoinWatchRoomRequest, JoinedWatchRoom,
    WatchParticipantUpdate, WatchPlaybackRequest, WatchRoom, WatchRoomSettings,
};
use crate::routes::access::{caller_access, media_not_found};
use crate::routes::api_error::{
    InternalError, ServerFault, WatchPlaybackError, WatchRoomCreateError, WatchRoomError,
    WatchRoomJoinError, WatchRoomSettingsError,
};
use crate::routes::session_auth::{SessionAuth, SessionCaller};
use crate::routes::tags::Playback;
use crate::services::stream_access::RECHECK_INTERVAL;
use crate::services::watch_together::{Joiner, RoomTitle, WatchTogetherError};
use crate::state::AppState;

/// How often an open stream looks at its room with nothing announced: what
/// ends by itself, such as the wait for a stall, is noticed this much late at
/// most.
const TICK: Duration = Duration::from_secs(1);

/// What `/v1/watch-rooms/{id}` and its subresources capture.
#[derive(Debug, Schema, PathParams)]
pub struct WatchRoomPath {
    /// Room id.
    pub id: Uuid,
}

/// What `/v1/watch-rooms/{id}/participants/{participant_id}` captures.
#[derive(Debug, Schema, PathParams)]
pub struct WatchParticipantPath {
    /// Room id.
    pub id: Uuid,
    /// The caller's participant id, from joining.
    pub participant_id: Uuid,
}

/// Headers the event stream needs to get through a proxy as it is sent: see
/// `admin::StreamHeaders`.
#[derive(Schema, HeaderParams)]
pub struct WatchStreamHeaders {
    #[header(rename = "Cache-Control")]
    cache_control: String,

    #[header(rename = "X-Accel-Buffering")]
    accel_buffering: String,
}

/// The detail of every `404 #watch-room-not-found`: one sentence for a room
/// that never was, one the caller is not in, and one they may not see.
fn room_not_found(id: Uuid) -> String {
    format!("watch room {id} not found")
}

/// Why the caller is refused a room.
enum Refused {
    NotFound,
    Internal(InternalError),
}

/// Checks that the caller may see what the room plays. One who no longer may
/// is taken out of it, so that nobody waits for them.
async fn admit(state: &AppState, auth: &SessionAuth, room_id: Uuid) -> Result<(), Refused> {
    let title = state
        .watch_together
        .title(room_id)
        .ok_or(Refused::NotFound)?;
    let (user_id, policy) = caller_access(state, auth)
        .await
        .map_err(Refused::Internal)?;
    let is_hidden = state
        .services
        .access
        .hides_title(&policy, title.media)
        .await
        .map_err(|err| Refused::Internal(InternalError::Internal(ServerFault::new(err))))?;
    if is_hidden {
        state.watch_together.remove_user(room_id, user_id);
        return Err(Refused::NotFound);
    }
    Ok(())
}

/// Implements the conversions into each listed error that every operation on a
/// room shares.
macro_rules! refusals {
    ($($target:ident),+ $(,)?) => {
        $(
            impl $target {
                fn refused(refused: Refused, room_id: Uuid) -> Self {
                    match refused {
                        Refused::NotFound => Self::WatchRoomNotFound(room_not_found(room_id)),
                        Refused::Internal(err) => err.into(),
                    }
                }
            }
        )+
    };
}

refusals! {
    WatchRoomError,
    WatchRoomJoinError,
    WatchRoomSettingsError,
    WatchPlaybackError,
}

impl WatchRoomError {
    fn of(err: WatchTogetherError, room_id: Uuid) -> Self {
        match err {
            WatchTogetherError::NotFound => Self::WatchRoomNotFound(room_not_found(room_id)),
            // Unreachable: a participant's own operations need no host, add
            // nobody and make no room.
            WatchTogetherError::NotHost
            | WatchTogetherError::Full
            | WatchTogetherError::TooManyRooms => Self::Internal(ServerFault::new(err)),
        }
    }
}

/// The caller, as the others in a room see them.
async fn joiner(state: &AppState, auth: &SessionAuth) -> Result<Joiner, InternalError> {
    let user_id = auth.user_id();
    let user = state
        .services
        .user_repo
        .find_by_id(user_id)
        .await
        .map_err(|err| InternalError::Internal(ServerFault::new(err)))?
        .ok_or_else(|| {
            InternalError::Internal(ServerFault::new("a session names a user that is gone"))
        })?;
    Ok(Joiner {
        user_id,
        name: user.display_name,
    })
}

/// The rules a position breaks, if any.
fn position_faults(position_secs: f64) -> Vec<FieldError> {
    if position_secs.is_finite() && position_secs >= 0.0 {
        return Vec::new();
    }
    vec![FieldError {
        pointer: "/position_secs".to_owned(),
        detail: "must be a number of seconds of at least 0".to_owned(),
    }]
}

/// Make a room for watching a movie or an episode with others, with the caller
/// in it as its host. It starts paused, at `position_secs`.
///
/// Others join it by its id. Whoever is in it needs its event stream open
/// within 30 seconds to stay, and a room nobody is in is gone. A user may have
/// four at once.
#[kynos::post("/watch-rooms", tag = Playback, operation_id = "createWatchRoom")]
pub async fn create_watch_room(
    auth: SessionAuth,
    Inject(state): Inject<AppState>,
    Json(body): Json<CreateWatchRoomRequest>,
) -> Result<Json<JoinedWatchRoom>, WatchRoomCreateError> {
    let CreateWatchRoomRequest {
        title_id,
        position_secs,
    } = body;
    let position_secs = position_secs.unwrap_or(0.0);
    let errors = position_faults(position_secs);
    if !errors.is_empty() {
        return Err(WatchRoomCreateError::ValidationFailed { errors });
    }

    let internal = |err: sea_orm::DbErr| WatchRoomCreateError::Internal(ServerFault::new(err));
    let not_found = || WatchRoomCreateError::MediaNotFound(media_not_found(title_id));
    let (_, policy) = caller_access(&state, &auth).await?;
    let access = &state.services.access;
    let media = access.title_of(title_id).await.map_err(internal)?;
    let media = media.ok_or_else(not_found)?;
    // A show or a season is not something to play.
    let is_playable = match media {
        TitleRef::Movie(_) => true,
        TitleRef::Show(_) => state
            .services
            .show_repo
            .find_episode_by_id(title_id)
            .await
            .map_err(internal)?
            .is_some(),
    };
    if !is_playable || access.hides_title(&policy, media).await.map_err(internal)? {
        return Err(not_found());
    }

    let host = joiner(&state, &auth).await?;
    let joined = state
        .watch_together
        .create(host, RoomTitle { title_id, media }, position_secs)
        .map_err(|err| match err {
            WatchTogetherError::TooManyRooms => {
                WatchRoomCreateError::TooManyWatchRooms(err.to_string())
            }
            // Unreachable: a new room has one participant, its host.
            WatchTogetherError::NotFound
            | WatchTogetherError::NotHost
            | WatchTogetherError::Full => WatchRoomCreateError::Internal(ServerFault::new(err)),
        })?;
    Ok(Json(joined))
}

/// Join a room by its id, or take the same place in it again.
///
/// The others see the caller's display name. A room whose title the caller's
/// access policy hides answers `404`, as an unknown id does.
#[kynos::post(
    "/watch-rooms/{id}/participants",
    tag = Playback,
    operation_id = "joinWatchRoom"
)]
pub async fn join_watch_room(
    auth: SessionAuth,
    Path(path): Path<WatchRoomPath>,
    Inject(state): Inject<AppState>,
    Json(body): Json<JoinWatchRoomRequest>,
) -> Result<Json<JoinedWatchRoom>, WatchRoomJoinError> {
    let WatchRoomPath { id } = path;
    let JoinWatchRoomRequest { participant_id } = body;
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchRoomJoinError::refused(refused, id))?;
    let joiner = joiner(&state, &auth).await?;
    state
        .watch_together
        .join(id, joiner, participant_id)
        .map(Json)
        .map_err(|err| match err {
            WatchTogetherError::NotFound => {
                WatchRoomJoinError::WatchRoomNotFound(room_not_found(id))
            }
            WatchTogetherError::Full => WatchRoomJoinError::WatchRoomFull(err.to_string()),
            // Unreachable: joining needs no host and makes no room.
            WatchTogetherError::NotHost | WatchTogetherError::TooManyRooms => {
                WatchRoomJoinError::Internal(ServerFault::new(err))
            }
        })
}

/// Say whether the caller's film has stopped to load, and read the room.
///
/// Sending it again with nothing changed is how a client reads the room's clock.
#[kynos::put(
    "/watch-rooms/{id}/participants/{participant_id}",
    tag = Playback,
    operation_id = "updateWatchParticipant"
)]
pub async fn update_watch_participant(
    auth: SessionAuth,
    Path(path): Path<WatchParticipantPath>,
    Inject(state): Inject<AppState>,
    Json(body): Json<WatchParticipantUpdate>,
) -> Result<Json<WatchRoom>, WatchRoomError> {
    let WatchParticipantPath { id, participant_id } = path;
    let WatchParticipantUpdate { is_stalled } = body;
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchRoomError::refused(refused, id))?;
    state
        .watch_together
        .set_stalled(id, participant_id, auth.user_id(), is_stalled)
        .map(Json)
        .map_err(|err| WatchRoomError::of(err, id))
}

/// Leave a room. When the host has left, whoever has been there longest
/// becomes the host.
#[kynos::delete(
    "/watch-rooms/{id}/participants/{participant_id}",
    tag = Playback,
    operation_id = "leaveWatchRoom"
)]
pub async fn leave_watch_room(
    auth: SessionAuth,
    Path(path): Path<WatchParticipantPath>,
    Inject(state): Inject<AppState>,
) -> Result<NoContent, WatchRoomError> {
    let WatchParticipantPath { id, participant_id } = path;
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchRoomError::refused(refused, id))?;
    state
        .watch_together
        .leave(id, participant_id, auth.user_id())
        .map(|()| NoContent)
        .map_err(|err| WatchRoomError::of(err, id))
}

/// Play, pause or seek for everyone in the room.
///
/// The body says what should be true rather than what was pressed, so it is
/// safe to send again; of two people at once, the last one decides. `409`
/// `watch-host-required` where the host kept this to themselves.
#[kynos::put(
    "/watch-rooms/{id}/playback",
    tag = Playback,
    operation_id = "setWatchPlayback"
)]
pub async fn set_watch_playback(
    auth: SessionAuth,
    Path(path): Path<WatchRoomPath>,
    Inject(state): Inject<AppState>,
    Json(body): Json<WatchPlaybackRequest>,
) -> Result<Json<WatchRoom>, WatchPlaybackError> {
    let WatchRoomPath { id } = path;
    let errors = position_faults(body.position_secs);
    if !errors.is_empty() {
        return Err(WatchPlaybackError::ValidationFailed { errors });
    }
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchPlaybackError::refused(refused, id))?;
    state
        .watch_together
        .set_playback(id, auth.user_id(), body)
        .map(Json)
        .map_err(|err| match err {
            WatchTogetherError::NotFound => {
                WatchPlaybackError::WatchRoomNotFound(room_not_found(id))
            }
            WatchTogetherError::NotHost => WatchPlaybackError::WatchHostRequired(err.to_string()),
            // Unreachable: playing adds nobody and makes no room.
            WatchTogetherError::Full | WatchTogetherError::TooManyRooms => {
                WatchPlaybackError::Internal(ServerFault::new(err))
            }
        })
}

/// Choose who controls playback, and what the others do when somebody's film
/// stops to load. For the host alone: `409` `watch-host-required` for anyone
/// else.
#[kynos::put(
    "/watch-rooms/{id}/settings",
    tag = Playback,
    operation_id = "setWatchRoomSettings"
)]
pub async fn set_watch_room_settings(
    auth: SessionAuth,
    Path(path): Path<WatchRoomPath>,
    Inject(state): Inject<AppState>,
    Json(body): Json<WatchRoomSettings>,
) -> Result<Json<WatchRoom>, WatchRoomSettingsError> {
    let WatchRoomPath { id } = path;
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchRoomSettingsError::refused(refused, id))?;
    state
        .watch_together
        .set_settings(id, auth.user_id(), body)
        .map(Json)
        .map_err(|err| match err {
            WatchTogetherError::NotFound => {
                WatchRoomSettingsError::WatchRoomNotFound(room_not_found(id))
            }
            WatchTogetherError::NotHost => {
                WatchRoomSettingsError::WatchHostRequired(err.to_string())
            }
            // Unreachable: settings add nobody and make no room.
            WatchTogetherError::Full | WatchTogetherError::TooManyRooms => {
                WatchRoomSettingsError::Internal(ServerFault::new(err))
            }
        })
}

/// The room, over Server-Sent Events: whole at once, and whole again each time
/// anything about it changes.
///
/// Holding it open is what being in the room means: a participant with none
/// for 30 seconds has left. It ends when they leave, and within five seconds of
/// their session or their access to the title ending. Nothing is replayed,
/// since every event stands alone.
#[kynos::get(
    "/watch-rooms/{id}/participants/{participant_id}/events",
    tag = Playback,
    operation_id = "streamWatchRoom"
)]
pub async fn stream_watch_room(
    auth: SessionAuth,
    Path(path): Path<WatchParticipantPath>,
    draining: Draining,
    Inject(state): Inject<AppState>,
) -> Result<
    WithHeaders<Sse<impl Stream<Item = Result<Event<WatchRoom>, Infallible>>>, WatchStreamHeaders>,
    WatchRoomError,
> {
    let WatchParticipantPath { id, participant_id } = path;
    admit(&state, &auth, id)
        .await
        .map_err(|refused| WatchRoomError::refused(refused, id))?;
    let mut follower = state
        .watch_together
        .follow(id, participant_id, auth.user_id())
        .map_err(|err| WatchRoomError::of(err, id))?;

    let events = stream! {
        let mut sent = None;
        let mut checked = state.clock().monotonic();
        while let Some(room) = follower.room() {
            if sent != Some(room.revision) {
                sent = Some(room.revision);
                yield Ok(Event::new(room));
            }
            tokio::select! {
                () = follower.changed() => {}
                () = state.clock().sleep(TICK) => {}
            }
            let now = state.clock().monotonic();
            if now.saturating_duration_since(checked) >= RECHECK_INTERVAL {
                checked = now;
                if !may_go_on(&state, &auth, id).await {
                    break;
                }
            }
        }
    };

    Ok(WithHeaders::new(
        Sse::new(events)
            .keep_alive(
                KeepAlive::new()
                    .interval(Duration::from_secs(15))
                    .comment("still connected"),
            )
            // An open stream would otherwise hold a restart until its timeout.
            .end_on_shutdown(draining),
        WatchStreamHeaders {
            cache_control: "no-cache".to_owned(),
            accel_buffering: "no".to_owned(),
        },
    ))
}

/// Whether an open stream still stands: its session is live and its user may
/// see the title. Disabling a user ends their sessions.
///
/// A check that fails ends the stream too. The client opens another as soon as
/// the database answers, and keeps its place meanwhile.
async fn may_go_on(state: &AppState, auth: &SessionAuth, room_id: Uuid) -> bool {
    let session = state
        .services
        .session_store
        .get_by_id(auth.session().id)
        .await;
    match session {
        Ok(Some(_)) => admit(state, auth, room_id).await.is_ok(),
        Ok(None) => false,
        Err(error) => {
            tracing::warn!(%error, "could not check whether a watch room's stream may go on");
            false
        }
    }
}

#[cfg(test)]
#[path = "watch_together_tests.rs"]
mod watch_together_tests;
