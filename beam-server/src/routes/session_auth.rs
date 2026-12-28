//! The cookie session schemes that both enforce and document authentication.
//!
//! Auth is the session cookie set by the OIDC login flow (see ADR-0003),
//! looked up via `SessionStore::get` and sliding the idle expiry forward on
//! activity. Taking [`SessionAuth`] in a handler signature is what puts the
//! requirement in the OpenAPI document: there is no second place to declare it,
//! so the enforcement and the description cannot disagree.
//!
//! The cookie has two names (ADR-0023). [`SESSION_COOKIE`] carries the
//! `__Host-` prefix, which a browser accepts only from this exact host, over
//! HTTPS, with `Path=/` and no `Domain` -- so a sibling subdomain cannot plant
//! one (cookie tossing, issue #539). Every deployment accepts it, and it is the
//! name a non-browser client presents. A deployment serving plain HTTP
//! (`BEAM_COOKIE_SECURE=false`) cannot set a `__Host-` cookie in a browser, so
//! it issues [`PLAIN_HTTP_SESSION_COOKIE`] instead, and only such a deployment
//! accepts that name: on an HTTPS deployment it is exactly the cookie a
//! sibling host could toss. Each name is its own documented scheme, and a
//! session operation requires either, so the document names both whatever the
//! configuration (ADR-0010).
//!
//! The four delivery operations also accept a [`MediaGrant`] (ADR-0022), a
//! signed URL for one file that a cast receiver or external player can fetch
//! without the cookie. They take [`DeliveryAuth`]; nothing else does.

use beam_auth::utils::session_store::{SessionData, SessionError, get_and_touch};
use kynos::error::rejection::AuthRejection;
use kynos::prelude::*;
use kynos::security::{
    Authenticates, Authenticator, Authorizer, Scope,
    auth::{Auth, Scoped, Scopes},
    requirement::{AnyOf, Either2, Either3},
};
use uuid::Uuid;

use crate::metrics::session_store_failed;
use crate::state::AppState;

/// The session cookie, under the name every deployment accepts and an HTTPS
/// deployment sets. The only session credential Beam issues; a [`MediaGrant`]
/// is a capability for one file, not a session.
pub const SESSION_COOKIE: &str = "__Host-beam_session";

/// The session cookie's name on a deployment serving plain HTTP
/// (`BEAM_COOKIE_SECURE=false`), which cannot set [`SESSION_COOKIE`] in a
/// browser because the `__Host-` prefix requires `Secure`. Refused by an HTTPS
/// deployment.
pub const PLAIN_HTTP_SESSION_COOKIE: &str = "beam_session";

/// The name the sign-in flow sets the session cookie under: the prefixed one
/// where the cookie is `Secure`, the plain one where it cannot be.
pub fn session_cookie_name(secure: bool) -> &'static str {
    if secure {
        SESSION_COOKIE
    } else {
        PLAIN_HTTP_SESSION_COOKIE
    }
}

/// The caller's identity, resolved from the session cookie.
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    /// The signed-in user's id, parsed once by [`SessionAuthenticator`] so no
    /// handler re-parses the session's stored string.
    pub user_id: Uuid,
    /// The session the cookie named.
    pub session: CallerSession,
}

/// Which session a caller is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerSession {
    pub id: Uuid,
    /// What its user knows it by.
    pub name: String,
    /// When it was signed in, in Unix seconds on the session store's clock.
    pub signed_in_at: i64,
}

impl From<SessionData> for CallerSession {
    fn from(session: SessionData) -> Self {
        Self {
            id: session.id,
            name: session.name,
            signed_in_at: session.created_at,
        }
    }
}

/// The [`SESSION_COOKIE`] cookie, as both a runtime check and a documented
/// scheme.
///
/// `components.securitySchemes` had no entry at all before this: the previous
/// implementation enforced the cookie in hand-written helpers that the OpenAPI
/// derivation could not see.
#[derive(SecurityScheme)]
#[security(
    api_key(in = "cookie", name = "__Host-beam_session"),
    name = "BeamSession",
    credential = AuthenticatedUser,
    scope = BeamScope,
    unavailable,
    description = "Opaque session cookie issued by the OIDC login flow (ADR-0003), \
                   or minted by the device authorization grant (ADR-0017) for a \
                   client to present itself. Accepted by every deployment, and the \
                   name a deployment served over HTTPS sets; a deployment serving \
                   plain HTTP sets `BeamSessionPlainHttp` instead (ADR-0023). \
                   Hashed at rest; never recoverable from the API."
)]
pub struct SessionCookie;

/// The [`PLAIN_HTTP_SESSION_COOKIE`] cookie: the same session, under the name a
/// deployment serving plain HTTP sets because it cannot set a `__Host-` cookie.
///
/// Its own scheme, rather than an undocumented alias of [`SessionCookie`], so
/// the document names every cookie the server reads without depending on
/// configuration (ADR-0010). [`PlainHttpSessionAuthenticator`] refuses it on
/// a deployment whose cookies are `Secure`.
#[derive(SecurityScheme)]
#[security(
    api_key(in = "cookie", name = "beam_session"),
    name = "BeamSessionPlainHttp",
    credential = AuthenticatedUser,
    scope = BeamScope,
    unavailable,
    description = "The `BeamSession` cookie under the name a deployment serving \
                   plain HTTP (`BEAM_COOKIE_SECURE=false`) sets, since a `__Host-` \
                   cookie requires `Secure` (ADR-0023). Accepted only by such a \
                   deployment: one served over HTTPS refuses it with a 401, because \
                   an unprefixed cookie is one a sibling host can plant. A client \
                   that presents a session itself should use `BeamSession`, which \
                   every deployment accepts."
)]
pub struct PlainHttpSessionCookie;

/// Either name of the session cookie, [`SessionCookie`] tried first.
pub type SessionCookies = AnyOf<(SessionCookie, PlainHttpSessionCookie)>;

/// Every scope a [`SessionCookie`] operation can demand.
///
/// Beam has exactly one privilege level above "signed in", so this is one
/// scope rather than a scope language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeamScope {
    /// The caller's user row has `is_admin` set.
    Admin,
}

impl Scope for BeamScope {
    fn name(&self) -> &'static str {
        match self {
            Self::Admin => "admin",
        }
    }
}

/// The scope set an admin-gated operation requires.
pub struct Admin;

impl Scopes for Admin {
    type Scope = BeamScope;
    const REQUIRED: &'static [BeamScope] = &[BeamScope::Admin];
    const FORBIDDEN_TYPE: Option<&'static str> = Some(ADMIN_REQUIRED);
}

/// The `type` of the 403 a signed-in non-administrator gets from an admin
/// operation.
///
/// Named because it is the 403 with the clearest next step -- admin is
/// recalculated only at sign-in -- and without a name it is indistinguishable
/// from the same-origin refusals. Declared through [`Admin`]'s
/// `FORBIDDEN_TYPE` and sent through `AuthRejection::forbidden_as`, which is
/// the pair Kynos reads for the document and the wire respectively.
pub const ADMIN_REQUIRED: &str = "https://beam.justinchung.net/reference/errors/#admin-required";

/// Convenience alias for the fourteen `/v1/admin/*` operations.
pub type AdminAuth = Scoped<SessionCookies, Admin>;

/// Convenience alias for an operation that needs any signed-in caller.
pub type SessionAuth = Auth<SessionCookies>;

/// The signed-in caller behind a [`SessionAuth`] or [`AdminAuth`], whichever
/// name of the cookie admitted them.
pub trait SessionCaller {
    /// The caller, whichever scheme resolved it: both name the same session.
    fn caller(&self) -> &AuthenticatedUser;

    /// The session's user.
    fn user_id(&self) -> Uuid {
        self.caller().user_id
    }

    /// The session itself.
    fn session(&self) -> &CallerSession {
        &self.caller().session
    }
}

fn either(credential: &Either2<AuthenticatedUser, AuthenticatedUser>) -> &AuthenticatedUser {
    match credential {
        Either2::First(user) | Either2::Second(user) => user,
    }
}

impl SessionCaller for SessionAuth {
    fn caller(&self) -> &AuthenticatedUser {
        either(&self.0)
    }
}

impl SessionCaller for AdminAuth {
    fn caller(&self) -> &AuthenticatedUser {
        either(&self.0)
    }
}

/// What a media grant authenticates: one file, on behalf of one user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantedFile {
    /// The user the grant was issued to, whose access policy still applies.
    pub user_id: Uuid,
    /// The session that asked for the grant, still live.
    pub session: CallerSession,
    /// The one file the grant may fetch.
    pub file_id: Uuid,
}

/// A signed, file-scoped media grant in the `grant` query parameter
/// (ADR-0022), for a client that holds no session cookie -- a cast receiver
/// or an external player handed a URL.
///
/// Accepted by the four delivery operations alone, through [`DeliveryAuth`];
/// every other operation names only [`SessionCookie`], so a grant opens no
/// part of the API. Its session and its user's `disabled` flag are read on
/// every use, so it declares the 503 those reads can fail with.
#[derive(SecurityScheme)]
#[security(
    api_key(in = "query", name = "grant"),
    name = "MediaGrant",
    credential = GrantedFile,
    unavailable,
    description = "Short-lived signature over one file, one user and one session, \
                   issued by `POST /v1/files/{file_id}/grant` (ADR-0022). Fetches \
                   that file's bytes and nothing else, under the user's access \
                   policy, and stops working when the session ends."
)]
pub struct MediaGrant;

/// The four delivery operations' requirement: the session cookie, under
/// either name, or a media grant for the file the path names.
///
/// The cookie is tried first, so a browser that has both is the session it
/// signed in as. Which file a grant names is checked by the operation, which
/// alone knows the path.
pub type DeliveryAuth = Auth<AnyOf<(SessionCookie, PlainHttpSessionCookie, MediaGrant)>>;

/// The caller of a delivery operation, whichever scheme admitted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryCaller<'a> {
    /// Who the caller acts for: whose access policy applies.
    pub user_id: Uuid,
    /// The session it presented, or that asked for its grant.
    pub session: &'a CallerSession,
    /// The one file a media grant names. `None` for a session, which may fetch
    /// any file its policy shows.
    granted: Option<Uuid>,
}

impl DeliveryCaller<'_> {
    /// Whether the caller may ask for `file_id` at all, before any policy: a
    /// grant names one file and is no credential for another.
    pub fn may_request(self, file_id: Uuid) -> bool {
        self.granted.is_none_or(|granted| granted == file_id)
    }
}

impl<'a> From<&'a DeliveryAuth> for DeliveryCaller<'a> {
    fn from(auth: &'a DeliveryAuth) -> Self {
        match &auth.0 {
            Either3::First(AuthenticatedUser { user_id, session })
            | Either3::Second(AuthenticatedUser { user_id, session }) => Self {
                user_id: *user_id,
                session,
                granted: None,
            },
            Either3::Third(GrantedFile {
                user_id,
                session,
                file_id,
            }) => Self {
                user_id: *user_id,
                session,
                granted: Some(*file_id),
            },
        }
    }
}

/// Verifies the session cookie against the store, and the admin scope against
/// the user row.
///
/// Zero-sized: everything it needs arrives as `context`, which is the
/// [`AppState`] the router was built with. That keeps the set of things Beam
/// can authenticate visible in one place instead of spread across handlers.
pub struct SessionAuthenticator;

static SESSION_AUTHENTICATOR: SessionAuthenticator = SessionAuthenticator;

impl Authenticates<SessionCookie> for AppState {
    type Authenticator = SessionAuthenticator;

    fn authenticator(&self) -> &Self::Authenticator {
        &SESSION_AUTHENTICATOR
    }
}

impl Authenticator<SessionCookie, AppState> for SessionAuthenticator {
    /// Resolves the cookie to a user, sliding the idle expiry forward: see
    /// [`resolve_session`].
    async fn authenticate(
        &self,
        presented: kynos::security::carrier::ApiKey,
        context: &AppState,
    ) -> Result<AuthenticatedUser, AuthRejection> {
        resolve_session::<SessionCookie>(&presented, context).await
    }
}

impl Authorizer<SessionCookie, AppState, BeamScope> for SessionAuthenticator {
    /// See [`authorize_session`].
    async fn authorize(
        &self,
        credential: &AuthenticatedUser,
        scopes: &[BeamScope],
        context: &AppState,
    ) -> Result<(), AuthRejection> {
        authorize_session::<SessionCookie>(credential, scopes, context).await
    }
}

/// Verifies the [`PLAIN_HTTP_SESSION_COOKIE`] name of the session cookie, on
/// a deployment that sets it.
///
/// Zero-sized for the reason [`SessionAuthenticator`] is.
pub struct PlainHttpSessionAuthenticator;

static PLAIN_HTTP_SESSION_AUTHENTICATOR: PlainHttpSessionAuthenticator =
    PlainHttpSessionAuthenticator;

impl Authenticates<PlainHttpSessionCookie> for AppState {
    type Authenticator = PlainHttpSessionAuthenticator;

    fn authenticator(&self) -> &Self::Authenticator {
        &PLAIN_HTTP_SESSION_AUTHENTICATOR
    }
}

impl Authenticator<PlainHttpSessionCookie, AppState> for PlainHttpSessionAuthenticator {
    /// As [`SessionAuthenticator`], on a deployment whose cookies are not
    /// `Secure`. One whose cookies are refuses the name with a 401 before
    /// reading the store: it never issues it, so an unprefixed cookie there is
    /// one another host planted (issue #539), and it must not sign the browser
    /// in as whoever planted it.
    async fn authenticate(
        &self,
        presented: kynos::security::carrier::ApiKey,
        context: &AppState,
    ) -> Result<AuthenticatedUser, AuthRejection> {
        if context.services.oidc_config.cookie_secure {
            tracing::debug!("refused an unprefixed session cookie on a Secure-cookie deployment");
            return Err(AuthRejection::unauthenticated());
        }
        resolve_session::<PlainHttpSessionCookie>(&presented, context).await
    }
}

impl Authorizer<PlainHttpSessionCookie, AppState, BeamScope> for PlainHttpSessionAuthenticator {
    /// See [`authorize_session`].
    async fn authorize(
        &self,
        credential: &AuthenticatedUser,
        scopes: &[BeamScope],
        context: &AppState,
    ) -> Result<(), AuthRejection> {
        authorize_session::<PlainHttpSessionCookie>(credential, scopes, context).await
    }
}

/// Resolves a presented session cookie to a user, sliding the idle expiry
/// forward. `S` is the scheme that read it, whose 503 a store failure is.
///
/// A *session store failure* is a 503: the authenticator could not tell
/// whether the cookie is valid, which is neither a 401 -- that would tell
/// a client to discard a session that may be fine -- nor the user the
/// cookie named. Both cookie schemes declare it (`unavailable`), so every
/// operation they guard documents the 503. The error is logged at `error`
/// level so an outage is visible in operations.
///
/// A session whose stored user id is not a UUID is a 401, never a
/// fallback id: every watched-state row is keyed by this value, so
/// resolving a malformed one to, say, the nil UUID would pool every
/// affected user's history and progress into one shared, unowned account.
/// Neither session store can hold one -- both parse the id before writing
/// -- so this is a corrupted session, logged at `error` level.
async fn resolve_session<S: kynos::security::SecurityScheme>(
    presented: &kynos::security::carrier::ApiKey,
    context: &AppState,
) -> Result<AuthenticatedUser, AuthRejection> {
    let idle_ttl_secs = context.config.session_idle_days * 24 * 60 * 60;

    let session = get_and_touch(
        context.services.session_store.as_ref(),
        presented.as_str(),
        idle_ttl_secs,
    )
    .await
    .map_err(|e| session_unavailable::<S>(&e))?
    .ok_or_else(AuthRejection::unauthenticated)?;

    let user_id = Uuid::parse_str(&session.user_id).map_err(|_| {
        tracing::error!(user_id = %session.user_id, "session carries an unparseable user id");
        AuthRejection::unauthenticated()
    })?;

    Ok(AuthenticatedUser {
        user_id,
        session: session.into(),
    })
}

/// The 503 of scheme `S` for a session store that could not be read.
fn session_unavailable<S: kynos::security::SecurityScheme>(error: &SessionError) -> AuthRejection {
    session_store_failed();
    tracing::error!(%error, "session store failed while authenticating");
    AuthRejection::unavailable::<S>()
}

/// Beam's only scope is `admin`, checked against the user row rather than
/// against anything carried in the credential -- a session outlives a
/// change to the flag, and the row is the truth.
///
/// A non-administrator is refused as [`ADMIN_REQUIRED`], which [`Admin`]
/// declares, so the 403 a client receives is the one the document names.
async fn authorize_session<S: kynos::security::SecurityScheme>(
    credential: &AuthenticatedUser,
    scopes: &[BeamScope],
    context: &AppState,
) -> Result<(), AuthRejection> {
    if !scopes.contains(&BeamScope::Admin) {
        return Ok(());
    }

    let user = context
        .services
        .user_repo
        .find_by_id(credential.user_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "user lookup failed while authorizing");
            AuthRejection::unavailable::<S>()
        })?
        .ok_or_else(AuthRejection::unauthenticated)?;

    if user.is_admin {
        Ok(())
    } else {
        Err(AuthRejection::forbidden_as(ADMIN_REQUIRED))
    }
}

/// Verifies a media grant's signature and expiry against the process's key
/// and clock.
///
/// Zero-sized for the reason [`SessionAuthenticator`] is.
pub struct MediaGrantAuthenticator;

static MEDIA_GRANT_AUTHENTICATOR: MediaGrantAuthenticator = MediaGrantAuthenticator;

impl Authenticates<MediaGrant> for AppState {
    type Authenticator = MediaGrantAuthenticator;

    fn authenticator(&self) -> &Self::Authenticator {
        &MEDIA_GRANT_AUTHENTICATOR
    }
}

impl Authenticator<MediaGrant, AppState> for MediaGrantAuthenticator {
    /// A grant this process signed, whose expiry has not passed on the
    /// injected clock, whose session is still live, and whose user exists and
    /// is not disabled; anything else is a 401, whichever check refused it.
    ///
    /// Both rows are read on every use, so whatever ends the session -- signing
    /// out, revoking it, disabling the account -- ends what it lent out, rather
    /// than leaving a receiver fetching for the rest of the grant's lifetime.
    /// Reading the session is not activity: a receiver playing alone does not
    /// keep it from lapsing. A *store failure* is a 503, for the reason one is
    /// in [`SessionAuthenticator`].
    ///
    /// The reason is logged at `debug`, never the grant: a grant read from a
    /// log can be presented again until it expires.
    async fn authenticate(
        &self,
        presented: kynos::security::carrier::ApiKey,
        context: &AppState,
    ) -> Result<GrantedFile, AuthRejection> {
        let claims = context
            .media_grants()
            .verify(presented.as_str(), context.clock().now())
            .map_err(|refused| {
                tracing::debug!(%refused, "media grant refused");
                AuthRejection::unauthenticated()
            })?;

        let session = context
            .services
            .session_store
            .get_by_id(claims.session_id)
            .await
            .map_err(|e| session_unavailable::<MediaGrant>(&e))?
            .ok_or_else(|| {
                tracing::debug!(user_id = %claims.user_id, "media grant of an ended session refused");
                AuthRejection::unauthenticated()
            })?;
        let user = context
            .services
            .user_repo
            .find_by_id(claims.user_id)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "user lookup failed while verifying a media grant");
                AuthRejection::unavailable::<MediaGrant>()
            })?;
        match user {
            Some(user) if !user.disabled => {}
            Some(_) => {
                tracing::debug!(user_id = %claims.user_id, "media grant of a disabled user refused");
                return Err(AuthRejection::unauthenticated());
            }
            None => {
                tracing::debug!(user_id = %claims.user_id, "media grant of an unknown user refused");
                return Err(AuthRejection::unauthenticated());
            }
        }

        Ok(GrantedFile {
            user_id: claims.user_id,
            session: session.into(),
            file_id: claims.file_id,
        })
    }
}
