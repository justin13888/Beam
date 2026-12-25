//! The authentication state machine.
//!
//! The core never speaks OIDC. `beam-server` is a confidential client in the
//! backend-for-frontend pattern ([ADR-0003]) and FR-107 is explicit that a
//! client must not invoke an OIDC library of its own, so the whole exchange
//! happens server-side and the client's only credential is the opaque
//! session cookie, presented as `__Host-beam_session` (ADR-0023).
//!
//! There are three ways to obtain that value:
//!
//! - The **device authorization grant** ([ADR-0017]) needs no browser: the
//!   server starts it, the user approves on another device, and polling hands
//!   the value back in a response body --
//!   `BeamClient::start_device_login`/`poll_device_login`.
//! - The **system browser** ([ADR-0024]) signs in and opens the app with a
//!   single-use code, exchanged for the value together with a verifier only
//!   this device has -- `BeamClient::start_browser_login`/
//!   `complete_browser_login`.
//! - An **in-app browser**, for a server too old for that or trusted by its
//!   certificate's fingerprint, which the system browser would refuse. The
//!   cookie is lifted from its jar -- the foreign side's job.
//!
//! Whichever it is, everything after "a credential was obtained" is here, and
//! is a pure state machine so it can be tested exhaustively without a network
//! or a browser.
//!
//! [ADR-0003]: ../../../docs/architecture/decisions/ADR-0003-oidc-bff-auth.md
//! [ADR-0017]: ../../../docs/architecture/decisions/ADR-0017-device-authorization-grant.md
//! [ADR-0024]: ../../../docs/architecture/decisions/ADR-0024-system-browser-sign-in.md

/// Who is signed in to one server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UserSummary {
    /// The user's identifier.
    pub id: String,
    /// Display name, as the identity provider supplied it.
    pub display_name: String,
    /// Email, where the provider supplied one.
    pub email: Option<String>,
    /// Whether this user holds the admin role. Resolved by the server from an
    /// ID-token claim on every login and never settable by the client.
    pub is_admin: bool,
    /// Avatar URL, where the provider supplied one.
    pub avatar_url: Option<String>,
}

/// What to show while a device login waits for the user ([ADR-0017]).
///
/// [ADR-0017]: ../../../docs/architecture/decisions/ADR-0017-device-authorization-grant.md
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeviceLoginPrompt {
    /// The opaque handle to poll with. A secret: it is good for one session.
    pub device_handle: String,
    /// The code the user enters at `verification_uri`.
    pub user_code: String,
    /// Where the user approves, on any device with a browser.
    pub verification_uri: String,
    /// `verification_uri` with the code filled in, where the provider offers
    /// one -- suitable for a QR code.
    pub verification_uri_complete: Option<String>,
    /// How long the user has to approve, in seconds.
    pub expires_in_secs: u64,
    /// How long to wait before the first poll, in seconds.
    pub interval_secs: u32,
}

/// Where a device login stands after one poll.
///
/// The terminal failures -- denied, expired, an ended flow, a disabled
/// account -- are errors rather than steps, because each ends the flow.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceLoginStep {
    /// Not approved yet. Wait `interval_secs` before polling again.
    Waiting {
        /// The wait before the next poll, in seconds. It only ever grows.
        interval_secs: u32,
        /// Whether the server asked for a slower pace.
        slow_down: bool,
    },
    /// Approved: the session is installed and persisted.
    SignedIn {
        /// Who the server says this is.
        user: UserSummary,
    },
}

/// A sign-in the system browser finished ([ADR-0024]).
///
/// Names its server because the app may have been closed while the browser was
/// in front, and no longer know which one it was adding.
///
/// [ADR-0024]: ../../../docs/architecture/decisions/ADR-0024-system-browser-sign-in.md
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BrowserSignIn {
    /// The server now signed in to.
    pub server_id: String,
    /// Who the server says this is.
    pub user: UserSummary,
}

/// The authentication state of one server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SessionState {
    /// No credential, and none being obtained.
    LoggedOut,
    /// The in-app browser is open and the flow is in progress.
    AwaitingLogin,
    /// A cookie the server confirmed, either just now or at the sign-in that
    /// stored it.
    ///
    /// A cookie restored at a cold start is in this state without a request:
    /// it carries the identity the server confirmed when it was stored, and
    /// the first `401` on it moves to [`SessionState::Expired`]. That is what
    /// keeps app start off the network.
    Authenticated {
        /// Who the server says this is.
        user: UserSummary,
    },
    /// A credential existed and the server has since rejected it.
    Expired,
}

/// Something that happened to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// The user began signing in.
    LoginStarted,
    /// A session credential was obtained: lifted from the in-app
    /// browser, or issued by a device login.
    CookieCaptured,
    /// `GET /v1/me` confirmed the cookie.
    IdentityConfirmed(Box<UserSummary>),
    /// `GET /v1/me` rejected the cookie.
    IdentityRejected,
    /// Any request observed a 401 with a session in place.
    UnauthorizedObserved,
    /// The user signed out.
    LogoutRequested,
    /// A stored cookie was found at startup, with the identity the server
    /// confirmed when it was stored.
    StoredSessionRestored(Box<UserSummary>),
}

/// A side effect the caller must perform after a transition.
///
/// Returned rather than performed so the machine stays pure: every transition
/// is a value comparison in a test, with no storage or network involved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEffect {
    /// Write the captured cookie to secret storage.
    PersistCookie,
    /// Delete the stored cookie.
    ClearCookie,
    /// Register the cookie as the generated client's `BeamSession`
    /// credential (`true`), or withdraw it so secured requests are refused
    /// before they are sent (`false`).
    InstallCookie(bool),
    /// Call `GET /v1/me`.
    VerifyIdentity,
    /// Best-effort `POST /v1/logout`.
    RevokeRemoteSession,
    /// Tell the foreign side the state changed.
    NotifyObserver,
}

/// Apply an event to a state.
///
/// Total and side-effect free: every state/event pair has an answer, and an
/// event that does not apply leaves the state untouched rather than panicking
/// -- a 401 racing a sign-out is ordinary, not exceptional.
#[must_use]
pub fn transition(state: &SessionState, event: SessionEvent) -> (SessionState, Vec<SessionEffect>) {
    use SessionEffect as Effect;
    use SessionEvent as Event;
    use SessionState as State;

    match (state, event) {
        // Starting a login is valid from anywhere: the user may be retrying
        // after an expiry or a rejection.
        (_, Event::LoginStarted) => (State::AwaitingLogin, vec![Effect::NotifyObserver]),

        (State::AwaitingLogin, Event::CookieCaptured) => (
            State::AwaitingLogin,
            vec![Effect::InstallCookie(true), Effect::VerifyIdentity],
        ),

        // Only a sign-in in progress is confirmed. A confirmation landing
        // after the user signed out, or after the login was abandoned, is the
        // answer to a request nobody is waiting for any more; honouring it
        // would sign the device back in behind the user's back.
        (State::AwaitingLogin, Event::IdentityConfirmed(user)) => (
            State::Authenticated { user: *user },
            vec![Effect::PersistCookie, Effect::NotifyObserver],
        ),

        // A cookie the server will not accept is worse than no cookie: it
        // would make every later request fail in a way the user cannot see.
        (_, Event::IdentityRejected) => (
            State::LoggedOut,
            vec![
                Effect::InstallCookie(false),
                Effect::ClearCookie,
                Effect::NotifyObserver,
            ],
        ),

        // Only meaningful while authenticated. Observing a 401 when already
        // logged out is a late response from a cancelled request.
        (State::Authenticated { .. }, Event::UnauthorizedObserved) => (
            State::Expired,
            vec![
                Effect::InstallCookie(false),
                Effect::ClearCookie,
                Effect::NotifyObserver,
            ],
        ),

        (_, Event::LogoutRequested) => (
            State::LoggedOut,
            vec![
                Effect::RevokeRemoteSession,
                Effect::InstallCookie(false),
                Effect::ClearCookie,
                Effect::NotifyObserver,
            ],
        ),

        // Restoring optimistically avoids a blocking /me on every cold start;
        // the first real request either confirms it or drives Expired.
        (State::LoggedOut | State::Expired, Event::StoredSessionRestored(user)) => (
            State::Authenticated { user: *user },
            vec![Effect::InstallCookie(true), Effect::NotifyObserver],
        ),

        // Anything else is a stale or out-of-order event; ignore it.
        (current, _) => (current.clone(), Vec::new()),
    }
}

/// Told when the server list the foreign side shows has changed.
///
/// One callback for every way it changes -- a sign-in completing, a sign-out,
/// a `401` expiring a session on any call, a server added, removed or
/// selected -- so no client has to catch errors and re-read the list to find
/// out, and Android and Apple cannot drift apart in how they do it (ADR-0012).
///
/// Called synchronously, on whichever thread finished the change, while the
/// core holds the lock that keeps announcements in order. An implementation
/// hands the list off (a `tryEmit`, a main-queue dispatch) and returns: it
/// must not block, and must not call [`crate::ffi::BeamClient::set_session_observer`]
/// from inside the callback.
#[uniffi::export(with_foreign)]
pub trait SessionObserver: Send + Sync {
    /// Every known server, as [`crate::ffi::BeamClient::list_servers`] now
    /// answers.
    fn on_sessions_changed(&self, servers: Vec<crate::ffi::ServerSummary>);
}

/// The registered [`SessionObserver`], and what it was last told.
///
/// Announcing is "tell the observer if the list differs from the last one it
/// saw", not "tell it on every transition". Several steps of one operation
/// each touch the list -- adding a server installs and then selects it -- and
/// many transitions change nothing visible: a second `401` on a session
/// already expired, a sign-in the server rejected from signed out. Comparing
/// against what was announced is what makes each change arrive exactly once.
#[derive(Default)]
pub(crate) struct SessionAnnouncer(std::sync::Mutex<AnnouncerSlot>);

#[derive(Default)]
struct AnnouncerSlot {
    observer: Option<std::sync::Arc<dyn SessionObserver>>,
    announced: Option<Vec<crate::ffi::ServerSummary>>,
}

impl SessionAnnouncer {
    /// The slot, even if a callback panicked while holding it: what it holds
    /// is replaced wholesale, never left half-written.
    fn slot(&self) -> std::sync::MutexGuard<'_, AnnouncerSlot> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Make `observer` the one told of changes, replacing any before it.
    ///
    /// Nothing is announced now; the next change is announced in full, since
    /// this observer has been told nothing yet.
    pub(crate) fn register(&self, observer: std::sync::Arc<dyn SessionObserver>) {
        let mut slot = self.slot();
        slot.observer = Some(observer);
        slot.announced = None;
    }

    /// Tell the observer the list `current` reads, if it differs from the
    /// last one it was told.
    ///
    /// `current` is read, compared and delivered under one lock, so two
    /// changes finishing on different threads are announced in the order the
    /// list actually took -- the last list delivered is always the latest.
    pub(crate) fn announce(&self, current: impl FnOnce() -> Vec<crate::ffi::ServerSummary>) {
        let mut slot = self.slot();
        let Some(observer) = slot.observer.clone() else {
            return;
        };
        let servers = current();
        if slot.announced.as_ref() == Some(&servers) {
            return;
        }
        slot.announced = Some(servers.clone());
        observer.on_sessions_changed(servers);
    }
}

impl std::fmt::Debug for SessionAnnouncer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let registered = self.slot().observer.is_some();
        formatter
            .debug_struct("SessionAnnouncer")
            .field("registered", &registered)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> UserSummary {
        UserSummary {
            id: "u1".to_owned(),
            display_name: "Viewer".to_owned(),
            email: Some("viewer@beam.localhost".to_owned()),
            is_admin: false,
            avatar_url: None,
        }
    }

    #[test]
    fn the_happy_path_runs_logged_out_to_authenticated() {
        let (state, _) = transition(&SessionState::LoggedOut, SessionEvent::LoginStarted);
        assert_eq!(state, SessionState::AwaitingLogin);

        let (state, effects) = transition(&state, SessionEvent::CookieCaptured);
        assert_eq!(state, SessionState::AwaitingLogin);
        assert!(effects.contains(&SessionEffect::VerifyIdentity));
        assert!(effects.contains(&SessionEffect::InstallCookie(true)));

        let (state, effects) =
            transition(&state, SessionEvent::IdentityConfirmed(Box::new(user())));
        assert_eq!(state, SessionState::Authenticated { user: user() });
        assert!(
            effects.contains(&SessionEffect::PersistCookie),
            "the cookie is only persisted once the server has confirmed it"
        );
    }

    #[test]
    fn a_cookie_the_server_rejects_is_discarded_rather_than_kept() {
        // Keeping it would make every later request fail invisibly.
        let (state, effects) =
            transition(&SessionState::AwaitingLogin, SessionEvent::IdentityRejected);
        assert_eq!(state, SessionState::LoggedOut);
        assert!(effects.contains(&SessionEffect::ClearCookie));
        assert!(effects.contains(&SessionEffect::InstallCookie(false)));
    }

    #[test]
    fn a_401_while_authenticated_expires_the_session() {
        let authenticated = SessionState::Authenticated { user: user() };
        let (state, effects) = transition(&authenticated, SessionEvent::UnauthorizedObserved);
        assert_eq!(state, SessionState::Expired);
        assert!(effects.contains(&SessionEffect::ClearCookie));
        assert!(effects.contains(&SessionEffect::NotifyObserver));
    }

    #[test]
    fn a_401_when_already_logged_out_changes_nothing() {
        // A late response from a request cancelled during sign-out is
        // ordinary, and must not clobber a sign-in already in progress.
        let (state, effects) = transition(
            &SessionState::AwaitingLogin,
            SessionEvent::UnauthorizedObserved,
        );
        assert_eq!(state, SessionState::AwaitingLogin);
        assert!(effects.is_empty());
    }

    #[test]
    fn logging_out_revokes_remotely_and_clears_locally() {
        let authenticated = SessionState::Authenticated { user: user() };
        let (state, effects) = transition(&authenticated, SessionEvent::LogoutRequested);
        assert_eq!(state, SessionState::LoggedOut);
        assert!(effects.contains(&SessionEffect::RevokeRemoteSession));
        assert!(effects.contains(&SessionEffect::ClearCookie));
    }

    #[test]
    fn local_state_is_cleared_even_if_the_remote_revoke_is_only_best_effort() {
        // The effect is requested, but the state has already moved: a user who
        // taps sign out with no signal is still signed out on this device.
        let (state, _) = transition(
            &SessionState::Authenticated { user: user() },
            SessionEvent::LogoutRequested,
        );
        assert_eq!(state, SessionState::LoggedOut);
    }

    #[test]
    fn a_stored_session_is_restored_optimistically_without_a_round_trip() {
        // Avoids a blocking /me on every cold start; the first real request
        // either confirms it or drives Expired.
        let (state, effects) = transition(
            &SessionState::LoggedOut,
            SessionEvent::StoredSessionRestored(Box::new(user())),
        );
        assert_eq!(state, SessionState::Authenticated { user: user() });
        assert!(effects.contains(&SessionEffect::InstallCookie(true)));
        assert!(
            !effects.contains(&SessionEffect::VerifyIdentity),
            "restoring must not block startup on a network round trip"
        );
    }

    #[test]
    fn a_login_can_be_started_from_every_state() {
        for start in [
            SessionState::LoggedOut,
            SessionState::AwaitingLogin,
            SessionState::Authenticated { user: user() },
            SessionState::Expired,
        ] {
            let (state, _) = transition(&start, SessionEvent::LoginStarted);
            assert_eq!(state, SessionState::AwaitingLogin);
        }
    }

    #[test]
    fn a_late_identity_confirmation_after_logout_does_not_sign_in() {
        // The user signed out while `/v1/me` was in flight. Its answer is
        // for a sign-in that no longer exists.
        let (state, effects) = transition(
            &SessionState::LoggedOut,
            SessionEvent::IdentityConfirmed(Box::new(user())),
        );
        assert_eq!(state, SessionState::LoggedOut);
        assert!(
            !effects.contains(&SessionEffect::PersistCookie),
            "a cookie the user signed out of is not stored again"
        );

        let (state, _) = transition(
            &SessionState::Expired,
            SessionEvent::IdentityConfirmed(Box::new(user())),
        );
        assert_eq!(state, SessionState::Expired);
    }

    #[test]
    fn every_state_and_event_pair_keeps_the_credential_invariants() {
        // The machine is total by construction; this pins that it stays so,
        // and that no pair breaks the rules the façade's effects rely on.
        let states = [
            SessionState::LoggedOut,
            SessionState::AwaitingLogin,
            SessionState::Authenticated { user: user() },
            SessionState::Expired,
        ];
        let events = [
            SessionEvent::LoginStarted,
            SessionEvent::CookieCaptured,
            SessionEvent::IdentityConfirmed(Box::new(user())),
            SessionEvent::IdentityRejected,
            SessionEvent::UnauthorizedObserved,
            SessionEvent::LogoutRequested,
            SessionEvent::StoredSessionRestored(Box::new(user())),
        ];
        for state in &states {
            for event in &events {
                let (next, effects) = transition(state, event.clone());
                let case = format!("{state:?} + {event:?} -> {next:?}");
                // A stored cookie deleted while the client still sends it is
                // the rejected credential going out on every later call.
                if effects.contains(&SessionEffect::ClearCookie) {
                    assert!(
                        effects.contains(&SessionEffect::InstallCookie(false)),
                        "clearing the cookie withdraws it too: {case}"
                    );
                }
                // A cookie is only ever put on the client by a sign-in in
                // progress or a session that counts as signed in.
                if effects.contains(&SessionEffect::InstallCookie(true)) {
                    assert!(
                        matches!(
                            next,
                            SessionState::AwaitingLogin | SessionState::Authenticated { .. }
                        ),
                        "a cookie is installed only into a usable session: {case}"
                    );
                }
                // `Expired` and `LoggedOut` are never entered with a cookie
                // left on the client.
                if matches!(next, SessionState::Expired | SessionState::LoggedOut)
                    && !matches!(state, SessionState::Expired | SessionState::LoggedOut)
                {
                    assert!(
                        effects.contains(&SessionEffect::InstallCookie(false)),
                        "leaving a session withdraws its cookie: {case}"
                    );
                }
                // Only a sign-in in progress or a stored session reaches
                // `Authenticated` from somewhere else.
                if matches!(next, SessionState::Authenticated { .. })
                    && !matches!(state, SessionState::Authenticated { .. })
                {
                    assert!(
                        matches!(
                            (state, event),
                            (
                                SessionState::AwaitingLogin,
                                SessionEvent::IdentityConfirmed(_)
                            ) | (
                                SessionState::LoggedOut | SessionState::Expired,
                                SessionEvent::StoredSessionRestored(_)
                            )
                        ),
                        "nothing else signs a device in: {case}"
                    );
                }
            }
        }
    }
}
