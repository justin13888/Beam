//! `/v1/me/stacks`: the caller's link with their account on the connected
//! Stacks server (issue #725).
//!
//! The browser carries the two secrets of a pairing, each in the fragment of
//! an address: the code to Stacks, and the confirmation back to the web app's
//! `/connect/stacks`. What Stacks calls meanwhile is in
//! [`crate::routes::peers`].

use std::sync::Arc;

use kynos::prelude::*;
use kynos::response::headers::WithHeaders;
use kynos::response::status::NoContent;

use crate::models::{StacksAccountStatus, StacksPairingConfirmation, StacksPairingStart};
use crate::routes::api_error::{ERROR_BASE, INTERNAL_DETAIL, InternalError, ServerFault};
use crate::routes::auth::NoStore;
use crate::routes::peers::NOT_CONNECTED;
use crate::routes::session_auth::{SessionAuth, SessionCaller};
use crate::routes::tags::Auth;
use crate::services::stacks_link::StacksLink;
use crate::services::stacks_link::accounts::ConfirmError;
use crate::state::AppState;

/// Beginning a link, and ending one.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum StacksLinkError {
    /// No Stacks server is connected, so there is nothing to link with.
    #[error("{}", NOT_CONNECTED)]
    #[problem(status = 404, title = "Link not configured")]
    LinkNotConfigured,

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/me/stacks/confirmation`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum StacksConfirmationError {
    /// No Stacks server is connected, so there is nothing to link with.
    #[error("{}", NOT_CONNECTED)]
    #[problem(status = 404, title = "Link not configured")]
    LinkNotConfigured,

    /// This session began no pairing that waits for this confirmation: it was
    /// begun in another browser, took longer than ten minutes, or is complete.
    /// One answer for all of them.
    #[error("This request to connect Stacks has expired, or was not made in this browser")]
    #[problem(status = 404, title = "Stacks pairing refused")]
    StacksPairingRefused,

    /// The Stacks server answered the confirmation with an error of its own,
    /// such as a refused signature. Nothing was linked.
    #[error("Stacks did not complete the link")]
    #[problem(status = 502, title = "Stacks did not complete the link")]
    StacksPairingFailed(#[source] ServerFault),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<ConfirmError> for StacksConfirmationError {
    fn from(error: ConfirmError) -> Self {
        match error {
            ConfirmError::Refused => Self::StacksPairingRefused,
            ConfirmError::Stacks(error) => Self::StacksPairingFailed(ServerFault::new(error)),
            ConfirmError::Db(error) => Self::Internal(ServerFault::new(error)),
        }
    }
}

/// The connected Stacks server.
fn connected(state: &AppState) -> Option<&Arc<StacksLink>> {
    state.services.stacks_link.as_ref()
}

/// The caller's link with Stacks.
#[kynos::get("/me/stacks", tag = Auth, operation_id = "getStacksAccount")]
pub async fn get_stacks_account(
    auth: SessionAuth,
    Inject(state): Inject<AppState>,
) -> Result<Json<StacksAccountStatus>, InternalError> {
    let Some(server) = connected(&state) else {
        return Ok(Json(StacksAccountStatus::unconnected()));
    };
    let linked = server.accounts().state(auth.user_id()).await;
    let linked = linked.map_err(|error| InternalError::Internal(ServerFault::new(error)))?;
    Ok(Json(StacksAccountStatus::new(server, linked)))
}

/// Begin to link the caller's account with one on Stacks.
///
/// Send the browser to `approval_url`. Once the user approved there, it comes
/// back to the web app's `/connect/stacks` with a confirmation in the
/// fragment, which `POST /v1/me/stacks/confirmation` takes from this session
/// and no other. Beginning again replaces what was begun before. A link the
/// caller has stays until the new one is made.
#[kynos::post("/me/stacks/pairing", tag = Auth, operation_id = "beginStacksPairing")]
pub async fn begin_stacks_pairing(
    auth: SessionAuth,
    Inject(state): Inject<AppState>,
) -> Result<WithHeaders<Json<StacksPairingStart>, NoStore>, StacksLinkError> {
    let server = connected(&state).ok_or(StacksLinkError::LinkNotConfigured)?;
    let approval_url = server
        .accounts()
        .begin(auth.user_id(), auth.session().id)
        .await
        .map_err(|error| StacksLinkError::Internal(ServerFault::new(error)))?;
    Ok(WithHeaders::new(
        Json(StacksPairingStart { approval_url }),
        NoStore::new(),
    ))
}

/// Complete the link this session began, with the confirmation Stacks sent the
/// browser back with.
///
/// Answers the caller's link. Its `linked_at` is `null` when Stacks could not
/// be reached: the server keeps trying, and `GET /v1/me/stacks` shows the
/// outcome.
#[kynos::post(
    "/me/stacks/confirmation",
    tag = Auth,
    operation_id = "confirmStacksPairing"
)]
pub async fn confirm_stacks_pairing(
    auth: SessionAuth,
    Inject(state): Inject<AppState>,
    Json(body): Json<StacksPairingConfirmation>,
) -> Result<Json<StacksAccountStatus>, StacksConfirmationError> {
    let server = connected(&state).ok_or(StacksConfirmationError::LinkNotConfigured)?;
    let accounts = server.accounts();
    let StacksPairingConfirmation { confirmation } = body;
    accounts
        .confirm(auth.user_id(), auth.session().id, confirmation)
        .await?;
    let linked = accounts.state(auth.user_id()).await;
    let linked =
        linked.map_err(|error| StacksConfirmationError::Internal(ServerFault::new(error)))?;
    Ok(Json(StacksAccountStatus::new(server, linked)))
}

/// End the caller's link with Stacks.
///
/// It stops here at once, in both directions. Stacks is told as soon as it can
/// be reached. Ends a pairing under way too, and succeeds when there is
/// nothing to end.
#[kynos::delete("/me/stacks/link", tag = Auth, operation_id = "endStacksLink")]
pub async fn end_stacks_link(
    auth: SessionAuth,
    Inject(state): Inject<AppState>,
) -> Result<NoContent, StacksLinkError> {
    let server = connected(&state).ok_or(StacksLinkError::LinkNotConfigured)?;
    server
        .accounts()
        .end(auth.user_id())
        .await
        .map_err(|error| StacksLinkError::Internal(ServerFault::new(error)))?;
    Ok(NoContent)
}

#[cfg(test)]
#[path = "stacks_link_tests.rs"]
mod tests;
