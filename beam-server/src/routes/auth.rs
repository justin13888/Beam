//! OIDC BFF endpoints (see ADR-0003): `login`/`callback` drive the
//! Authorization Code + PKCE round-trip, `device`/`device/token` drive the
//! RFC 8628 device authorization grant for a native client with no browser
//! (ADR-0017), an app's sign-in through the system browser branches off the
//! callback into [`crate::routes::app_login`] (ADR-0024), and `me`/`logout`/`logout-all`/`sessions`/`sessions/{id}`
//! operate on the resulting session cookie -- the sole credential
//! beam-server issues. `login`/`callback`/`device*` are mounted under
//! `/v1/auth/*` and the rest at the top level (`/v1/me`, `/v1/logout`, ...).
//!
//! No client ever sees an IdP token. A browser holds the session as an
//! httpOnly, `SameSite=Lax` cookie -- `__Host-beam_session` where cookies are
//! `Secure`, `beam_session` on a plain-HTTP deployment (ADR-0023); a
//! device-grant client receives the same opaque value in the poll's body and
//! presents it as `__Host-beam_session`, which every deployment accepts.
//!
//! This module lived in `beam-auth` until the Kynos migration. ADR-0010
//! requires the HTTP adapter to sit in `beam-server` so `beam-auth` stays
//! transport-independent, and moving it is what let that crate drop its
//! framework dependency entirely.
//!
//! Two shapes changed with the framework. Sessions are resolved by
//! `SessionAuth` in the signature rather than a `require_web_session` helper in
//! the body, so the requirement reaches the document. And dependencies arrive
//! through `Inject<T>`, so the `MissingDependency` marker and its 500 -- which
//! existed only because `depot.obtain::<T>()` could fail at run time -- are
//! gone: a missing dependency is now a compile error.

use std::sync::Arc;
use std::time::Duration;

use beam_auth::utils::app_login::await_confirmation;
use beam_auth::utils::app_login_store::{AppChallenge, AppLoginStore};
use beam_auth::utils::device_auth_store::{
    DeviceAuthStore, NewDeviceAuth, generate_handle, hash_handle,
};
use beam_auth::utils::login::{
    ClientContext, DevicePollError, DevicePollOutcome, LoginError, MintedSession, admit,
    complete_login, poll_device_login as poll_device_login_once,
};
use beam_auth::utils::models::User;
use beam_auth::utils::oidc::{OidcClient, OidcError};
use beam_auth::utils::oidc_config::OidcRuntimeConfig;
use beam_auth::utils::pending_auth_store::{PendingAuth, PendingAuthStore};
use beam_auth::utils::repository::UserRepository;
use beam_auth::utils::session_name::parse_session_name;
use beam_auth::utils::session_store::SessionStore;
use beam_domain::models::{AdminLogCategory, AdminLogLevel};
use beam_domain::repositories::AdminLogRepository;
use beam_index::services::admin_log::record;
use kynos::http::forwarded::Forwarded;
use kynos::middleware::cookies::SetCookieHeaders;
use kynos::prelude::*;
use kynos::response::cookie::{Cookie, SameSite};
use kynos::response::headers::WithHeaders;
use kynos::response::status::{InvalidLocation, Location, NoContent, Redirect};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::metrics::session_store_failed;
use crate::models::auth::{
    CurrentUser, DeviceLoginComplete, DeviceLoginPending, DeviceLoginPoll, DeviceLoginStart,
    DeviceLoginWait, SessionConnection, SessionRename, SessionSummary,
};
use crate::routes::api_error::{
    ERROR_BASE, INTERNAL_DETAIL, InternalError, OIDC_UNAVAILABLE_DETAIL, ServerFault,
};
use crate::routes::app_login::{ConfirmationPage, confirmation_page};
use crate::routes::session_auth::{SessionAuth, SessionCaller, session_cookie_name};
use crate::routes::tags::Auth;

/// The login-state cookie on a deployment whose cookies are `Secure`. The
/// `__Host-` prefix is what stops a sibling host planting its own state, and
/// with it a login CSRF (ADR-0023, issue #539).
pub(crate) const STATE_COOKIE: &str = "__Host-beam_oidc_state";

/// The login-state cookie on a deployment serving plain HTTP, which cannot
/// set a `__Host-` cookie in a browser.
pub(crate) const PLAIN_HTTP_STATE_COOKIE: &str = "beam_oidc_state";

/// The name the login sets the state cookie under, and the only one the
/// callback reads.
pub(crate) fn state_cookie_name(secure: bool) -> &'static str {
    if secure {
        STATE_COOKIE
    } else {
        PLAIN_HTTP_STATE_COOKIE
    }
}

/// Both cookies are scoped to the whole host: `__Host-` requires `Path=/`,
/// and the plain-HTTP names keep the same scope so the two configurations
/// differ only in the prefix and `Secure`.
const COOKIE_PATH: &str = "/";
const STATE_TTL_SECS: u64 = 600; // 10 minutes to complete the round trip

/// The longest a device login may stay open, whatever the IdP grants.
///
/// RFC 8628 leaves the lifetime to the authorization server, and IdPs range
/// from five minutes to a day. Half an hour is long enough to walk to another
/// room and find a phone, and short enough that an abandoned flow -- whose
/// user code is the one thing a phisher needs (RFC 8628 section 5.4) -- does
/// not stay redeemable all day.
pub(crate) const DEVICE_LOGIN_MAX_SECS: u64 = 1800;

// ── Request parameters and replies ───────────────────────────────────────────
//
// The bodies these endpoints read and write live in `crate::models::auth`;
// what stays here is what binds them to HTTP: query and path parameters, and
// the reply that picks a status.

/// Where the browser is sent back to after a successful login.
#[derive(Debug, Serialize, Deserialize, Schema, QueryParams)]
pub struct LoginQuery {
    /// Path to return to after login. Ignored with an `app_challenge`.
    pub redirect: Option<String>,
    /// Signs an app in instead of this browser: the challenge
    /// `POST /v1/auth/app` was asked with. The sign-in then ends at the app's
    /// one fixed address, whatever else the request says.
    pub app_challenge: Option<String>,
}

/// How the callback ends a sign-in.
#[derive(Reply)]
pub enum CallbackReply {
    #[reply(
        status = 302,
        response,
        description = "This browser is signed in, and returns to the web app"
    )]
    SignedIn(WithHeaders<Redirect<302>, SetCookieHeaders>),

    #[reply(
        status = 200,
        response,
        description = "An app began this sign-in: the page that asks the user to confirm it"
    )]
    Confirm(ConfirmationPage),
}

/// What the IdP sends back to `/v1/auth/callback`.
#[derive(Debug, Serialize, Deserialize, Schema, QueryParams)]
pub struct CallbackQuery {
    pub state: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
    /// The issuer that answered (RFC 9207), compared with the one asked.
    pub iss: Option<String>,
}

/// The two answers a device-login poll can give.
///
/// Two statuses rather than one body with a flag, so a generated client
/// distinguishes "keep waiting" from "signed in" by type.
#[derive(Reply)]
pub enum DeviceLoginPollReply {
    #[reply(status = 200, description = "The user approved; a session was minted")]
    SignedIn(DeviceLoginComplete),

    #[reply(
        status = 202,
        description = "The user has not approved yet; poll again"
    )]
    Pending(DeviceLoginPending),
}

/// What `/v1/sessions/{id}` captures.
#[derive(Debug, Schema, PathParams)]
pub struct SessionPath {
    /// Session id, from `GET /sessions`.
    pub id: uuid::Uuid,
}

/// The cookies these endpoints read for themselves.
///
/// The session is read by `SessionAuth` everywhere else; `logout` takes it
/// here instead because it is deliberately callable without a valid session --
/// signing out of an already-expired session should succeed, not 401.
///
/// Each cookie has a `__Host-` name and a plain-HTTP one (ADR-0023). Which of
/// them a request may use is the deployment's choice, not the caller's, so it
/// is read through [`Self::login_state`] and [`Self::session`], never from
/// the fields.
#[derive(Debug, Schema, CookieParams)]
pub struct AuthCookies {
    /// The CSRF state cookie set when the login round-trip began, on a
    /// deployment served over HTTPS.
    #[cookie(rename = "__Host-beam_oidc_state")]
    pub host_oidc_state: Option<String>,
    /// The CSRF state cookie set when the login round-trip began, on a
    /// deployment serving plain HTTP. Ignored by one served over HTTPS.
    pub beam_oidc_state: Option<String>,
    /// The session credential, when the caller holds one. Read by every
    /// deployment.
    #[cookie(rename = "__Host-beam_session")]
    pub host_session: Option<String>,
    /// The session credential under the name a deployment serving plain HTTP
    /// sets. Ignored by one served over HTTPS.
    pub beam_session: Option<String>,
}

impl AuthCookies {
    /// The login-state cookie this deployment set, and only that one: where
    /// cookies are `Secure`, an unprefixed state cookie is one another host
    /// planted to sign the browser in to its own account (issue #539).
    fn login_state(&self, secure: bool) -> Option<&str> {
        if secure {
            self.host_oidc_state.as_deref()
        } else {
            self.beam_oidc_state.as_deref()
        }
    }

    /// The session the caller presented, read as `SessionAuth` reads it: the
    /// prefixed name first, and the plain one only where cookies are not
    /// `Secure`.
    fn session(&self, secure: bool) -> Option<&str> {
        self.host_session
            .as_deref()
            .or_else(|| self.beam_session.as_deref().filter(|_| !secure))
    }
}

// ── Response header groups ───────────────────────────────────────────────────
//
// A cookie an operation writes travels as Kynos's `SetCookieHeaders`, returned
// in `WithHeaders`: it declares `Set-Cookie` on the operation's responses, sends
// each cookie as its own field, and answers 500 in place of the response where
// a cookie has no header spelling.

/// The `Set-Cookie` group that writes `cookie` alone.
fn set_cookie(cookie: Cookie) -> SetCookieHeaders {
    SetCookieHeaders {
        cookies: vec![cookie],
    }
}

/// `Cache-Control: no-store` and `Pragma: no-cache` on a response that
/// carries a credential or a login secret.
///
/// RFC 6749 section 5.1 requires both on a token response, and RFC 8628
/// section 3.2 allows them on a device authorization response. The device
/// login's start (a `device_handle`) and its poll (a `session_token`, once
/// approved) are Beam's versions of those two, so an intermediary or the
/// client's HTTP cache must never keep a copy.
#[derive(Schema, HeaderParams)]
pub struct NoStore {
    #[header(rename = "Cache-Control")]
    cache_control: String,
    #[header(rename = "Pragma")]
    pragma: String,
}

impl NoStore {
    pub(super) fn new() -> Self {
        Self {
            cache_control: "no-store".to_owned(),
            pragma: "no-cache".to_owned(),
        }
    }
}

// ── Errors ───────────────────────────────────────────────────────────────────
//
// One type per operation shape, for the reason `api_error` sets out: Kynos
// derives an operation's responses from its return type, and carries one
// response per status titled from the first variant declaring it.

/// `GET /v1/auth/login`.
///
/// A redirect path is sanitised rather than rejected, and nothing here is
/// authorised; an app's challenge is refused when malformed, because falling
/// back would sign in the browser instead of the app.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LoginStartError {
    /// `app_challenge` is not an `S256` challenge.
    #[error("{}", crate::routes::app_login::APP_CHALLENGE_DETAIL)]
    #[problem(status = 400, title = "App challenge is not valid")]
    AppChallengeInvalid,

    /// OIDC is not configured, or discovery failed. Distinct from a 500: the
    /// server is working, the identity provider is not reachable.
    #[error("{}", OIDC_UNAVAILABLE_DETAIL)]
    #[problem(status = 503, title = "Login unavailable")]
    OidcUnavailable(#[source] ServerFault),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/auth/callback`.
///
/// The two 400s share one declared response and `AttemptInvalid` is written
/// first, because it is the one a caller hits by reloading the callback URL --
/// which is the single most common way to reach this endpoint in error.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LoginCallbackError {
    /// The round-trip cannot be matched to one this server started: the state
    /// cookie or parameter is missing, the two disagree, the pending record
    /// was already consumed or has expired, or the code is absent.
    ///
    /// One code rather than five, because a client acts on all of them
    /// identically -- start again from the app -- and enumerating exactly which
    /// half of a CSRF check failed tells an attacker more than it tells a user.
    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#login-attempt-invalid",
        title = "Login attempt is not valid"
    )]
    AttemptInvalid(String),

    /// The identity provider refused, or the token exchange did not verify.
    #[error("{0}")]
    #[problem(status = 400, title = "Login failed")]
    LoginFailed(String),

    /// The identity verified; the local account is disabled (issue #85).
    #[error("{0}")]
    #[problem(status = 403, title = "Account is disabled")]
    AccountDisabled(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/auth/device`.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum DeviceLoginStartError {
    /// The IdP's discovery document names no device authorization endpoint,
    /// so this deployment offers only the browser login. A client falls back
    /// to it rather than retrying.
    #[error("{0}")]
    #[problem(
        status = 501,
        type = "https://beam.justinchung.net/reference/errors/#device-login-unsupported",
        title = "Device login is not supported"
    )]
    Unsupported(String),

    #[error("{}", OIDC_UNAVAILABLE_DETAIL)]
    #[problem(status = 503, title = "Login unavailable")]
    OidcUnavailable(#[source] ServerFault),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/auth/device/token`.
///
/// `Invalid` is written first so it titles the 400: it is what a client
/// meets by polling a flow that already ended, the common mistake.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum DeviceLoginPollError {
    /// No open device login has this handle: it was never issued, or the
    /// flow already ended (signed in, denied, or expired and collected).
    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#device-login-invalid",
        title = "Device login is not valid"
    )]
    Invalid(String),

    /// The IdP's answer did not verify.
    #[error("{0}")]
    #[problem(status = 400, title = "Login failed")]
    LoginFailed(String),

    /// The user refused the sign-in at the IdP.
    #[error("{0}")]
    #[problem(
        status = 403,
        type = "https://beam.justinchung.net/reference/errors/#device-login-denied",
        title = "Device login was denied"
    )]
    Denied(String),

    /// The identity verified; the local account is disabled (issue #85).
    #[error("{0}")]
    #[problem(status = 403, title = "Account is disabled")]
    AccountDisabled(String),

    /// The user did not approve in time. Start a new device login.
    #[error("{0}")]
    #[problem(
        status = 410,
        type = "https://beam.justinchung.net/reference/errors/#device-login-expired",
        title = "Device login expired"
    )]
    Expired(String),

    /// The IdP could not be reached or refused Beam itself. The flow is kept:
    /// polling again may succeed.
    #[error("{}", OIDC_UNAVAILABLE_DETAIL)]
    #[problem(status = 503, title = "Login unavailable")]
    OidcUnavailable(#[source] ServerFault),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/me`.
///
/// Keeps a 401 of its own rather than leaving it to `SessionAuth`, because it
/// means something the extractor's does not: the session verified, and the
/// account behind it has since been deleted.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum CurrentUserError {
    #[error("{0}")]
    #[problem(status = 401, title = "Account no longer exists")]
    AccountRemoved(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `DELETE /v1/sessions/{id}`.
///
/// A `404`, as any id naming nothing the caller can reach is: a session id
/// that does not exist and one that belongs to somebody else answer
/// identically and deliberately, so a caller cannot enumerate other people's
/// sessions. It was a `401`, which told a client its own credential had
/// failed and sent it to sign in again. A malformed id is the `Path`
/// extractor's 400.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum SessionRevokeError {
    #[error("{0}")]
    #[problem(status = 404, title = "Session not found")]
    SessionNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PATCH /v1/sessions/{id}`: the 404 of [`SessionRevokeError`], and a name the
/// server will not keep.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
#[problem(base = ERROR_BASE)]
pub enum SessionRenameError {
    #[error("{0}")]
    #[problem(status = 404, title = "Session not found")]
    SessionNotFound(String),

    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

// A redirect target that is not a field value is a server fault: the IdP's URL
// and the configured web URL are both the server's own to get right.

impl From<InvalidLocation> for LoginStartError {
    fn from(e: InvalidLocation) -> Self {
        Self::Internal(ServerFault::new(e))
    }
}

impl From<InvalidLocation> for LoginCallbackError {
    fn from(e: InvalidLocation) -> Self {
        Self::Internal(ServerFault::new(e))
    }
}

// ── Sign-in metrics ──────────────────────────────────────────────────────────

/// Which flow a sign-in came through: the `flow` label of
/// `beam_auth_logins_total` ([#458](https://github.com/justin13888/beam/issues/458)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoginFlow {
    /// The browser's Authorization Code callback.
    Browser,
    /// A device grant poll (RFC 8628).
    Device,
    /// An app's sign-in through the system browser (ADR-0024).
    App,
}

/// How a sign-in ended: the `result` label of `beam_auth_logins_total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoginResult {
    /// A session was minted.
    Success,
    /// The attempt was refused: the user, the identity provider's verdict, or
    /// the attempt itself (stale, forged, expired) said no. A 4xx.
    Failure,
    /// Beam or the identity provider failed, so the attempt could not be
    /// decided. A 5xx, and the result to alert on.
    Error,
}

pub(super) fn record_login(flow: LoginFlow, result: LoginResult) {
    let flow = match flow {
        LoginFlow::Browser => "browser",
        LoginFlow::Device => "device",
        LoginFlow::App => "app",
    };
    let result = match result {
        LoginResult::Success => "success",
        LoginResult::Failure => "failure",
        LoginResult::Error => "error",
    };
    metrics::counter!("beam_auth_logins_total", "flow" => flow, "result" => result).increment(1);
}

impl LoginCallbackError {
    /// How the browser sign-in this error ended is counted.
    fn login_result(&self) -> LoginResult {
        match self {
            Self::AttemptInvalid(_) | Self::LoginFailed(_) | Self::AccountDisabled(_) => {
                LoginResult::Failure
            }
            Self::Internal(_) => LoginResult::Error,
        }
    }
}

/// How the device sign-in a failed poll ended is counted.
fn device_login_result(error: &DevicePollError) -> LoginResult {
    match error {
        DevicePollError::Invalid
        | DevicePollError::Expired
        | DevicePollError::Denied
        | DevicePollError::AccountDisabled { .. }
        | DevicePollError::LoginFailed(_) => LoginResult::Failure,
        DevicePollError::IdpUnavailable(_) | DevicePollError::Internal(_) => LoginResult::Error,
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

/// The header the session record's device fingerprint is taken from.
///
/// Declared but not *described*: every HTTP client sends a `User-Agent` of its
/// own accord, so it is transport, not an operation input, and describing it
/// would add a `user_agent` argument to every generated client (issue #200).
/// The client address is not a header here at all: it is [`Forwarded`],
/// resolved by the router's trusted-proxy policy, so a client cannot name its
/// own address by writing `X-Forwarded-For`.
#[derive(Debug, HeaderParams)]
#[header(described = false)]
pub struct ClientHeaders {
    #[header(rename = "User-Agent")]
    pub user_agent: Option<String>,
}

fn build_cookie(name: &str, value: String, path: &str, secure: bool, max_age: Duration) -> Cookie {
    let cookie = Cookie::new(name.to_owned(), value)
        .path(path.to_owned())
        .http_only()
        .same_site(SameSite::Lax)
        .max_age(max_age);

    if secure { cookie.secure() } else { cookie }
}

/// A cookie that clears the one it names.
///
/// `Secure` where the cookie was: a browser ignores a `__Host-` cookie without
/// it, the removal included, so a prefixed session could otherwise never be
/// cleared.
fn clearing_cookie(name: &str, path: &str, secure: bool) -> Cookie {
    let cookie = Cookie::removal(name.to_owned()).path(path.to_owned());
    if secure { cookie.secure() } else { cookie }
}

/// The cookie that clears the session cookie this deployment sets.
fn clearing_session_cookie(secure: bool) -> Cookie {
    clearing_cookie(session_cookie_name(secure), COOKIE_PATH, secure)
}

/// Sanitizes a client-supplied post-login redirect target: must be a
/// same-origin-relative path (leading `/`, not `//...` or `/\...` -- both
/// of which some browsers treat as protocol-relative and would send the
/// user off-site). Anything else falls back to `/`.
///
/// The path also becomes the callback's `Location`, which refuses a control
/// character and surrounding whitespace (RFC 9110 §5.5). A path holding either
/// falls back to `/` here, at login, rather than failing the callback after the
/// session is already minted -- a 500 that would orphan it with no cookie sent.
fn sanitize_redirect_path(raw: Option<&str>) -> String {
    match raw {
        Some(path)
            if path.starts_with('/')
                && !path.starts_with("//")
                && !path.starts_with("/\\")
                && !path.chars().any(char::is_control)
                && !path.ends_with(char::is_whitespace) =>
        {
            path.to_owned()
        }
        _ => "/".to_owned(),
    }
}

/// The session record's view of the caller: its `User-Agent`, and the client
/// address as far as the trusted-proxy policy (`BEAM_TRUSTED_PROXIES`) lets
/// the forwarding fields be believed -- the socket peer when nobody is trusted.
pub(super) fn client_context(headers: &ClientHeaders, forwarded: &Forwarded) -> ClientContext {
    ClientContext {
        user_agent: headers.user_agent.clone(),
        ip: client_address(forwarded),
    }
}

/// The caller's address as text, for a person to read. `unknown` only where no
/// socket and no trusted hop named one: an in-process request, or trust ending
/// on `for=unknown`.
pub(super) fn client_address(forwarded: &Forwarded) -> String {
    forwarded
        .client()
        .map_or_else(|| "unknown".to_owned(), |address| address.to_string())
}

/// Which of the logins an outcome belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignInMethod {
    /// The browser's Authorization Code + PKCE round-trip.
    Browser,
    /// A native client's device authorization grant (RFC 8628).
    Device,
    /// An app's sign-in through the system browser (ADR-0024).
    App,
}

impl SignInMethod {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Device => "device",
            Self::App => "app",
        }
    }
}

/// How a sign-in this server began ended, as far as the identity provider
/// took part in it.
#[derive(Debug)]
pub(super) enum SignInOutcome {
    /// A session was minted.
    SignedIn { user_id: Uuid, is_admin: bool },
    /// The identity verified; the local account is disabled.
    AccountDisabled { user_id: Uuid },
    /// The identity provider refused, the user did not approve in time, or
    /// the answer did not verify. `reason` is a fixed word; `error` is the
    /// text the caller was answered with, when there is one.
    Failed {
        reason: &'static str,
        error: Option<String>,
    },
}

/// Record a sign-in outcome in the process log and the admin log (NFR-403).
///
/// Only outcomes of a login this server began are recorded here: a browser
/// callback that matched and consumed a pending login, a poll of an open device
/// login, or an app's exchange of a code Beam issued. What a single request can produce -- a forged or replayed
/// callback, an unknown device handle -- is logged by the caller and kept out
/// of the admin log, so filling the admin viewer takes starting a login for
/// every row, which the auth rate limit holds down.
///
/// The details hold the method, the outcome, the account where there is one,
/// and the client address the session would record (`GET /v1/sessions` shows
/// it already). Never the session token, a cookie, an authorization code, an
/// IdP token, a device code or a device handle: none of them reaches this
/// function.
pub(super) async fn record_sign_in(
    admin_log: &dyn AdminLogRepository,
    method: SignInMethod,
    client: &ClientContext,
    outcome: SignInOutcome,
) {
    let mut details = serde_json::Map::new();
    details.insert("method".to_owned(), method.as_str().into());
    details.insert("ip".to_owned(), client.ip.clone().into());
    let (level, message) = match outcome {
        SignInOutcome::SignedIn { user_id, is_admin } => {
            details.insert("outcome".to_owned(), "signed_in".into());
            details.insert("user_id".to_owned(), user_id.to_string().into());
            details.insert("is_admin".to_owned(), is_admin.into());
            (AdminLogLevel::Info, format!("User {user_id} signed in"))
        }
        SignInOutcome::AccountDisabled { user_id } => {
            details.insert("outcome".to_owned(), "account_disabled".into());
            details.insert("user_id".to_owned(), user_id.to_string().into());
            (
                AdminLogLevel::Warning,
                format!("Refused a sign-in to disabled account {user_id}"),
            )
        }
        SignInOutcome::Failed { reason, error } => {
            details.insert("outcome".to_owned(), reason.into());
            if let Some(error) = error {
                details.insert("error".to_owned(), error.into());
            }
            (
                AdminLogLevel::Warning,
                format!("A sign-in failed: {reason}"),
            )
        }
    };
    record(
        admin_log,
        level,
        AdminLogCategory::Auth,
        message,
        serde_json::Value::Object(details),
    )
    .await;
}

/// The wire shape of a user, shared by `GET /v1/me` and the sign-ins that
/// answer with one.
pub(super) fn me_from(user: User) -> CurrentUser {
    CurrentUser {
        id: user.id,
        email: user.email,
        is_admin: user.is_admin,
        display_name: user.display_name,
        avatar_url: user.avatar_url,
    }
}

// ── Endpoints ────────────────────────────────────────────────────────────────

/// Begins an Authorization Code + PKCE flow and redirects the browser to
/// the IdP. `redirect` (query param) is where the callback sends the
/// browser back to on success; sanitized to a same-origin-relative path.
///
/// With an `app_challenge` the sign-in is an app's, and the callback ends it by
/// asking the user to confirm (see `POST /v1/auth/app`).
#[kynos::get("/auth/login", tag = Auth, operation_id = "oidcLogin")]
pub async fn oidc_login(
    Query(query): Query<LoginQuery>,
    Inject(oidc_client): Inject<Arc<dyn OidcClient>>,
    Inject(pending_auth_store): Inject<Arc<dyn PendingAuthStore>>,
    Inject(config): Inject<OidcRuntimeConfig>,
) -> Result<WithHeaders<Redirect<302>, SetCookieHeaders>, LoginStartError> {
    let redirect_path = sanitize_redirect_path(query.redirect.as_deref());
    let app_challenge = query
        .app_challenge
        .as_deref()
        .map(|raw| AppChallenge::parse(raw).ok_or(LoginStartError::AppChallengeInvalid))
        .transpose()?;

    let begin = oidc_client.begin_auth().await.map_err(|e| {
        LoginStartError::OidcUnavailable(ServerFault::new(format_args!(
            "OIDC login unavailable: {e}"
        )))
    })?;

    pending_auth_store
        .create(
            &PendingAuth {
                state: begin.state.clone(),
                nonce: begin.nonce.clone(),
                pkce_verifier: begin.pkce_verifier.clone(),
                redirect_path: Some(redirect_path),
                app_challenge,
            },
            STATE_TTL_SECS,
        )
        .await
        .map_err(|e| {
            LoginStartError::Internal(ServerFault::new(format_args!(
                "Failed to start OIDC login: {e}"
            )))
        })?;

    let cookie = build_cookie(
        state_cookie_name(config.cookie_secure),
        begin.state,
        COOKIE_PATH,
        config.cookie_secure,
        Duration::from_secs(STATE_TTL_SECS),
    );

    Ok(WithHeaders::new(
        Redirect::to(Location::try_from(begin.auth_url)?),
        set_cookie(cookie),
    ))
}

/// Completes the Authorization Code + PKCE exchange, JIT-provisions or
/// looks up the user, mints a session, and redirects back into the web app.
///
/// Where an app began the sign-in, no session is minted and none is touched:
/// the answer is a page asking the user to confirm, and the session is the
/// app's to collect (see `POST /v1/auth/app/token`).
// Eleven parameters, and none of them is an argument in the sense the lint
// means. Nothing calls this function: Kynos resolves each parameter from the
// request or the context, and the list *is* the operation's declared contract --
// four extractors and seven injected dependencies. Collapsing them into a
// struct would hide the contract from the description without removing a single
// dependency. `expect` rather than `allow` so it reports itself if the
// signature ever shrinks below the threshold.
#[expect(
    clippy::too_many_arguments,
    reason = "each parameter is a declared extractor or injection, not a caller-supplied argument"
)]
#[kynos::get("/auth/callback", tag = Auth, operation_id = "oidcCallback")]
pub async fn oidc_callback(
    Query(query): Query<CallbackQuery>,
    Cookies(cookies): Cookies<AuthCookies>,
    Headers(headers): Headers<ClientHeaders>,
    forwarded: Forwarded,
    Inject(oidc_client): Inject<Arc<dyn OidcClient>>,
    Inject(pending_auth_store): Inject<Arc<dyn PendingAuthStore>>,
    Inject(app_login_store): Inject<Arc<dyn AppLoginStore>>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(user_repo): Inject<Arc<dyn UserRepository>>,
    Inject(config): Inject<OidcRuntimeConfig>,
    Inject(admin_log): Inject<Arc<dyn AdminLogRepository>>,
) -> Result<CallbackReply, LoginCallbackError> {
    // Every answer the callback gives but the confirmation page ends a sign-in,
    // so each is counted; the block is the handler's body, so no early return
    // can skip the count.
    let mut flow = LoginFlow::Browser;
    let flow_seen = &mut flow;
    let outcome = async move {
        let client = client_context(&headers, &forwarded);
        // Every refusal before the pending login is consumed is one any request
        // can produce, so it is logged here and kept out of the admin log (see
        // `record_sign_in`). Only a fixed reason is logged: every query parameter
        // here is the caller's to write.
        let invalid = |reason: &'static str, error: String| {
            tracing::warn!(
                method = SignInMethod::Browser.as_str(),
                ip = %client.ip,
                reason,
                "refused a browser sign-in callback"
            );
            error
        };

        if let Some(error) = query.error {
            let description = query.error_description.unwrap_or_default();
            let detail = invalid(
                "idp_error",
                format!("IdP returned error: {error} {description}"),
            );
            return Err(LoginCallbackError::LoginFailed(detail));
        }

        let state_cookie = cookies.login_state(config.cookie_secure).ok_or_else(|| {
            LoginCallbackError::AttemptInvalid(invalid(
                "attempt_invalid",
                "Missing state cookie".into(),
            ))
        })?;

        let query_state = query.state.ok_or_else(|| {
            LoginCallbackError::AttemptInvalid(invalid(
                "attempt_invalid",
                "Missing state parameter".into(),
            ))
        })?;

        // Constant time: the state cookie is a secret the browser holds, and
        // this is the one place it is compared in memory (issue #526).
        if !beam_auth::utils::opaque_token::matches(&query_state, state_cookie) {
            return Err(LoginCallbackError::AttemptInvalid(invalid(
                "attempt_invalid",
                "State mismatch between cookie and callback".into(),
            )));
        }

        let pending = pending_auth_store
            .consume(&query_state)
            .await
            .map_err(|e| LoginCallbackError::Internal(ServerFault::new(e)))?
            .ok_or_else(|| {
                LoginCallbackError::AttemptInvalid(invalid(
                    "attempt_invalid",
                    "Unknown, already-used, or expired login attempt".into(),
                ))
            })?;

        let method = if pending.app_challenge.is_some() {
            *flow_seen = LoginFlow::App;
            SignInMethod::App
        } else {
            SignInMethod::Browser
        };

        let Some(code) = query.code else {
            let detail = "Missing code parameter".to_owned();
            record_sign_in(
                admin_log.as_ref(),
                method,
                &client,
                SignInOutcome::Failed {
                    reason: "attempt_invalid",
                    error: Some(detail.clone()),
                },
            )
            .await;
            return Err(LoginCallbackError::AttemptInvalid(detail));
        };

        // Every exchange failure is the same failed login. A wrong nonce among
        // them: openidconnect's verifier reports it as a claims failure like any
        // other, so it needs no answer of its own.
        let identity = match oidc_client
            .exchange_code(
                &code,
                &pending.pkce_verifier,
                &pending.nonce,
                query.iss.as_deref(),
            )
            .await
        {
            Ok(identity) => identity,
            Err(e) => {
                let detail = format!("Login failed: {e}");
                record_sign_in(
                    admin_log.as_ref(),
                    method,
                    &client,
                    SignInOutcome::Failed {
                        reason: "verification_failed",
                        error: Some(detail.clone()),
                    },
                )
                .await;
                return Err(LoginCallbackError::LoginFailed(detail));
            }
        };

        if let Some(challenge) = pending.app_challenge {
            let user = match admit(&identity, user_repo.as_ref(), &config).await {
                Ok(user) => user,
                Err(e @ LoginError::AccountDisabled { user_id }) => {
                    record_sign_in(
                        admin_log.as_ref(),
                        method,
                        &client,
                        SignInOutcome::AccountDisabled { user_id },
                    )
                    .await;
                    return Err(LoginCallbackError::AccountDisabled(e.to_string()));
                }
                Err(LoginError::Internal(message)) => {
                    return Err(LoginCallbackError::Internal(ServerFault::new(message)));
                }
            };
            let ticket = await_confirmation(
                user.id,
                challenge,
                identity.provider_session(),
                app_login_store.as_ref(),
            )
            .await
            .map_err(|e| LoginCallbackError::Internal(ServerFault::new(e)))?;
            return Ok(CallbackReply::Confirm(confirmation_page(&user, &ticket)));
        }

        // A browser signing in again ends the session it already holds before
        // a new one is minted (issue #526). The new token is always freshly
        // generated, so a value planted in the cookie is never adopted; this
        // revokes it as well, so a session someone else planted -- or the one a
        // previous user of a shared browser left -- does not outlive the sign-in
        // that replaced it. Done before minting, so a store failure here is a
        // 500 that leaves nothing orphaned: the browser keeps its old cookie
        // and can try again.
        if let Some(previous) = cookies.session(config.cookie_secure) {
            session_store.delete(previous).await.map_err(|e| {
                session_store_failed();
                LoginCallbackError::Internal(ServerFault::new(format_args!(
                    "Failed to end the session this browser held before signing in: {e}"
                )))
            })?;
        }

        let minted = complete_login(
            &identity,
            &client,
            user_repo.as_ref(),
            session_store.as_ref(),
            &config,
        )
        .await;
        let MintedSession {
            token,
            user,
            absolute_ttl_secs,
        } = match minted {
            Ok(minted) => minted,
            Err(e @ LoginError::AccountDisabled { user_id }) => {
                record_sign_in(
                    admin_log.as_ref(),
                    method,
                    &client,
                    SignInOutcome::AccountDisabled { user_id },
                )
                .await;
                return Err(LoginCallbackError::AccountDisabled(e.to_string()));
            }
            Err(LoginError::Internal(message)) => {
                return Err(LoginCallbackError::Internal(ServerFault::new(message)));
            }
        };
        record_sign_in(
            admin_log.as_ref(),
            method,
            &client,
            SignInOutcome::SignedIn {
                user_id: user.id,
                is_admin: user.is_admin,
            },
        )
        .await;

        let cookie = build_cookie(
            session_cookie_name(config.cookie_secure),
            token,
            COOKIE_PATH,
            config.cookie_secure,
            Duration::from_secs(absolute_ttl_secs),
        );

        let redirect_path = pending.redirect_path.unwrap_or_else(|| "/".to_owned());

        Ok(CallbackReply::SignedIn(WithHeaders::new(
            Redirect::to(Location::try_from(format!(
                "{}{}",
                config.web_url, redirect_path
            ))?),
            set_cookie(cookie),
        )))
    }
    .await;

    match &outcome {
        Ok(CallbackReply::SignedIn(_)) => record_login(flow, LoginResult::Success),
        // Not over: the exchange counts it.
        Ok(CallbackReply::Confirm(_)) => {}
        Err(error) => record_login(flow, error.login_result()),
    }
    outcome
}

/// Starts a device login (RFC 8628) for a client that has no browser.
///
/// Asks the IdP for a device code, keeps it, and hands the client an opaque
/// handle plus the user code to display. The user approves on any other
/// device; the client polls `POST /v1/auth/device/token` meanwhile.
///
/// Answers 501 when the IdP does not offer the grant: the deployment still
/// signs browsers in, and a client with a browser falls back to that.
#[kynos::post("/auth/device", tag = Auth, operation_id = "startDeviceLogin")]
pub async fn start_device_login(
    Inject(oidc_client): Inject<Arc<dyn OidcClient>>,
    Inject(device_auth_store): Inject<Arc<dyn DeviceAuthStore>>,
) -> Result<WithHeaders<Json<DeviceLoginStart>, NoStore>, DeviceLoginStartError> {
    let started = oidc_client.begin_device_auth().await.map_err(|e| match e {
        OidcError::DeviceFlowUnsupported => DeviceLoginStartError::Unsupported(e.to_string()),
        other => DeviceLoginStartError::OidcUnavailable(ServerFault::new(format_args!(
            "OIDC login unavailable: {other}"
        ))),
    })?;

    let handle = generate_handle();
    let expires_in_secs = started.expires_in_secs.min(DEVICE_LOGIN_MAX_SECS);
    // An IdP that asks for no interval at all would switch the pacing off;
    // one second is the floor.
    let interval_secs = u32::try_from(started.interval_secs.max(1)).unwrap_or(u32::MAX);

    device_auth_store
        .create(&NewDeviceAuth {
            handle_hash: hash_handle(&handle),
            device_code: started.device_code,
            user_code: started.user_code.clone(),
            verification_uri: started.verification_uri.clone(),
            verification_uri_complete: started.verification_uri_complete.clone(),
            interval_secs,
            expires_in_secs,
        })
        .await
        .map_err(|e| {
            DeviceLoginStartError::Internal(ServerFault::new(format_args!(
                "Failed to start device login: {e}"
            )))
        })?;

    Ok(WithHeaders::new(
        Json(DeviceLoginStart {
            device_handle: handle,
            user_code: started.user_code,
            verification_uri: started.verification_uri,
            verification_uri_complete: started.verification_uri_complete,
            expires_in_secs,
            interval_secs,
        }),
        NoStore::new(),
    ))
}

/// Polls a device login once.
///
/// Each call reaches the IdP at most once, and not at all when it comes
/// sooner than the flow's interval allows -- that answers `slow_down` and
/// grows the interval, as RFC 8628 section 3.5 has the IdP do. On approval
/// the session is minted exactly as the browser callback mints it (same
/// admin claim, JIT provisioning, disabled gate, and expiry) and its opaque
/// value returned in the body, to be presented as the `__Host-beam_session`
/// cookie on every later request.
//
// Cookie, not `Authorization: Bearer`, because ADR-0017 (D151-3) makes the
// session cookie the one credential every client presents. That is a
// choice, not a Kynos gap: kynos 0.4.0's `Auth<AnyOf<(A, B)>>` declares
// alternative schemes (`security: [{A: []}, {B: []}]`) and authenticates with
// whichever the request carries. The decision was first taken when Kynos 0.3's
// `Auth<S>` could bind only one scheme. Accepting a bearer token now means
// changing that decision and declaring the alternative on every secured
// operation, not working around the framework.
//
// Nine parameters, for the reason `oidc_callback` gives: each is a declared
// extractor or injection, and nothing calls this function.
#[expect(
    clippy::too_many_arguments,
    reason = "each parameter is a declared extractor or injection, not a caller-supplied argument"
)]
#[kynos::post("/auth/device/token", tag = Auth, operation_id = "pollDeviceLogin")]
pub async fn poll_device_login(
    Headers(headers): Headers<ClientHeaders>,
    forwarded: Forwarded,
    Inject(oidc_client): Inject<Arc<dyn OidcClient>>,
    Inject(device_auth_store): Inject<Arc<dyn DeviceAuthStore>>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(user_repo): Inject<Arc<dyn UserRepository>>,
    Inject(config): Inject<OidcRuntimeConfig>,
    Inject(admin_log): Inject<Arc<dyn AdminLogRepository>>,
    Json(body): Json<DeviceLoginPoll>,
) -> Result<WithHeaders<DeviceLoginPollReply, NoStore>, DeviceLoginPollError> {
    let DeviceLoginPoll { device_handle } = body;
    let client = client_context(&headers, &forwarded);
    let failed = |reason: &'static str, error: String| {
        record_sign_in(
            admin_log.as_ref(),
            SignInMethod::Device,
            &client,
            SignInOutcome::Failed {
                reason,
                error: Some(error),
            },
        )
    };

    let outcome = poll_device_login_once(
        &device_handle,
        &client,
        oidc_client.as_ref(),
        device_auth_store.as_ref(),
        user_repo.as_ref(),
        session_store.as_ref(),
        &config,
    )
    .await;

    // A poll that is still waiting ends nothing; every other answer ends the
    // device's sign-in one way or the other.
    match &outcome {
        Ok(DevicePollOutcome::SignedIn(_)) => record_login(LoginFlow::Device, LoginResult::Success),
        Ok(DevicePollOutcome::AuthorizationPending { .. } | DevicePollOutcome::SlowDown { .. }) => {
        }
        Err(error) => record_login(LoginFlow::Device, device_login_result(error)),
    }

    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(e) => {
            let detail = e.to_string();
            return Err(match e {
                // A poll naming no open flow is one any request can make, so
                // it is logged here and kept out of the admin log (see
                // `record_sign_in`).
                DevicePollError::Invalid => {
                    tracing::warn!(
                        method = SignInMethod::Device.as_str(),
                        ip = %client.ip,
                        reason = "attempt_invalid",
                        "refused a poll of an unknown or finished device login"
                    );
                    DeviceLoginPollError::Invalid(detail)
                }
                DevicePollError::Expired => {
                    failed("expired", detail.clone()).await;
                    DeviceLoginPollError::Expired(detail)
                }
                DevicePollError::Denied => {
                    failed("denied", detail.clone()).await;
                    DeviceLoginPollError::Denied(detail)
                }
                DevicePollError::AccountDisabled { user_id } => {
                    record_sign_in(
                        admin_log.as_ref(),
                        SignInMethod::Device,
                        &client,
                        SignInOutcome::AccountDisabled { user_id },
                    )
                    .await;
                    DeviceLoginPollError::AccountDisabled(detail)
                }
                DevicePollError::LoginFailed(_) => {
                    failed("verification_failed", detail.clone()).await;
                    DeviceLoginPollError::LoginFailed(detail)
                }
                // The flow is kept for the next poll: nothing about it failed.
                DevicePollError::IdpUnavailable(_) => {
                    DeviceLoginPollError::OidcUnavailable(ServerFault::new(e))
                }
                DevicePollError::Internal(message) => {
                    DeviceLoginPollError::Internal(ServerFault::new(message))
                }
            });
        }
    };

    if let DevicePollOutcome::SignedIn(MintedSession { user, .. }) = &outcome {
        record_sign_in(
            admin_log.as_ref(),
            SignInMethod::Device,
            &client,
            SignInOutcome::SignedIn {
                user_id: user.id,
                is_admin: user.is_admin,
            },
        )
        .await;
    }

    let reply = match outcome {
        DevicePollOutcome::AuthorizationPending { interval_secs } => {
            DeviceLoginPollReply::Pending(DeviceLoginPending {
                status: DeviceLoginWait::AuthorizationPending,
                interval_secs,
            })
        }
        DevicePollOutcome::SlowDown { interval_secs } => {
            DeviceLoginPollReply::Pending(DeviceLoginPending {
                status: DeviceLoginWait::SlowDown,
                interval_secs,
            })
        }
        DevicePollOutcome::SignedIn(MintedSession {
            token,
            user,
            absolute_ttl_secs,
        }) => DeviceLoginPollReply::SignedIn(DeviceLoginComplete {
            session_token: token,
            session_expires_in_secs: absolute_ttl_secs,
            user: me_from(user),
        }),
    };

    Ok(WithHeaders::new(reply, NoStore::new()))
}

/// Returns the currently authenticated user (via the session cookie).
#[kynos::get("/me", tag = Auth, operation_id = "getCurrentUser")]
pub async fn oidc_me(
    auth: SessionAuth,
    Inject(user_repo): Inject<Arc<dyn UserRepository>>,
) -> Result<Json<CurrentUser>, CurrentUserError> {
    let user = user_repo
        .find_by_id(auth.user_id())
        .await
        .map_err(|e| CurrentUserError::Internal(ServerFault::new(e)))?
        .ok_or_else(|| CurrentUserError::AccountRemoved("User no longer exists".into()))?;

    Ok(Json(me_from(user)))
}

/// Logs out the current session (deletes it and clears the cookie).
///
/// Deliberately not `SessionAuth`-gated: signing out of a session that has
/// already expired should succeed rather than answer 401, so the cookie is read
/// directly and a miss is a no-op.
///
/// A store that fails to delete is a 500 that leaves the cookie alone (FR-109).
/// Answering 204 and clearing it would tell the client it had signed out while
/// the session stayed valid on the server; keeping the cookie lets it retry.
#[kynos::post("/logout", tag = Auth, operation_id = "logout")]
pub async fn oidc_logout(
    Cookies(cookies): Cookies<AuthCookies>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(config): Inject<OidcRuntimeConfig>,
) -> Result<WithHeaders<NoContent, SetCookieHeaders>, InternalError> {
    if let Some(token) = cookies.session(config.cookie_secure) {
        // Read first only to say whose session ended: a read that fails or
        // finds nothing still deletes, and the delete is what is reported.
        let user_id = match session_store.get(token).await {
            Ok(session) => session.map(|session| session.user_id),
            Err(_) => None,
        };
        session_store.delete(token).await.map_err(|e| {
            session_store_failed();
            InternalError::Internal(ServerFault::new(e))
        })?;
        if let Some(user_id) = user_id {
            tracing::info!(user_id, "signed out of one session");
        }
    }

    Ok(WithHeaders::new(
        NoContent,
        set_cookie(clearing_session_cookie(config.cookie_secure)),
    ))
}

/// Logs out every active session for the current user.
#[kynos::post("/logout-all", tag = Auth, operation_id = "logoutAll")]
pub async fn oidc_logout_all(
    auth: SessionAuth,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(config): Inject<OidcRuntimeConfig>,
) -> Result<WithHeaders<NoContent, SetCookieHeaders>, InternalError> {
    let revoked = session_store
        .delete_all_for_user(&auth.user_id().to_string())
        .await
        .map_err(|e| {
            session_store_failed();
            InternalError::Internal(ServerFault::new(e))
        })?;
    tracing::info!(
        user_id = %auth.user_id(),
        revoked,
        "signed out of every session"
    );

    Ok(WithHeaders::new(
        NoContent,
        set_cookie(clearing_session_cookie(config.cookie_secure)),
    ))
}

/// Lists every active session for the current user.
#[kynos::get("/sessions", tag = Auth, operation_id = "listSessions")]
pub async fn oidc_list_sessions(
    auth: SessionAuth,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
) -> Result<Json<SessionConnection>, InternalError> {
    let sessions = session_store
        .list_for_user(&auth.user_id().to_string())
        .await
        .map_err(|e| {
            session_store_failed();
            InternalError::Internal(ServerFault::new(e))
        })?;

    let summaries = sessions
        .into_iter()
        .map(|(id, data)| SessionSummary::from_store(id, data, auth.session().id))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| InternalError::Internal(ServerFault::new(e)))?;
    Ok(Json(SessionConnection {
        items: summaries,
        page_info: crate::models::PageInfo::complete(),
    }))
}

/// Names one of the current user's sessions, so they can tell their devices
/// apart. A session that does not exist, or is somebody else's, is the same
/// 404.
#[kynos::patch("/sessions/{id}", tag = Auth, operation_id = "renameSession")]
pub async fn rename_session(
    auth: SessionAuth,
    Path(path): Path<SessionPath>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Json(body): Json<SessionRename>,
) -> Result<NoContent, SessionRenameError> {
    let SessionRename { name } = body;
    let name = parse_session_name(&name).map_err(|e| SessionRenameError::ValidationFailed {
        errors: vec![crate::models::FieldError {
            pointer: "/name".to_owned(),
            detail: e.to_string(),
        }],
    })?;
    let renamed = session_store
        .rename(path.id, &auth.user_id().to_string(), &name)
        .await
        .map_err(|e| {
            session_store_failed();
            SessionRenameError::Internal(ServerFault::new(e))
        })?;
    if renamed {
        Ok(NoContent)
    } else {
        Err(SessionRenameError::SessionNotFound(
            "Session not found".to_owned(),
        ))
    }
}

/// Revokes a specific session by its listing id, scoped to the current user
/// (returns 404 for a session that doesn't exist or belongs to someone
/// else, never distinguishing the two).
#[kynos::delete("/sessions/{id}", tag = Auth, operation_id = "deleteSession")]
pub async fn oidc_delete_session(
    auth: SessionAuth,
    Path(path): Path<SessionPath>,
    Cookies(cookies): Cookies<AuthCookies>,
    Inject(session_store): Inject<Arc<dyn SessionStore>>,
    Inject(config): Inject<OidcRuntimeConfig>,
) -> Result<WithHeaders<NoContent, SetCookieHeaders>, SessionRevokeError> {
    let deleted = session_store
        .delete_by_id(path.id, &auth.user_id().to_string())
        .await
        .map_err(|e| {
            session_store_failed();
            SessionRevokeError::Internal(ServerFault::new(e))
        })?;

    if !deleted {
        return Err(SessionRevokeError::SessionNotFound(
            "Session not found".to_owned(),
        ));
    }
    tracing::info!(
        user_id = %auth.user_id(),
        session_id = %path.id,
        "revoked a session"
    );

    // Revoking the session the caller is currently using should also clear
    // their cookie, rather than leaving a dead cookie around.
    //
    // Whether that happened is decided by re-reading the caller's own token:
    // this used to compare the request cookie to a value *derived from that
    // same cookie* and so was always equal -- revoking any other device signed
    // the caller out of the one they were holding.
    let still_valid = match cookies.session(config.cookie_secure) {
        Some(token) => session_store
            .get(token)
            .await
            .map_err(|e| {
                session_store_failed();
                SessionRevokeError::Internal(ServerFault::new(e))
            })?
            .is_some(),
        None => false,
    };

    // 204 either way: whether revoking it also signed the caller out of this
    // device differs only in whether `Set-Cookie` is present. An empty group
    // writes no field, and the group declares `Set-Cookie` as not required, so
    // the description states that a client cannot count on it.
    let cookies = if still_valid {
        Vec::new()
    } else {
        vec![clearing_session_cookie(config.cookie_secure)]
    };

    Ok(WithHeaders::new(NoContent, SetCookieHeaders { cookies }))
}

#[cfg(test)]
#[path = "auth_tests.rs"]
pub(crate) mod auth_tests;

#[cfg(test)]
#[path = "session_tests.rs"]
mod session_tests;

#[cfg(test)]
#[path = "session_names_tests.rs"]
mod session_names_tests;

#[cfg(test)]
#[path = "device_login_tests.rs"]
mod device_login_tests;

#[cfg(test)]
#[path = "session_records_tests.rs"]
mod session_records_tests;

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn a_relative_path_is_kept() {
        assert_eq!(sanitize_redirect_path(Some("/library/42")), "/library/42");
    }

    /// Both of these are read as protocol-relative by some browsers, which
    /// would send the user to another origin carrying their session.
    #[test]
    fn a_protocol_relative_path_falls_back_to_root() {
        for hostile in ["//evil.example.com", "/\\evil.example.com"] {
            assert_eq!(sanitize_redirect_path(Some(hostile)), "/");
        }
    }

    #[test]
    fn an_absolute_url_falls_back_to_root() {
        assert_eq!(
            sanitize_redirect_path(Some("https://evil.example.com")),
            "/"
        );
        assert_eq!(sanitize_redirect_path(None), "/");
    }

    /// Neither can be a `Location` field value, so keeping either would fail
    /// the callback after the session is minted.
    #[test]
    fn a_control_character_or_trailing_whitespace_falls_back_to_root() {
        for unusable in ["/a ", "/a\t", "/a\r\nSet-Cookie: x=y", "/a\0", "/a\u{7f}b"] {
            assert_eq!(sanitize_redirect_path(Some(unusable)), "/", "{unusable:?}");
        }
    }

    /// An inner space is a field value, so it is not refused.
    #[test]
    fn an_inner_space_is_kept() {
        assert_eq!(sanitize_redirect_path(Some("/a b")), "/a b");
    }
}
