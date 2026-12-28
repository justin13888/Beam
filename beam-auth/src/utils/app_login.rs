//! An app signing in through the system browser (ADR-0024), after the identity
//! provider has vouched for the user: ask the user, hand the app a code, and
//! exchange the code for a session.
//!
//! The browser may already be signed in at the identity provider, so reaching
//! the callback says nothing about whether anybody meant to sign an app in: a
//! hostile app can open the browser itself. That is why no code exists until
//! the user confirms ([`confirm`]), and the code is why the session goes to the
//! app that began the sign-in and to no other ([`exchange`]).

use thiserror::Error;
use uuid::Uuid;

use crate::utils::app_login_store::{
    AppChallenge, AppLogin, AppLoginStore, AppLoginStoreError, Stage,
};
use crate::utils::login::{
    ACCOUNT_DISABLED_MESSAGE, ClientContext, LoginError, MintedSession, mint_session,
};
use crate::utils::oidc_config::OidcRuntimeConfig;
use crate::utils::opaque_token::generate;
use crate::utils::repository::UserRepository;
use crate::utils::session_store::SessionStore;

/// How long the confirmation page may be left open.
pub const TICKET_TTL_SECS: u64 = 600;

/// How long an app has to exchange its code. The app does so the moment the
/// browser hands it over, so this only has to outlast that request.
pub const CODE_TTL_SECS: u64 = 60;

/// Why an app's sign-in went no further.
#[derive(Debug, Error)]
pub enum AppLoginError {
    /// The ticket or code names no sign-in: never issued, already used, or
    /// expired.
    #[error("Unknown, already-used, or expired sign-in")]
    Unknown,
    /// The code is real and the verifier is not the one its sign-in began
    /// with. The code is used up. Told to a caller as [`Self::Unknown`] is.
    #[error("Unknown, already-used, or expired sign-in")]
    WrongVerifier { user_id: Uuid },
    /// The account was disabled since the identity provider's callback.
    #[error("{}", ACCOUNT_DISABLED_MESSAGE)]
    AccountDisabled { user_id: Uuid },
    /// A store failed.
    #[error("{0}")]
    Internal(String),
}

impl From<AppLoginStoreError> for AppLoginError {
    fn from(error: AppLoginStoreError) -> Self {
        Self::Internal(error.to_string())
    }
}

/// Begins waiting for the user to confirm: the ticket the page confirms with.
///
/// # Errors
///
/// [`AppLoginError::Internal`] when the store fails.
pub async fn await_confirmation(
    user_id: Uuid,
    challenge: AppChallenge,
    provider_session: Option<String>,
    store: &dyn AppLoginStore,
) -> Result<String, AppLoginError> {
    let ticket = generate();
    let login = AppLogin {
        user_id,
        challenge,
        provider_session,
    };
    store
        .create(Stage::Ticket, &ticket, &login, TICKET_TTL_SECS)
        .await?;
    Ok(ticket)
}

/// The user confirmed: the code to hand the app. Uses `ticket` up.
///
/// # Errors
///
/// [`AppLoginError::Unknown`] for a ticket that names no waiting sign-in, and
/// [`AppLoginError::Internal`] when the store fails.
pub async fn confirm(ticket: &str, store: &dyn AppLoginStore) -> Result<String, AppLoginError> {
    let login = store
        .consume(Stage::Ticket, ticket)
        .await?
        .ok_or(AppLoginError::Unknown)?;
    let code = generate();
    store
        .create(Stage::Code, &code, &login, CODE_TTL_SECS)
        .await?;
    Ok(code)
}

/// Exchanges `code` for a session, for the app whose sign-in it is.
///
/// The code is used up before anything else is looked at, so it is good for one
/// attempt whatever comes of it. The account is read again, because it may have
/// been disabled since the callback.
///
/// # Errors
///
/// See [`AppLoginError`]; every one of them ends the sign-in.
pub async fn exchange(
    code: &str,
    verifier: &str,
    client: &ClientContext,
    store: &dyn AppLoginStore,
    user_repo: &dyn UserRepository,
    session_store: &dyn SessionStore,
    config: &OidcRuntimeConfig,
) -> Result<MintedSession, AppLoginError> {
    let AppLogin {
        user_id,
        challenge,
        provider_session,
    } = store
        .consume(Stage::Code, code)
        .await?
        .ok_or(AppLoginError::Unknown)?;
    if !challenge.accepts(verifier) {
        return Err(AppLoginError::WrongVerifier { user_id });
    }

    let user = user_repo
        .find_by_id(user_id)
        .await
        .map_err(|e| AppLoginError::Internal(e.to_string()))?
        .ok_or(AppLoginError::Unknown)?;
    if user.disabled {
        return Err(AppLoginError::AccountDisabled { user_id });
    }

    mint_session(user, provider_session, client, session_store, config)
        .await
        .map_err(|e| match e {
            LoginError::AccountDisabled { user_id } => AppLoginError::AccountDisabled { user_id },
            LoginError::Internal(message) => AppLoginError::Internal(message),
        })
}
