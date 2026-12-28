//! `POST /v1/auth/backchannel-logout`: the identity provider telling Beam that
//! one of its sessions ended (issue #692).
//!
//! Anybody can reach it, so it says nothing: a good token that matched no
//! session is answered exactly as one that ended ten, and every bad one alike.
//! What happened goes to the server's log.

use std::sync::Arc;

use beam_auth::utils::backchannel_logout::{BackchannelLogoutError, end_provider_session};
use beam_auth::utils::oidc::{LogoutTokenError, OidcClient};
use beam_auth::utils::repository::UserRepository;
use beam_auth::utils::session_store::SessionStore;
use kynos::extract::body::form::Form;
use kynos::prelude::*;
use kynos::response::headers::WithHeaders;
use kynos::response::status::NoContent;

use crate::metrics::session_store_failed;
use crate::models::auth::BackchannelLogout;
use crate::routes::api_error::{ERROR_BASE, INTERNAL_DETAIL, OIDC_UNAVAILABLE_DETAIL, ServerFault};
use crate::routes::auth::NoStore;
use crate::routes::tags::Auth;
use crate::state::AppState;

/// `POST /v1/auth/backchannel-logout`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum ProviderLogoutError {
    /// Forged, expired, used already, or meant for somebody else. Which is not
    /// said.
    #[error("The logout token was refused.")]
    #[problem(status = 400, title = "Logout token refused")]
    LogoutTokenRefused,

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),

    /// Beam holds no provider keys to check the token with.
    #[error("{}", OIDC_UNAVAILABLE_DETAIL)]
    #[problem(status = 503, title = "Identity provider unavailable")]
    OidcUnavailable(#[source] ServerFault),
}

/// End the sessions an identity provider says have ended (OpenID Connect
/// Back-Channel Logout 1.0).
///
/// Called by the provider, never by a client. The form carries a logout token
/// signed by the provider, which names a session, a user, or both. Answers 204
/// for a good token whether or not anybody was signed in.
#[kynos::post("/auth/backchannel-logout", tag = Auth, operation_id = "backchannelLogout")]
pub async fn backchannel_logout(
    Inject(oidc_client): Inject<Arc<dyn OidcClient>>,
    Inject(user_repo): Inject<Arc<dyn UserRepository>>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(state): Inject<AppState>,
    Form(body): Form<BackchannelLogout>,
) -> Result<WithHeaders<NoContent, NoStore>, ProviderLogoutError> {
    let BackchannelLogout { logout_token } = body;
    let ended = end_provider_session(
        &logout_token,
        oidc_client.as_ref(),
        &state.live.used_logout_tokens,
        user_repo.as_ref(),
        session_store.as_ref(),
    )
    .await;
    match ended {
        Ok(sessions) => {
            tracing::info!(sessions, "the identity provider ended a session");
            Ok(WithHeaders::new(NoContent, NoStore::new()))
        }
        Err(BackchannelLogoutError::Token(LogoutTokenError::Unavailable(error))) => Err(
            ProviderLogoutError::OidcUnavailable(ServerFault::new(error)),
        ),
        Err(BackchannelLogoutError::Internal(message)) => {
            session_store_failed();
            Err(ProviderLogoutError::Internal(ServerFault::new(message)))
        }
        Err(
            error @ (BackchannelLogoutError::Replayed
            | BackchannelLogoutError::Token(LogoutTokenError::Refused(_))),
        ) => {
            tracing::warn!(%error, "refused a logout token");
            Err(ProviderLogoutError::LogoutTokenRefused)
        }
    }
}

#[cfg(test)]
#[path = "backchannel_logout_tests.rs"]
mod backchannel_logout_tests;
