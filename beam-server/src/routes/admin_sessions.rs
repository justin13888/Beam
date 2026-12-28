//! What an administrator sees and ends of other people's sessions: the streams
//! running now, and a user's sessions as a whole (issue #692).
//!
//! Also the rule for the changes that do the most harm in the wrong hands,
//! [`require_recent_sign_in`]. The admin operations that change a library's
//! existence, a user's access or another's sessions call it; the rest, reading
//! included, do not.

use std::collections::HashMap;

use kynos::prelude::*;
use kynos::response::status::NoContent;
use uuid::Uuid;

use crate::models::streams::{
    AdminStream, AdminStreamConnection, AdminStreamKind, AdminStreamVersion,
};
use crate::models::{AdminProblemConnection, PageInfo, time};
use crate::routes::admin::{UserPath, record_change};
use crate::routes::api_error::{
    AdminUserError, ERROR_BASE, INTERNAL_DETAIL, InternalError, LibraryDeleteError, ServerFault,
    UserAccessUpdateError,
};
use crate::routes::session_auth::{AdminAuth, SessionCaller};
use crate::routes::tags::Admin;
use crate::services::admin_users::AdminUsersError;
use crate::services::problems;
use crate::services::stream_registry::{LiveStream, StreamKey, StreamKind, Viewer};
use crate::state::AppState;

/// How long after signing in an administrator may make the changes
/// [`require_recent_sign_in`] guards.
pub const RECENT_SIGN_IN_SECS: i64 = 15 * 60;

/// The `detail` of the 403 [`SignInTooOld`] becomes.
const SIGN_IN_AGAIN: &str =
    "This change needs a sign-in within the last 15 minutes. Sign in again, then repeat it.";

/// The caller's session is older than [`RECENT_SIGN_IN_SECS`].
#[derive(Debug)]
pub struct SignInTooOld;

/// Refuses a session signed in too long ago.
///
/// A session cookie lasts weeks, so one taken from an administrator's browser
/// would otherwise be enough to delete a library. Whoever took it cannot sign
/// in again: that happens at the identity provider. What the provider asks for
/// then is its own policy, and one that remembers the browser may ask nothing.
pub fn require_recent_sign_in(state: &AppState, auth: &AdminAuth) -> Result<(), SignInTooOld> {
    let now = state.services.session_store.now().timestamp();
    if now.saturating_sub(auth.session().signed_in_at) > RECENT_SIGN_IN_SECS {
        Err(SignInTooOld)
    } else {
        Ok(())
    }
}

macro_rules! refused_as {
    ($($error:ty),+ $(,)?) => {
        $(
            impl From<SignInTooOld> for $error {
                fn from(SignInTooOld: SignInTooOld) -> Self {
                    Self::RecentSignInRequired(SIGN_IN_AGAIN.to_owned())
                }
            }
        )+
    };
}

refused_as!(
    LibraryDeleteError,
    AdminUserError,
    UserAccessUpdateError,
    UserSessionsRevokeError,
);

/// `DELETE /v1/admin/users/{id}/sessions`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum UserSessionsRevokeError {
    #[error("{0}")]
    #[problem(status = 403, title = "Recent sign-in required")]
    RecentSignInRequired(String),

    #[error("{0}")]
    #[problem(status = 404, title = "User not found")]
    UserNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<AdminUsersError> for UserSessionsRevokeError {
    fn from(err: AdminUsersError) -> Self {
        match err {
            AdminUsersError::UserNotFound(_) => Self::UserNotFound(err.to_string()),
            AdminUsersError::Internal(cause) => Self::Internal(ServerFault::new(cause)),
            // Unreachable: ending sessions changes no account.
            AdminUsersError::CannotDisableSelf | AdminUsersError::InvalidAccess(_) => {
                Self::Internal(ServerFault::new(err))
            }
        }
    }
}

/// `DELETE /v1/admin/streams/{id}`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum StreamStopError {
    /// It ended by itself, or never was.
    #[error("{0}")]
    #[problem(status = 404, title = "Stream not found")]
    StreamNotFound(String),
}

/// What `/v1/admin/streams/{id}` captures.
#[derive(Debug, Schema, PathParams)]
pub struct StreamPath {
    /// Stream id, from `GET /v1/admin/streams`.
    pub id: Uuid,
}

/// Sign a user out everywhere: every session they have, and every stream
/// running on one.
///
/// They may sign in again; to keep somebody out, disable the account. Needs a
/// sign-in within the last 15 minutes.
#[kynos::delete(
    "/admin/users/{id}/sessions",
    tag = Admin,
    operation_id = "revokeAdminUserSessions"
)]
pub async fn revoke_admin_user_sessions(
    auth: AdminAuth,
    Path(path): Path<UserPath>,
    Inject(state): Inject<AppState>,
) -> Result<NoContent, UserSessionsRevokeError> {
    require_recent_sign_in(&state, &auth)?;
    let revoked_sessions = state
        .services
        .admin_users()
        .revoke_sessions(path.id)
        .await?;
    record_change(
        &state,
        &auth,
        format!("Signed account {} out everywhere", path.id),
        serde_json::json!({
            "target_user_id": path.id,
            "revoked_sessions": revoked_sessions,
        }),
    )
    .await;
    Ok(NoContent)
}

/// Everything about this server that is insecure or broken now, the most
/// severe first.
///
/// Worked out on each request, so a problem is listed only while it is there.
/// Each says what is wrong and links to how to fix it. It holds no secret,
/// path or address.
#[kynos::get("/admin/problems", tag = Admin, operation_id = "listAdminProblems")]
pub async fn list_admin_problems(
    _auth: AdminAuth,
    Inject(state): Inject<AppState>,
) -> Result<Json<AdminProblemConnection>, InternalError> {
    let items = problems::current(&state)
        .await
        .map_err(|e| InternalError::Internal(ServerFault::new(e)))?;
    Ok(Json(AdminProblemConnection {
        items,
        page_info: PageInfo::complete(),
    }))
}

/// The streams and downloads running now, the longest-running first.
///
/// Kept in memory only: nothing is recorded, and a stream leaves the list
/// within half a minute of ending. It never says what is being watched.
#[kynos::get("/admin/streams", tag = Admin, operation_id = "listAdminStreams")]
pub async fn list_admin_streams(
    _auth: AdminAuth,
    Inject(state): Inject<AppState>,
) -> Result<Json<AdminStreamConnection>, InternalError> {
    let internal = |e: sea_orm::DbErr| InternalError::Internal(ServerFault::new(e));
    let mut names: HashMap<Uuid, Option<String>> = HashMap::new();
    let mut items = Vec::new();
    for LiveStream {
        id,
        key: StreamKey { file_id, kind, .. },
        viewer: Viewer {
            user_id,
            device,
            address,
        },
        started_at,
    } in state.live.streams.list()
    {
        let user_name = match names.get(&user_id) {
            Some(name) => name.clone(),
            None => {
                let user = state.services.user_repo.find_by_id(user_id).await;
                let name = user.map_err(internal)?.map(|user| user.display_name);
                names.entry(user_id).or_insert(name).clone()
            }
        };
        let file = state.services.playback_telemetry.resolve(file_id).await;
        items.push(AdminStream {
            id,
            user_id,
            user_name,
            device,
            address,
            kind: match kind {
                StreamKind::Playback => AdminStreamKind::Playback,
                StreamKind::Download => AdminStreamKind::Download,
            },
            version: file.map_err(internal)?.map(|file| AdminStreamVersion {
                height_class: file.height_class.into(),
                container: file.container,
            }),
            started_at: time::timestamp(started_at),
        });
    }
    Ok(Json(AdminStreamConnection {
        items,
        page_info: PageInfo::complete(),
    }))
}

/// Stop a stream, and refuse that session the same file for ten minutes.
///
/// The refusal is what makes it stop: a player asks again the moment its
/// response breaks off. The user stays signed in and may play anything else.
#[kynos::delete("/admin/streams/{id}", tag = Admin, operation_id = "stopAdminStream")]
pub async fn stop_admin_stream(
    auth: AdminAuth,
    Path(path): Path<StreamPath>,
    Inject(state): Inject<AppState>,
) -> Result<NoContent, StreamStopError> {
    let Some(LiveStream { viewer, .. }) = state.live.streams.stop(path.id) else {
        return Err(StreamStopError::StreamNotFound(format!(
            "stream {} is not running",
            path.id
        )));
    };
    // Not which file: the log is an administrator's to read too.
    record_change(
        &state,
        &auth,
        format!("Stopped a stream of account {}", viewer.user_id),
        serde_json::json!({
            "target_user_id": viewer.user_id,
            "device": viewer.device,
        }),
    )
    .await;
    Ok(NoContent)
}

#[cfg(test)]
#[path = "admin_sessions_tests.rs"]
mod admin_sessions_tests;
