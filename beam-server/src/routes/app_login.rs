//! An app's sign-in through the system browser (ADR-0024, issue #613).
//!
//! The app cannot read the system browser's cookies, so the browser hands it a
//! code instead:
//!
//! 1. The app keeps a random verifier and sends its challenge to
//!    `POST /v1/auth/app`, which answers with the path to open.
//! 2. `GET /v1/auth/login?app_challenge=...` and `GET /v1/auth/callback` run
//!    the ordinary round-trip in the browser. The callback ends in
//!    [`confirmation_page`] rather than a session.
//! 3. `POST /v1/auth/app/confirm`, from that page, redirects to
//!    [`APP_RETURN_ADDRESS`] with a code.
//! 4. `POST /v1/auth/app/token` exchanges the code and the verifier for a
//!    session.
//!
//! The return address is a constant. No request can name another, and a code
//! that reaches the wrong app is useless without the verifier.

use std::sync::Arc;

use beam_auth::utils::app_login::{AppLoginError, confirm, exchange};
use beam_auth::utils::app_login_store::{AppChallenge, AppLoginStore};
use beam_auth::utils::login::MintedSession;
use beam_auth::utils::models::User;
use beam_auth::utils::oidc_config::OidcRuntimeConfig;
use beam_auth::utils::opaque_token;
use beam_auth::utils::repository::UserRepository;
use beam_auth::utils::session_store::SessionStore;
use beam_domain::repositories::AdminLogRepository;
use kynos::extract::body::form::Form;
use kynos::extract::body::text_as::TextAs;
use kynos::http::forwarded::Forwarded;
use kynos::http::media::Html;
use kynos::prelude::*;
use kynos::response::headers::WithHeaders;
use kynos::response::status::{InvalidLocation, Location, Redirect};

use crate::models::auth::{
    AppLoginComplete, AppLoginConfirmation, AppLoginExchange, AppLoginRequest, AppLoginStart,
};
use crate::routes::api_error::{ERROR_BASE, INTERNAL_DETAIL, ServerFault};
use crate::routes::auth::{
    ClientHeaders, LoginFlow, LoginResult, NoStore, SignInMethod, SignInOutcome, client_context,
    me_from, record_login, record_sign_in,
};
use crate::routes::tags::Auth;

/// The one address a sign-in returns to: the scheme every Beam app registers,
/// named for the project's domain as RFC 8252 section 7.1 asks.
pub(crate) const APP_RETURN_ADDRESS: &str = "net.justinchung.beam://sign-in";

/// The `detail` of a `400 #app-challenge-invalid`.
pub(crate) const APP_CHALLENGE_DETAIL: &str =
    "app_challenge is not a SHA-256 digest in unpadded base64url";

/// `POST /v1/auth/app`.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum AppLoginStartError {
    #[error("{}", APP_CHALLENGE_DETAIL)]
    #[problem(status = 400, title = "App challenge is not valid")]
    AppChallengeInvalid,
}

/// `POST /v1/auth/app/confirm`.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum AppLoginConfirmError {
    /// The page was already confirmed, or left open too long.
    #[error("{0}")]
    #[problem(status = 400, title = "App sign-in is not valid")]
    AppLoginInvalid(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/auth/app/token`.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum AppLoginExchangeError {
    /// The code was never issued, was already used, has expired, or belongs to
    /// another verifier. One answer for all four: an app does the same about
    /// each, and which it was is only of use to someone holding a stolen code.
    #[error("{0}")]
    #[problem(status = 400, title = "App sign-in is not valid")]
    AppLoginInvalid(String),

    /// The local account was disabled after the identity provider vouched for
    /// it (issue #85).
    #[error("{0}")]
    #[problem(status = 403, title = "Account is disabled")]
    AccountDisabled(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<InvalidLocation> for AppLoginConfirmError {
    fn from(e: InvalidLocation) -> Self {
        Self::Internal(ServerFault::new(e))
    }
}

/// What the confirmation page is served with.
///
/// Its own `Content-Security-Policy`, which `middleware::ResponseHeaders`
/// leaves alone: `form-action` has to name the app's scheme, because Chrome
/// holds a redirect that follows a form to it, and an operator's policy cannot
/// be expected to.
#[derive(Schema, HeaderParams)]
pub struct ConfirmationHeaders {
    #[header(rename = "Cache-Control")]
    cache_control: String,
    #[header(rename = "Content-Security-Policy")]
    content_security_policy: String,
    #[header(rename = "Referrer-Policy")]
    referrer_policy: String,
    #[header(rename = "X-Frame-Options")]
    x_frame_options: String,
}

/// The page that asks the user to confirm an app's sign-in.
pub type ConfirmationPage = WithHeaders<TextAs<Html>, ConfirmationHeaders>;

/// `text` with every character HTML gives a meaning replaced, for an element's
/// content or a quoted attribute.
fn escaped(text: &str) -> String {
    text.chars()
        .fold(String::with_capacity(text.len()), |mut out, c| {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&#39;"),
                other => out.push(other),
            }
            out
        })
}

/// Asks `user` whether they meant to sign the Beam app in. `ticket` is what
/// answering yes presents.
///
/// The button is not only a courtesy. A browser already signed in at the
/// identity provider comes this far without anybody touching it, so without the
/// page any app on the device could open the sign-in and collect a session; and
/// Chrome opens an app from a page only in answer to a tap.
pub(super) fn confirmation_page(user: &User, ticket: &str) -> ConfirmationPage {
    let nonce = opaque_token::generate();
    let who = match user.email.as_deref() {
        Some(email) if email != user.display_name => {
            format!("{} ({})", escaped(&user.display_name), escaped(email))
        }
        _ => escaped(&user.display_name),
    };
    let ticket = escaped(ticket);
    // The action is relative to `/v1/auth/callback`, so it holds wherever a
    // proxy mounts the server.
    let page = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>Sign in to the Beam app</title>
<style nonce="{nonce}">
body {{ font: 1rem/1.5 system-ui, sans-serif; max-width: 28rem; margin: 0 auto; padding: 3rem 1.5rem; }}
h1 {{ font-size: 1.5rem; line-height: 1.25; }}
button {{ font: inherit; font-weight: 600; width: 100%; padding: 0.875rem; margin-top: 1rem; border: 0; border-radius: 0.5rem; background: #3b4fd8; color: #fff; }}
</style>
</head>
<body>
<main>
<h1>Sign in to the Beam app?</h1>
<p>You are signed in as <strong>{who}</strong>.</p>
<p>Continue only if you just chose to sign in from the Beam app on this device. If you did not, close this page: another app may be trying to use your account.</p>
<form method="post" action="app/confirm">
<input type="hidden" name="ticket" value="{ticket}">
<button type="submit">Continue</button>
</form>
</main>
</body>
</html>
"#
    );
    let scheme = APP_RETURN_ADDRESS
        .split_once("//")
        .map_or(APP_RETURN_ADDRESS, |(scheme, _)| scheme);
    WithHeaders::new(
        TextAs::new(page),
        ConfirmationHeaders {
            cache_control: "no-store".to_owned(),
            content_security_policy: format!(
                "default-src 'none'; style-src 'nonce-{nonce}'; form-action 'self' {scheme}; \
                 frame-ancestors 'none'; base-uri 'none'"
            ),
            // Not `no-referrer`, under which a browser sends the form with
            // `Origin: null` and the same-origin check refuses it.
            referrer_policy: "same-origin".to_owned(),
            x_frame_options: "DENY".to_owned(),
        },
    )
}

/// Begins signing an app in through the system browser.
///
/// The app keeps a random verifier, sends its `S256` challenge here, and opens
/// `login_path` in the system browser. The user signs in and confirms there,
/// and the browser opens `net.justinchung.beam://sign-in?code=...`; the app
/// exchanges the code at `POST /v1/auth/app/token` within a minute.
///
/// Nothing is stored yet. A server without this operation answers 404, which is
/// how an app learns to sign in another way.
#[kynos::post("/auth/app", tag = Auth, operation_id = "startAppLogin")]
pub async fn start_app_login(
    Json(body): Json<AppLoginRequest>,
) -> Result<Json<AppLoginStart>, AppLoginStartError> {
    let AppLoginRequest { app_challenge } = body;
    let challenge =
        AppChallenge::parse(&app_challenge).ok_or(AppLoginStartError::AppChallengeInvalid)?;
    Ok(Json(AppLoginStart {
        login_path: format!("/v1/auth/login?app_challenge={}", challenge.as_str()),
    }))
}

/// Confirms an app's sign-in: what the page `GET /v1/auth/callback` serves
/// posts. Redirects to the app's one fixed address with a single-use code that
/// expires within a minute.
#[kynos::post("/auth/app/confirm", tag = Auth, operation_id = "confirmAppLogin")]
pub async fn confirm_app_login(
    Inject(store): Inject<Arc<dyn AppLoginStore>>,
    Form(body): Form<AppLoginConfirmation>,
) -> Result<WithHeaders<Redirect<303>, NoStore>, AppLoginConfirmError> {
    let AppLoginConfirmation { ticket } = body;
    let code = confirm(&ticket, store.as_ref())
        .await
        .map_err(|e| match e {
            AppLoginError::Unknown
            | AppLoginError::WrongVerifier { .. }
            | AppLoginError::AccountDisabled { .. } => {
                AppLoginConfirmError::AppLoginInvalid(format!("{e}. Start again from the app."))
            }
            AppLoginError::Internal(message) => {
                AppLoginConfirmError::Internal(ServerFault::new(message))
            }
        })?;
    // The code is URL-safe as generated.
    let location = Location::try_from(format!("{APP_RETURN_ADDRESS}?code={code}"))?;
    Ok(WithHeaders::new(Redirect::to(location), NoStore::new()))
}

/// Exchanges the code an app was opened with for its session.
///
/// The code works once, within a minute, and only with the verifier whose
/// challenge its sign-in began with. The session is the one a browser login
/// mints, with the same expiry; present its token as the `__Host-beam_session`
/// cookie.
#[expect(
    clippy::too_many_arguments,
    reason = "each parameter is a declared extractor or injection, not a caller-supplied argument"
)]
#[kynos::post("/auth/app/token", tag = Auth, operation_id = "exchangeAppLogin")]
pub async fn exchange_app_login(
    Headers(headers): Headers<ClientHeaders>,
    forwarded: Forwarded,
    Inject(store): Inject<Arc<dyn AppLoginStore>>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(user_repo): Inject<Arc<dyn UserRepository>>,
    Inject(config): Inject<OidcRuntimeConfig>,
    Inject(admin_log): Inject<Arc<dyn AdminLogRepository>>,
    Json(body): Json<AppLoginExchange>,
) -> Result<WithHeaders<Json<AppLoginComplete>, NoStore>, AppLoginExchangeError> {
    let AppLoginExchange { code, verifier } = body;
    let client = client_context(&headers, &forwarded);
    let outcome = exchange(
        &code,
        &verifier,
        &client,
        store.as_ref(),
        user_repo.as_ref(),
        session_store.as_ref(),
        &config,
    )
    .await;

    record_login(
        LoginFlow::App,
        match &outcome {
            Ok(_) => LoginResult::Success,
            Err(AppLoginError::Internal(_)) => LoginResult::Error,
            Err(_) => LoginResult::Failure,
        },
    );

    let MintedSession {
        token,
        user,
        absolute_ttl_secs,
    } = match outcome {
        Ok(minted) => minted,
        Err(e) => {
            let detail = e.to_string();
            let recorded = match e {
                // One any request can produce, so it is logged here and kept
                // out of the admin log (see `record_sign_in`).
                AppLoginError::Unknown => {
                    tracing::warn!(
                        method = SignInMethod::App.as_str(),
                        ip = %client.ip,
                        reason = "attempt_invalid",
                        "refused an unknown, used or expired app sign-in code"
                    );
                    return Err(AppLoginExchangeError::AppLoginInvalid(detail));
                }
                AppLoginError::Internal(message) => {
                    return Err(AppLoginExchangeError::Internal(ServerFault::new(message)));
                }
                // A real code in the wrong hands, which an administrator wants
                // to know about.
                AppLoginError::WrongVerifier { user_id } => (
                    SignInOutcome::Failed {
                        reason: "wrong_verifier",
                        error: Some(format!(
                            "The code issued for user {user_id} was presented without its verifier"
                        )),
                    },
                    AppLoginExchangeError::AppLoginInvalid(detail),
                ),
                AppLoginError::AccountDisabled { user_id } => (
                    SignInOutcome::AccountDisabled { user_id },
                    AppLoginExchangeError::AccountDisabled(detail),
                ),
            };
            let (outcome, error) = recorded;
            record_sign_in(admin_log.as_ref(), SignInMethod::App, &client, outcome).await;
            return Err(error);
        }
    };

    record_sign_in(
        admin_log.as_ref(),
        SignInMethod::App,
        &client,
        SignInOutcome::SignedIn {
            user_id: user.id,
            is_admin: user.is_admin,
        },
    )
    .await;

    Ok(WithHeaders::new(
        Json(AppLoginComplete {
            session_token: token,
            session_expires_in_secs: absolute_ttl_secs,
            user: me_from(user),
        }),
        NoStore::new(),
    ))
}

#[cfg(test)]
#[path = "app_login_tests.rs"]
mod app_login_tests;
