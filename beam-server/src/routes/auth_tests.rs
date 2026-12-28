//! Subcutaneous tests for the OIDC BFF endpoints (ADR-0003).
//!
//! These drive the seven real handlers in [`crate::routes::auth`] through
//! Kynos's in-process `TestClient` over a real `AppState`, with a
//! `FakeOidcClient` and the in-memory stores below the trait line -- no IdP,
//! no Postgres, no listener (NFR-201).
//!
//! Two things moved with the framework and are worth knowing when reading
//! these. The routes now carry their production paths (`/v1/auth/login`,
//! `/v1/me`, ...) rather than the bare `/login`, `/me` the Salvo sub-router
//! mounted, because a Kynos route declares its own path. And the injected
//! dependencies arrive by *type* from the state, so the harness swaps them by
//! building an `AppServices` rather than by stacking `affix_state` hoops.

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use beam_auth::utils::models::User;
    use beam_auth::utils::oidc::fake::FakeOidcClient;
    use beam_auth::utils::oidc::{OidcClient, OidcIdentity};
    use beam_auth::utils::oidc_config::OidcRuntimeConfig;
    use beam_auth::utils::pending_auth_store::PendingAuthStore;
    use beam_auth::utils::pending_auth_store::in_memory::InMemoryPendingAuthStore;
    use beam_auth::utils::repository::UserRepository;
    use beam_auth::utils::repository::in_memory::{
        FailingUserRepository, InMemoryUserRepository, UserRepositoryOperation,
    };
    use beam_auth::utils::session_store::in_memory::{
        FailingSessionStore, InMemorySessionStore, SessionStoreOperation,
    };
    use beam_auth::utils::session_store::{SessionData, SessionError, SessionStore};
    use beam_domain::services::TestClock;
    use kynos::http::StatusCode;
    use kynos::prelude::*;
    use kynos::test::{TestClient, TestResponse};
    use serde_json::{Value, json};

    pub(crate) use crate::routes::auth::STATE_COOKIE;
    use crate::routes::auth::{PLAIN_HTTP_STATE_COOKIE, state_cookie_name};
    use crate::routes::auth::{
        oidc_callback, oidc_delete_session, oidc_list_sessions, oidc_login, oidc_logout,
        oidc_logout_all, oidc_me,
    };
    use crate::routes::session_auth::{
        PLAIN_HTTP_SESSION_COOKIE, SESSION_COOKIE, session_cookie_name,
    };
    use crate::routes::test_support::make_app_state;
    use crate::services::health::InMemoryDependencyProbe;
    use crate::state::{AppServices, AppState};
    use beam_domain::repositories::AdminLogRepository;

    /// Default runtime config for the harness: admin is bound to a `groups`
    /// claim containing `beam-admin`, mirroring a typical Dex/Keycloak setup.
    ///
    /// `Secure` cookies, as a deployment served over HTTPS has, so the
    /// cookies are the `__Host-` ones a production browser holds; the
    /// plain-HTTP names are exercised where a test turns it off.
    pub(crate) fn test_config() -> OidcRuntimeConfig {
        OidcRuntimeConfig {
            web_url: "http://localhost:5173".to_string(),
            cookie_secure: true,
            admin_claim: Some("groups".to_string()),
            admin_value: Some("beam-admin".to_string()),
            session_idle_days: 14,
            session_max_days: 60,
        }
    }

    pub(crate) fn identity(email: &str, verified: bool) -> OidcIdentity {
        OidcIdentity {
            issuer: "https://dex.test".to_string(),
            subject: "subj-1".to_string(),
            email: Some(email.to_string()),
            email_verified: verified,
            name: Some("Test User".to_string()),
            picture: Some("https://dex.test/avatar.png".to_string()),
            // No admin-granting claim by default.
            claims: json!({}),
        }
    }

    /// A `(issuer, subject)` = `(https://dex.test, subj-1)` identity whose
    /// released claim set is fully caller-supplied, for admin-evaluation tests.
    pub(crate) fn identity_with_claims(claims: Value) -> OidcIdentity {
        OidcIdentity {
            claims,
            ..identity("user@example.com", true)
        }
    }

    /// Full control over the claims a fake IdP releases, for cases the terse
    /// `identity` helper can't express: a missing email claim, or a specific
    /// `(issuer, subject)` pair.
    pub(crate) fn identity_with(
        issuer: &str,
        subject: &str,
        email: Option<&str>,
        name: Option<&str>,
    ) -> OidcIdentity {
        OidcIdentity {
            issuer: issuer.to_string(),
            subject: subject.to_string(),
            email: email.map(str::to_string),
            email_verified: email.is_some(),
            name: name.map(str::to_string),
            picture: None,
            claims: json!({}),
        }
    }

    pub(crate) struct Harness {
        pub(crate) client: TestClient<AppState>,
        pub(crate) oidc_client: Arc<FakeOidcClient>,
        pub(crate) user_repo: Arc<InMemoryUserRepository>,
        // A trait object, so a test can put a `FailingSessionStore` under the
        // same router and drive a handler's storage-failure path.
        pub(crate) session_store: Arc<dyn SessionStore>,
        /// The pending-login store's clock: it moves only when a test
        /// advances it, so a login attempt's expiry is reached without
        /// waiting for it.
        pending_clock: Arc<TestClock>,
        /// The admin log the handlers record sign-in outcomes in.
        admin_log: Arc<dyn AdminLogRepository>,
    }

    pub(crate) fn make_harness(oidc_client: FakeOidcClient) -> Harness {
        make_harness_with_repo(oidc_client, Arc::new(InMemoryUserRepository::default()))
    }

    /// Builds a harness around a caller-supplied user repository, so several
    /// harnesses (e.g. two different issuers) can provision into the *same*
    /// store and assertions can span both logins.
    pub(crate) fn make_harness_with_repo(
        oidc_client: FakeOidcClient,
        user_repo: Arc<InMemoryUserRepository>,
    ) -> Harness {
        make_harness_full(oidc_client, user_repo, test_config())
    }

    /// As [`make_harness_with_repo`], but with a caller-supplied runtime config
    /// -- for exercising different admin-claim configurations.
    fn make_harness_full(
        oidc_client: FakeOidcClient,
        user_repo: Arc<InMemoryUserRepository>,
        config: OidcRuntimeConfig,
    ) -> Harness {
        make_harness_sharing_store(
            oidc_client,
            user_repo,
            Arc::new(InMemorySessionStore::default()),
            config,
        )
    }

    /// As [`make_harness_full`], but joins an existing session store.
    ///
    /// `FakeOidcClient` returns one fixed identity, so "two different users"
    /// means two routers with two clients -- which by default would also mean
    /// two isolated session stores, and then a cross-account revocation test
    /// would pass for the wrong reason.
    ///
    /// The auth dependencies are swapped by rebuilding [`AppServices`] on top
    /// of the shared stub state rather than by injecting them per route:
    /// `Inject<T>` resolves against the router's context, so the state *is* the
    /// injection point now. Every service this suite never touches is carried
    /// over from `test_support`'s stubs unchanged.
    pub(crate) fn make_harness_sharing_store(
        oidc_client: FakeOidcClient,
        user_repo: Arc<InMemoryUserRepository>,
        session_store: Arc<dyn SessionStore>,
        config: OidcRuntimeConfig,
    ) -> Harness {
        make_harness_behind(
            oidc_client,
            user_repo,
            session_store,
            config,
            |_server_config| {},
        )
    }

    /// As [`make_harness_sharing_store`], with the router's trusted-proxy
    /// policy taken from a `ServerConfig` `adjust` writes -- through
    /// `ServerConfig::trusted_proxy_policy`, the mapping `main` applies.
    pub(crate) fn make_harness_behind(
        oidc_client: FakeOidcClient,
        user_repo: Arc<InMemoryUserRepository>,
        session_store: Arc<dyn SessionStore>,
        config: OidcRuntimeConfig,
        adjust: impl FnOnce(&mut crate::config::ServerConfig),
    ) -> Harness {
        let user_repo_dyn: Arc<dyn UserRepository> = user_repo.clone();
        build_harness(
            oidc_client,
            user_repo,
            user_repo_dyn,
            session_store,
            config,
            adjust,
        )
    }

    /// A harness whose handlers reach `users` for every account lookup --
    /// a [`FailingUserRepository`], to drive a handler's storage-failure
    /// path. The harness's own `user_repo` is a separate empty store that
    /// nothing reads.
    fn make_harness_over_users(
        oidc_client: FakeOidcClient,
        users: Arc<dyn UserRepository>,
    ) -> Harness {
        build_harness(
            oidc_client,
            Arc::new(InMemoryUserRepository::default()),
            users,
            Arc::new(InMemorySessionStore::default()),
            test_config(),
            |_server_config| {},
        )
    }

    fn build_harness(
        oidc_client: FakeOidcClient,
        user_repo: Arc<InMemoryUserRepository>,
        user_repo_dyn: Arc<dyn UserRepository>,
        session_store: Arc<dyn SessionStore>,
        config: OidcRuntimeConfig,
        adjust: impl FnOnce(&mut crate::config::ServerConfig),
    ) -> Harness {
        let oidc_client = Arc::new(oidc_client);
        let oidc_dyn: Arc<dyn OidcClient> = oidc_client.clone();
        let pending_clock = Arc::new(TestClock::new());
        let pending_auth_store: Arc<dyn PendingAuthStore> =
            Arc::new(InMemoryPendingAuthStore::new(pending_clock.clone()));
        let session_dyn: Arc<dyn SessionStore> = session_store.clone();

        let base = make_app_state();

        // The session TTLs live in two places: the handlers mint from
        // `OidcRuntimeConfig`, and `SessionAuthenticator` slides the idle
        // expiry from `ServerConfig`. A harness that let them disagree would
        // mint a session the very next request could not authenticate.
        let mut server_config = base.config.clone();
        server_config.web_url = config.web_url.clone();
        server_config.cookie_secure = Some(config.cookie_secure);
        server_config.session_idle_days = config.session_idle_days;
        server_config.session_max_days = config.session_max_days;
        adjust(&mut server_config);
        let trusted_proxies = server_config
            .trusted_proxy_policy()
            .expect("the test configuration names valid networks");

        let services = AppServices {
            user_repo: user_repo_dyn,
            language_preferences: crate::routes::test_support::idle_language_preferences(),
            session_store: session_dyn,
            oidc_client: oidc_dyn,
            pending_auth_store,
            oidc_config: config,
            ..base.services.clone()
        };

        let state = AppState::new(
            server_config,
            services,
            Arc::new(InMemoryDependencyProbe::healthy()),
            None,
        );

        let service = Router::new()
            .nest(
                "/v1",
                Router::new().mount(kynos::routes![
                    oidc_login,
                    oidc_callback,
                    oidc_me,
                    oidc_logout,
                    oidc_logout_all,
                    oidc_list_sessions,
                    oidc_delete_session,
                    // One admin operation, for the scope check's own failures.
                    crate::routes::admin::get_admin_logs,
                ]),
            )
            .trusted_proxies(trusted_proxies)
            .build(state)
            .expect("the auth router describes itself");

        Harness {
            client: TestClient::new(service),
            oidc_client,
            user_repo,
            session_store,
            pending_clock,
            admin_log: base.services.admin_log.clone(),
        }
    }

    /// The value of a live (non-clearing) cookie the response set, if any.
    ///
    /// A removal is emitted as `name=; ...; Max-Age=0`, which `cookies()`
    /// reports alongside a real one -- so "was a session issued?" is "is there
    /// a `beam_session` with a value?", not merely "is the name present?".
    pub(crate) fn live_cookie<'a>(response: &'a TestResponse, name: &str) -> Option<&'a str> {
        response
            .cookies()
            .into_iter()
            .find(|(set, value)| *set == name && !value.is_empty())
            .map(|(_, value)| value)
    }

    /// Drives `GET /v1/auth/login` and returns the `beam_oidc_state` cookie
    /// value and the redirect `Location` header.
    pub(crate) async fn do_login(harness: &Harness, redirect: Option<&str>) -> (String, String) {
        let path = match redirect {
            Some(r) => format!("/v1/auth/login?redirect={r}"),
            None => "/v1/auth/login".to_string(),
        };
        let response = harness.client.get(&path).send().await;
        assert_eq!(response.status(), StatusCode::FOUND);

        let state_cookie = live_cookie(&response, STATE_COOKIE)
            .expect("state cookie should be set")
            .to_string();
        let location = response
            .header("location")
            .expect("Location header should be set")
            .to_string();
        (state_cookie, location)
    }

    /// Drives `GET /v1/auth/callback` presenting the given state cookie, and
    /// the mock IdP's freshly-minted state/code as query params.
    async fn do_callback(
        harness: &Harness,
        state_cookie: &str,
        callback_state: &str,
    ) -> TestResponse {
        harness
            .client
            .get(&format!(
                "/v1/auth/callback?state={callback_state}&code=fake-code"
            ))
            .cookie(STATE_COOKIE, state_cookie)
            .send()
            .await
    }

    // ─── GET /v1/auth/login ────────────────────────────────────────────────

    #[tokio::test]
    async fn login_redirects_to_idp_and_sets_state_cookie() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        let (state_cookie, location) = do_login(&harness, None).await;
        assert!(!state_cookie.is_empty());
        assert!(location.starts_with("https://fake-idp.test/"));
    }

    /// The attributes of the live `name` cookie the response set, lowercased
    /// and without the `name=value` pair, so the set is comparable whatever
    /// order they are rendered in.
    fn cookie_attributes(response: &TestResponse, name: &str) -> BTreeSet<String> {
        let field = response
            .headers("set-cookie")
            .into_iter()
            .find(|field| field.starts_with(&format!("{name}=")))
            .unwrap_or_else(|| panic!("{name} should be set"));
        field
            .split(';')
            .skip(1)
            .map(|attribute| attribute.trim().to_ascii_lowercase())
            .collect()
    }

    /// The cookie attributes are the session's security boundary: without
    /// `HttpOnly` a script can read the session, without `SameSite=Lax` a
    /// cross-site form can ride it, and without `Secure` an HTTPS deployment
    /// leaks it over plain HTTP. The state cookie is scoped to `/v1/auth` and
    /// lives only as long as the pending attempt; the session cookie lives as
    /// long as the session's absolute lifetime.
    #[tokio::test]
    async fn the_session_and_state_cookies_are_http_only_lax_scoped_and_secure_when_configured() {
        for secure in [false, true] {
            let config = OidcRuntimeConfig {
                cookie_secure: secure,
                ..test_config()
            };
            let session_max_age = config.absolute_ttl_secs();
            let harness = make_harness_full(
                FakeOidcClient::with_identity(identity("user@example.com", true)),
                Arc::new(InMemoryUserRepository::default()),
                config,
            );

            let expected = |path: &str, max_age: u64| {
                let mut attributes = BTreeSet::from([
                    "httponly".to_owned(),
                    "samesite=lax".to_owned(),
                    format!("path={path}"),
                    format!("max-age={max_age}"),
                ]);
                if secure {
                    attributes.insert("secure".to_owned());
                }
                attributes
            };

            // `Secure` cookies carry the `__Host-` prefix, which a browser
            // accepts only with `Secure`, `Path=/` and no `Domain`; without
            // `Secure` the prefix would make the browser drop the cookie, so
            // the plain names are used (ADR-0023).
            let (state_name, session_name) = if secure {
                (STATE_COOKIE, SESSION_COOKIE)
            } else {
                (PLAIN_HTTP_STATE_COOKIE, PLAIN_HTTP_SESSION_COOKIE)
            };

            let login = harness.client.get("/v1/auth/login").send().await;
            login.assert_status(StatusCode::FOUND);
            let state_attributes = cookie_attributes(&login, state_name);
            assert_eq!(
                state_attributes,
                expected("/", super::super::STATE_TTL_SECS),
                "state cookie, cookie_secure={secure}"
            );
            assert!(
                !state_attributes.iter().any(|a| a.starts_with("domain=")),
                "the state cookie is host-only"
            );
            let other_state_name = if secure {
                PLAIN_HTTP_STATE_COOKIE
            } else {
                STATE_COOKIE
            };
            assert!(
                live_cookie(&login, other_state_name).is_none(),
                "only the configured state cookie is set, cookie_secure={secure}"
            );

            let state_cookie = live_cookie(&login, state_name).unwrap().to_owned();
            let begin = harness.oidc_client.last_begin().unwrap();
            let callback = harness
                .client
                .get(&format!(
                    "/v1/auth/callback?state={}&code=fake-code",
                    begin.state
                ))
                .cookie(state_name, &state_cookie)
                .send()
                .await;
            callback.assert_status(StatusCode::FOUND);
            assert_eq!(
                cookie_attributes(&callback, session_name),
                expected("/", session_max_age),
                "session cookie, cookie_secure={secure}"
            );
            let other_session_name = if secure {
                PLAIN_HTTP_SESSION_COOKIE
            } else {
                SESSION_COOKIE
            };
            assert!(
                live_cookie(&callback, other_session_name).is_none(),
                "only the configured session cookie is set, cookie_secure={secure}"
            );
        }
    }

    /// A login CSRF by cookie tossing (issue #539): a sibling host plants an
    /// unprefixed state cookie matching a login of its own and sends the
    /// victim to the callback with its own `state` and `code`. Where cookies
    /// are `Secure` only the `__Host-` state cookie counts, so the callback is
    /// refused, mints nothing, and leaves the attacker's pending login unused.
    #[tokio::test]
    async fn a_callback_presenting_only_an_unprefixed_state_cookie_is_refused_where_cookies_are_secure()
     {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "attacker@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        let tossed = harness
            .client
            .get(&format!(
                "/v1/auth/callback?state={}&code=fake-code",
                begin.state
            ))
            .cookie(PLAIN_HTTP_STATE_COOKIE, &state_cookie)
            .send()
            .await;

        tossed.assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(live_cookie(&tossed, SESSION_COOKIE), None);
        assert_eq!(live_cookie(&tossed, PLAIN_HTTP_SESSION_COOKIE), None);
        assert_eq!(
            harness.user_repo.count().await.unwrap(),
            0,
            "no account is provisioned by the refused callback"
        );

        // The pending login was not consumed: the browser that started it,
        // holding the real `__Host-` cookie, still completes it.
        do_callback(&harness, &state_cookie, &begin.state)
            .await
            .assert_status(StatusCode::FOUND);
    }

    /// The other half of the same choice: a deployment serving plain HTTP
    /// sets and reads the unprefixed state cookie, and ignores a `__Host-`
    /// one it never sets.
    #[tokio::test]
    async fn a_plain_http_deployment_reads_only_the_unprefixed_state_cookie() {
        let harness = make_harness_full(
            FakeOidcClient::with_identity(identity("user@example.com", true)),
            Arc::new(InMemoryUserRepository::default()),
            OidcRuntimeConfig {
                cookie_secure: false,
                ..test_config()
            },
        );
        let login = harness.client.get("/v1/auth/login").send().await;
        let state_cookie = live_cookie(&login, state_cookie_name(false))
            .expect("the plain-HTTP state cookie is set")
            .to_owned();
        let begin = harness.oidc_client.last_begin().unwrap();
        let callback = |name: &'static str| {
            harness
                .client
                .get(&format!(
                    "/v1/auth/callback?state={}&code=fake-code",
                    begin.state
                ))
                .cookie(name, &state_cookie)
                .send()
        };

        callback(STATE_COOKIE)
            .await
            .assert_status(StatusCode::BAD_REQUEST);
        let signed_in = callback(PLAIN_HTTP_STATE_COOKIE).await;
        signed_in.assert_status(StatusCode::FOUND);
        assert!(live_cookie(&signed_in, session_cookie_name(false)).is_some());
    }

    /// The open-redirect guard end to end: a hostile `redirect` on login is
    /// stored as `/`, so the callback sends the browser to the web root rather
    /// than off-site. Each is a form some browser reads as another host.
    #[tokio::test]
    async fn a_hostile_redirect_lands_on_the_web_root_after_callback() {
        // URL-encoded: `//evil.example/x`, `https://evil.example/`, and
        // `/\evil.example`.
        for hostile in [
            "%2F%2Fevil.example%2Fx",
            "https%3A%2F%2Fevil.example%2F",
            "%2F%5Cevil.example",
        ] {
            let harness = make_harness(FakeOidcClient::with_identity(identity(
                "user@example.com",
                true,
            )));

            let (state_cookie, _) = do_login(&harness, Some(hostile)).await;
            let begin = harness.oidc_client.last_begin().unwrap();

            do_callback(&harness, &state_cookie, &begin.state)
                .await
                .assert_status(StatusCode::FOUND)
                .assert_redirect("http://localhost:5173/");
        }
    }

    /// A `redirect` that cannot be a `Location` -- trailing whitespace or a
    /// control character -- still completes the login: the callback lands on
    /// the web root and sends the session cookie, rather than answering 500
    /// after the session is minted.
    #[tokio::test]
    async fn an_unusable_redirect_still_signs_in_and_lands_on_the_web_root() {
        // URL-encoded: `/a `, `/a\t`, and `/a\r\nX: y`.
        for unusable in ["%2Fa%20", "%2Fa%09", "%2Fa%0D%0AX%3A%20y"] {
            let harness = make_harness(FakeOidcClient::with_identity(identity(
                "user@example.com",
                true,
            )));

            let (state_cookie, _) = do_login(&harness, Some(unusable)).await;
            let begin = harness.oidc_client.last_begin().unwrap();

            let response = do_callback(&harness, &state_cookie, &begin.state).await;
            response
                .assert_status(StatusCode::FOUND)
                .assert_redirect("http://localhost:5173/");
            assert!(
                live_cookie(&response, SESSION_COOKIE).is_some(),
                "{unusable}: the minted session's cookie is sent"
            );
        }
    }

    /// `GET /v1/auth/callback` for `harness`'s latest login, presenting
    /// `state_cookie` and, as a browser that already holds one would, the
    /// session cookie `held`.
    async fn do_callback_holding(
        harness: &Harness,
        state_cookie: &str,
        held: &str,
    ) -> TestResponse {
        let begin = harness.oidc_client.last_begin().unwrap();
        harness
            .client
            .get(&format!(
                "/v1/auth/callback?state={}&code=fake-code",
                begin.state
            ))
            .cookie(STATE_COOKIE, state_cookie)
            .cookie(SESSION_COOKIE, held)
            .send()
            .await
    }

    /// Session fixation (issue #526). A browser that signs in while holding a
    /// session -- one an attacker planted, here a live session of the
    /// attacker's own account -- comes out with a freshly minted token, never
    /// the one it presented, signed in as the account that just authenticated.
    /// And the session it presented is ended: it signs nobody in afterwards.
    #[tokio::test]
    async fn signing_in_mints_a_fresh_session_and_ends_the_one_the_browser_held() {
        let users = Arc::new(InMemoryUserRepository::default());
        let sessions: Arc<dyn SessionStore> = Arc::new(InMemorySessionStore::default());
        let attacker = make_harness_sharing_store(
            FakeOidcClient::with_identity(identity_with(
                "https://dex.test",
                "attacker",
                Some("attacker@example.com"),
                None,
            )),
            users.clone(),
            sessions.clone(),
            test_config(),
        );
        let victim = make_harness_sharing_store(
            FakeOidcClient::with_identity(identity("victim@example.com", true)),
            users,
            sessions,
            test_config(),
        );
        let planted = login_and_get_session_cookie(&attacker, "attacker@example.com").await;

        let (state_cookie, _) = do_login(&victim, None).await;
        let response = do_callback_holding(&victim, &state_cookie, &planted).await;
        response.assert_status(StatusCode::FOUND);
        let minted = live_cookie(&response, SESSION_COOKIE)
            .expect("the sign-in mints a session")
            .to_owned();

        assert_ne!(minted, planted, "the presented value is never adopted");
        let me: Value = get_me(&victim, &minted)
            .await
            .assert_status(StatusCode::OK)
            .json();
        assert_eq!(me["email"], "victim@example.com");
        get_me(&victim, &planted)
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }

    /// The session a browser held is ended before the new one is minted, so a
    /// store that cannot end it fails the sign-in with nothing orphaned: no
    /// new cookie is sent and the browser's session is still the one it had.
    #[tokio::test]
    async fn a_sign_in_whose_held_session_cannot_be_ended_is_500_and_mints_nothing() {
        let harness = harness_failing("user@example.com", SessionStoreOperation::Delete);
        let held = login_and_get_session_cookie(&harness, "user@example.com").await;

        let (state_cookie, _) = do_login(&harness, None).await;
        let response = do_callback_holding(&harness, &state_cookie, &held).await;

        response.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(live_cookie(&response, SESSION_COOKIE), None);
        get_me(&harness, &held).await.assert_status(StatusCode::OK);
    }

    /// With no identity provider configured, login is a 503 -- the server is
    /// up, sign-in is not -- and no login attempt is started. Driven through
    /// the served router, whose default state carries the
    /// `NotConfiguredOidcClient` a deployment without `BEAM_OIDC_*` gets.
    #[tokio::test]
    async fn login_with_an_unconfigured_idp_is_503() {
        let service = crate::routes::create_router(&crate::bootstrap::AllowedOrigins::none())
            .build(make_app_state())
            .expect("the served router describes itself");

        let (logs, _subscriber) = crate::routes::log_capture::capture();

        let response = TestClient::new(service).get("/v1/auth/login").send().await;

        response
            .assert_status(StatusCode::SERVICE_UNAVAILABLE)
            .assert_problem_type("https://beam.justinchung.net/reference/errors/#oidc-unavailable");
        assert_eq!(
            live_cookie(&response, STATE_COOKIE),
            None,
            "no attempt was started, so there is no state to bind"
        );
        // One event for the operator, Kynos's report of the 503, saying why
        // the identity provider is unavailable and which route raised it.
        logs.assert_one_error_containing(&[
            "status=503",
            "OIDC login unavailable",
            "src/routes/auth.rs",
        ]);
    }

    // ─── GET /v1/auth/callback ─────────────────────────────────────────────

    #[tokio::test]
    async fn callback_happy_path_provisions_user_and_sets_session_cookie() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "newuser@example.com",
            true,
        )));

        let (state_cookie, _) = do_login(&harness, Some("/library")).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        let response = do_callback(&harness, &state_cookie, &begin.state).await;
        response
            .assert_status(StatusCode::FOUND)
            .assert_redirect("http://localhost:5173/library");

        assert!(
            live_cookie(&response, SESSION_COOKIE).is_some(),
            "session cookie should be set"
        );

        let user = harness
            .user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should be JIT-provisioned");
        assert_eq!(user.oidc_issuer, "https://dex.test");
        assert_eq!(user.oidc_subject, "subj-1");
        assert!(
            !user.is_admin,
            "newuser@example.com released no admin-granting claim"
        );
    }

    /// The client decides whether the issuer is the right one, so it has to
    /// hear which the callback named, or that it named none (RFC 9207).
    #[tokio::test]
    async fn the_issuer_a_callback_names_reaches_the_oidc_client() {
        for (query, expected) in [
            ("&iss=https%3A%2F%2Fdex.test", Some("https://dex.test")),
            ("", None),
        ] {
            let harness = make_harness(FakeOidcClient::with_identity(identity(
                "user@example.com",
                true,
            )));
            let (state_cookie, _) = do_login(&harness, None).await;
            let state = harness.oidc_client.last_begin().unwrap().state;

            do_callback(&harness, &state_cookie, &format!("{state}{query}"))
                .await
                .assert_status(StatusCode::FOUND);

            assert_eq!(
                harness.oidc_client.last_callback_issuer().as_deref(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn callback_second_login_reuses_existing_user() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "returning@example.com",
            true,
        )));

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &state_cookie, &begin.state).await;

        let (state_cookie2, _) = do_login(&harness, None).await;
        let begin2 = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &state_cookie2, &begin2.state).await;

        let user = harness
            .user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap();
        // Only one user was ever created for this (issuer, subject).
        assert_eq!(
            harness
                .session_store
                .list_for_user(&user.unwrap().id.to_string())
                .await
                .unwrap()
                .len(),
            2,
            "two logins should mint two sessions for the same user"
        );
    }

    #[tokio::test]
    async fn callback_without_email_claim_provisions_user_with_null_email() {
        // An IdP that releases no `email` claim must still provision a working
        // account -- the `users.email NOT NULL UNIQUE` leftover that issue #79
        // removes would have rejected this insert at the database.
        let harness = make_harness(FakeOidcClient::with_identity(identity_with(
            "https://dex.test",
            "subj-1",
            None,
            None,
        )));

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let response = do_callback(&harness, &state_cookie, &begin.state).await;

        // Login still succeeds and mints a session.
        assert_eq!(response.status(), StatusCode::FOUND);
        assert!(
            live_cookie(&response, SESSION_COOKIE).is_some(),
            "session cookie should be set even with no email claim"
        );

        let user = harness
            .user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should be JIT-provisioned without an email claim");
        assert_eq!(user.email, None, "email must be stored as NULL, not \"\"");
        assert_eq!(
            user.display_name, "user-subj-1",
            "display_name falls back to a subject-derived placeholder"
        );
        assert!(
            !user.is_admin,
            "an identity with no admin claim is never admin"
        );
    }

    #[tokio::test]
    async fn callback_same_email_under_different_issuers_both_provision() {
        // Email is non-unique per data-model.md: the same address can appear
        // under more than one issuer. Both logins must provision distinct
        // users into the shared store -- the dropped `users_email_key` unique
        // constraint (issue #79) would otherwise reject the second insert.
        let shared_repo = Arc::new(InMemoryUserRepository::default());

        let harness_a = make_harness_with_repo(
            FakeOidcClient::with_identity(identity_with(
                "https://issuer-a.test",
                "subj-a",
                Some("shared@example.com"),
                Some("User A"),
            )),
            shared_repo.clone(),
        );
        let (state_a, _) = do_login(&harness_a, None).await;
        let begin_a = harness_a.oidc_client.last_begin().unwrap();
        let res_a = do_callback(&harness_a, &state_a, &begin_a.state).await;
        assert_eq!(res_a.status(), StatusCode::FOUND);

        let harness_b = make_harness_with_repo(
            FakeOidcClient::with_identity(identity_with(
                "https://issuer-b.test",
                "subj-b",
                Some("shared@example.com"),
                Some("User B"),
            )),
            shared_repo.clone(),
        );
        let (state_b, _) = do_login(&harness_b, None).await;
        let begin_b = harness_b.oidc_client.last_begin().unwrap();
        let res_b = do_callback(&harness_b, &state_b, &begin_b.state).await;
        assert_eq!(res_b.status(), StatusCode::FOUND);

        let user_a = shared_repo
            .find_by_oidc_identity("https://issuer-a.test", "subj-a")
            .await
            .unwrap()
            .expect("issuer-a user should be provisioned");
        let user_b = shared_repo
            .find_by_oidc_identity("https://issuer-b.test", "subj-b")
            .await
            .unwrap()
            .expect("issuer-b user should be provisioned");

        assert_ne!(
            user_a.id, user_b.id,
            "distinct issuers yield distinct users"
        );
        assert_eq!(user_a.email.as_deref(), Some("shared@example.com"));
        assert_eq!(user_b.email.as_deref(), Some("shared@example.com"));
    }

    /// Drives a login for the default `(https://dex.test, subj-1)` identity
    /// with the given claim set, into the supplied shared repo, and returns the
    /// provisioned user's `is_admin`.
    async fn login_admin_status(user_repo: Arc<InMemoryUserRepository>, claims: Value) -> bool {
        let harness = make_harness_with_repo(
            FakeOidcClient::with_identity(identity_with_claims(claims)),
            user_repo.clone(),
        );
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &state_cookie, &begin.state).await;
        user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should be provisioned")
            .is_admin
    }

    #[tokio::test]
    async fn callback_matching_group_claim_grants_admin() {
        // Config binds admin to `groups` containing `beam-admin`.
        let is_admin = login_admin_status(
            Arc::new(InMemoryUserRepository::default()),
            json!({ "groups": ["users", "beam-admin"] }),
        )
        .await;
        assert!(is_admin, "an array claim containing the value grants admin");
    }

    #[tokio::test]
    async fn callback_absent_claim_does_not_grant_admin() {
        let is_admin = login_admin_status(
            Arc::new(InMemoryUserRepository::default()),
            json!({ "groups": ["users"] }),
        )
        .await;
        assert!(!is_admin, "the value is not in the released groups claim");
    }

    #[tokio::test]
    async fn callback_recompute_demotes_admin_when_claim_disappears() {
        // The IdP is the single authority: a user who was admin loses it at the
        // next login once the granting claim is gone (issue #85).
        let repo = Arc::new(InMemoryUserRepository::default());

        let granted = login_admin_status(repo.clone(), json!({ "groups": ["beam-admin"] })).await;
        assert!(granted, "first login with the claim grants admin");

        let after = login_admin_status(repo.clone(), json!({ "groups": ["users"] })).await;
        assert!(
            !after,
            "second login without the claim must demote the same user"
        );
    }

    #[tokio::test]
    async fn callback_recompute_promotes_user_when_claim_appears() {
        // The reverse: a non-admin gains admin once the IdP starts releasing
        // the claim, without any server-side toggle.
        let repo = Arc::new(InMemoryUserRepository::default());

        let before = login_admin_status(repo.clone(), json!({ "groups": ["users"] })).await;
        assert!(!before, "first login without the claim is not admin");

        let after = login_admin_status(repo.clone(), json!({ "groups": ["beam-admin"] })).await;
        assert!(after, "second login with the claim promotes the same user");
    }

    #[tokio::test]
    async fn callback_no_admin_claim_configured_never_grants_admin() {
        // With BEAM_OIDC_ADMIN_CLAIM unset, nobody is admin -- even an identity
        // that carries a plausible admin-looking claim.
        let config = OidcRuntimeConfig {
            admin_claim: None,
            admin_value: None,
            ..test_config()
        };
        let repo = Arc::new(InMemoryUserRepository::default());
        let harness = make_harness_full(
            FakeOidcClient::with_identity(identity_with_claims(
                json!({ "groups": ["beam-admin"], "is_admin": true }),
            )),
            repo.clone(),
            config,
        );

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &state_cookie, &begin.state).await;

        let user = repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should still be provisioned");
        assert!(
            !user.is_admin,
            "no configured admin claim means nobody is admin"
        );
    }

    #[tokio::test]
    async fn callback_boolean_claim_grants_admin_when_no_value_expected() {
        // A config with ADMIN_CLAIM but no ADMIN_VALUE requires a boolean-true claim.
        let config = OidcRuntimeConfig {
            admin_claim: Some("is_admin".to_string()),
            admin_value: None,
            ..test_config()
        };
        let repo = Arc::new(InMemoryUserRepository::default());
        let harness = make_harness_full(
            FakeOidcClient::with_identity(identity_with_claims(json!({ "is_admin": true }))),
            repo.clone(),
            config,
        );

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &state_cookie, &begin.state).await;

        let user = repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should be provisioned");
        assert!(user.is_admin, "a boolean-true claim grants admin");
    }

    const LOGIN_ATTEMPT_INVALID: &str =
        "https://beam.justinchung.net/reference/errors/#login-attempt-invalid";
    const LOGIN_FAILED: &str = "https://beam.justinchung.net/reference/errors/#login-failed";

    /// A refused callback signed nobody in: the response sets no session
    /// cookie, and no account was provisioned -- so no session can exist
    /// either, a session being minted only for an account.
    async fn assert_signed_nobody_in(harness: &Harness, response: &TestResponse) {
        assert!(
            live_cookie(response, SESSION_COOKIE).is_none(),
            "a refused callback must not set a session cookie"
        );
        assert_eq!(
            harness.user_repo.count().await.unwrap(),
            0,
            "a refused callback must not provision an account"
        );
    }

    #[tokio::test]
    async fn callback_state_mismatch_returns_400() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        let (state_cookie, _) = do_login(&harness, None).await;
        // Present a state that doesn't match the cookie.
        let response = do_callback(&harness, &state_cookie, "wrong-state").await;
        // The failure is an RFC 9457 problem document now, and the `type` is
        // the stable half of it -- the message never was contractual.
        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert_signed_nobody_in(&harness, &response).await;
    }

    /// A login attempt outlives its `STATE_TTL_SECS` only as a refusal: the
    /// callback that comes back after it is an invalid attempt, not a login.
    #[tokio::test]
    async fn a_callback_after_the_login_attempt_expired_is_400_and_signs_nobody_in() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "late@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        harness
            .pending_clock
            .advance(std::time::Duration::from_secs(
                crate::routes::auth::STATE_TTL_SECS + 1,
            ));
        let response = do_callback(&harness, &state_cookie, &begin.state).await;

        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert_signed_nobody_in(&harness, &response).await;
    }

    /// Just inside its lifetime the same attempt still signs in: the expiry
    /// above is the TTL's, not any delay at all.
    #[tokio::test]
    async fn a_callback_at_the_end_of_the_login_attempts_lifetime_signs_in() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "prompt@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        harness
            .pending_clock
            .advance(std::time::Duration::from_secs(
                crate::routes::auth::STATE_TTL_SECS,
            ));
        let response = do_callback(&harness, &state_cookie, &begin.state).await;

        response.assert_status(StatusCode::FOUND);
        assert!(live_cookie(&response, SESSION_COOKIE).is_some());
    }

    #[tokio::test]
    async fn a_callback_without_a_state_parameter_is_400_and_signs_nobody_in() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;

        let response = harness
            .client
            .get("/v1/auth/callback?code=fake-code")
            .cookie(STATE_COOKIE, &state_cookie)
            .send()
            .await;

        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert_signed_nobody_in(&harness, &response).await;
    }

    /// A callback naming the right attempt but carrying no `code` has nothing
    /// to exchange. It also spends the attempt: the state is single-use, so
    /// presenting it again with a code is refused as well.
    #[tokio::test]
    async fn a_callback_without_a_code_is_400_signs_nobody_in_and_spends_the_attempt() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        let response = harness
            .client
            .get(&format!("/v1/auth/callback?state={}", begin.state))
            .cookie(STATE_COOKIE, &state_cookie)
            .send()
            .await;

        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert_signed_nobody_in(&harness, &response).await;

        let retried = do_callback(&harness, &state_cookie, &begin.state).await;
        retried.assert_status(StatusCode::BAD_REQUEST);
        assert_signed_nobody_in(&harness, &retried).await;

        // The attempt this server began is recorded once, as an invalid
        // attempt naming what was missing. The replay matched no pending
        // login, so any request could make it: it leaves no row.
        let records = sign_in_records(&harness).await;
        let refusals: Vec<(AdminLogLevel, Value)> = records
            .iter()
            .map(|(level, details)| {
                (
                    level.clone(),
                    json!([details["method"], details["outcome"], details["error"]]),
                )
            })
            .collect();
        assert_eq!(
            refusals,
            vec![(
                AdminLogLevel::Warning,
                json!(["browser", "attempt_invalid", "Missing code parameter"]),
            )]
        );
    }

    /// An ID token minted for a different login attempt -- its nonce is not
    /// the one this attempt bound -- is refused as a failed login, never as a
    /// sign-in. The real client reports a wrong nonce as a claims failure, as
    /// the fake does here: an older attempt's state is presented after a newer
    /// attempt replaced the nonce the IdP signs.
    #[tokio::test]
    async fn a_callback_whose_id_token_nonce_differs_is_400_and_signs_nobody_in() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));
        let (first_cookie, _) = do_login(&harness, None).await;
        let first = harness.oidc_client.last_begin().unwrap();
        // A second attempt: the IdP now answers with the second nonce.
        do_login(&harness, None).await;

        let response = do_callback(&harness, &first_cookie, &first.state).await;

        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_FAILED);
        assert_signed_nobody_in(&harness, &response).await;
    }

    #[tokio::test]
    async fn callback_cannot_be_replayed() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();

        let first = do_callback(&harness, &state_cookie, &begin.state).await;
        assert_eq!(first.status(), StatusCode::FOUND);

        // Same state/cookie presented again -- already consumed.
        let second = do_callback(&harness, &state_cookie, &begin.state).await;
        second
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert!(
            live_cookie(&second, SESSION_COOKIE).is_none(),
            "a replayed callback must not set a session cookie"
        );
        let user = harness
            .user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("the first callback provisioned the account");
        assert_eq!(
            harness
                .session_store
                .list_for_user(&user.id.to_string())
                .await
                .unwrap()
                .len(),
            1,
            "only the first callback minted a session"
        );
    }

    #[tokio::test]
    async fn callback_missing_state_cookie_returns_400() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        let response = harness
            .client
            .get("/v1/auth/callback?state=whatever&code=fake-code")
            .send()
            .await;
        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_ATTEMPT_INVALID);
        assert_signed_nobody_in(&harness, &response).await;
    }

    #[tokio::test]
    async fn callback_idp_error_returns_400() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        let (state_cookie, _) = do_login(&harness, None).await;
        let response = harness
            .client
            .get(&format!(
                "/v1/auth/callback?state={state_cookie}&error=access_denied"
            ))
            .cookie(STATE_COOKIE, &state_cookie)
            .send()
            .await;
        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_FAILED);
        assert_signed_nobody_in(&harness, &response).await;
    }

    #[tokio::test]
    async fn callback_exchange_failure_returns_400() {
        let harness = make_harness(FakeOidcClient::with_exchange_error("idp is down"));

        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let response = do_callback(&harness, &state_cookie, &begin.state).await;
        response
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(LOGIN_FAILED);
        assert_signed_nobody_in(&harness, &response).await;
    }

    /// NFR-205: an account store that cannot look the identity up is a 500,
    /// not a login and not a 400 blaming the browser.
    #[tokio::test]
    async fn a_user_store_failure_at_the_callback_is_a_500_and_signs_nobody_in() {
        let harness = make_harness_over_users(
            FakeOidcClient::with_identity(identity("user@example.com", true)),
            Arc::new(FailingUserRepository::new(
                InMemoryUserRepository::default(),
                UserRepositoryOperation::FindByOidcIdentity,
            )),
        );
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let (logs, _subscriber) = crate::routes::log_capture::capture();

        let response = do_callback(&harness, &state_cookie, &begin.state).await;

        response
            .assert_status(StatusCode::INTERNAL_SERVER_ERROR)
            .assert_problem_type("https://beam.justinchung.net/reference/errors/#internal");
        assert!(
            live_cookie(&response, SESSION_COOKIE).is_none(),
            "a failed lookup must not set a session cookie"
        );
        // NFR-108: the operator gets one event, Kynos's report of the 500,
        // with the store's cause and the auth route that raised it.
        logs.assert_one_error_containing(&[
            "status=500",
            "injected failure in FindByOidcIdentity",
            "src/routes/auth.rs",
        ]);
    }

    #[tokio::test]
    async fn callback_disabled_user_is_rejected_without_a_session() {
        // A previously-provisioned account that has since been disabled must be
        // blocked at the callback: 403, no session cookie, and the session
        // store stays empty for that user (issue #85).
        let repo = Arc::new(InMemoryUserRepository::default());
        let harness = make_harness_with_repo(
            FakeOidcClient::with_identity(identity("blocked@example.com", true)),
            repo.clone(),
        );

        // First login provisions the account and mints a session.
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let ok = do_callback(&harness, &state_cookie, &begin.state).await;
        assert_eq!(ok.status(), StatusCode::FOUND);

        let user = repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("user should be provisioned on first login");

        // An admin disables the account, revoking its live sessions.
        repo.set_disabled(user.id, true).await.unwrap();
        harness
            .session_store
            .delete_all_for_user(&user.id.to_string())
            .await
            .unwrap();

        // A fresh login attempt is refused with 403 and no new session.
        let (state_cookie2, _) = do_login(&harness, None).await;
        let begin2 = harness.oidc_client.last_begin().unwrap();
        let response = do_callback(&harness, &state_cookie2, &begin2.state).await;
        response
            .assert_status(StatusCode::FORBIDDEN)
            .assert_problem_type("https://beam.justinchung.net/reference/errors/#account-disabled");
        assert!(
            live_cookie(&response, SESSION_COOKIE).is_none(),
            "a disabled account must not receive a session cookie"
        );
        assert_eq!(
            harness
                .session_store
                .list_for_user(&user.id.to_string())
                .await
                .unwrap()
                .len(),
            0,
            "no session should exist for a rejected disabled account"
        );
        let refusal = sign_in_records(&harness).await.pop().expect("a record");
        assert_eq!(
            (
                refusal.0,
                refusal.1["outcome"].as_str(),
                refusal.1["user_id"].as_str()
            ),
            (
                AdminLogLevel::Warning,
                Some("account_disabled"),
                Some(user.id.to_string().as_str())
            ),
            "the refusal is recorded against the account"
        );
    }

    #[tokio::test]
    async fn callback_re_enabled_user_can_log_in_again() {
        // Re-enabling a disabled account restores login -- disabling is a
        // reversible moderation switch, not a permanent ban (issue #85).
        let repo = Arc::new(InMemoryUserRepository::default());
        let harness = make_harness_with_repo(
            FakeOidcClient::with_identity(identity("toggled@example.com", true)),
            repo.clone(),
        );

        let (sc1, _) = do_login(&harness, None).await;
        let b1 = harness.oidc_client.last_begin().unwrap();
        do_callback(&harness, &sc1, &b1.state).await;
        let user = repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .unwrap();

        repo.set_disabled(user.id, true).await.unwrap();
        let (sc2, _) = do_login(&harness, None).await;
        let b2 = harness.oidc_client.last_begin().unwrap();
        let blocked = do_callback(&harness, &sc2, &b2.state).await;
        assert_eq!(blocked.status(), StatusCode::FORBIDDEN);

        repo.set_disabled(user.id, false).await.unwrap();
        let (sc3, _) = do_login(&harness, None).await;
        let b3 = harness.oidc_client.last_begin().unwrap();
        let allowed = do_callback(&harness, &sc3, &b3.state).await;
        assert_eq!(allowed.status(), StatusCode::FOUND);
        assert!(
            live_cookie(&allowed, SESSION_COOKIE).is_some(),
            "a re-enabled account should receive a session cookie again"
        );
    }

    // ─── GET /v1/me ─────────────────────────────────────────────────────────
    //
    // `POST /v1/logout`, `/v1/sessions` and `/v1/sessions/{id}` are in
    // `session_tests.rs`, which shares the helpers below.

    pub(crate) async fn login_and_get_session_cookie(harness: &Harness, email: &str) -> String {
        let (state_cookie, _) = do_login(harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let response = do_callback(harness, &state_cookie, &begin.state).await;
        live_cookie(&response, SESSION_COOKIE)
            .unwrap_or_else(|| panic!("expected a session cookie after login as {email}"))
            .to_string()
    }

    /// `GET /v1/me` as the holder of `session_cookie`.
    pub(crate) async fn get_me(harness: &Harness, session_cookie: &str) -> TestResponse {
        harness
            .client
            .get("/v1/me")
            .cookie(SESSION_COOKIE, session_cookie)
            .send()
            .await
    }

    #[tokio::test]
    async fn me_returns_current_user_with_valid_session_cookie() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "me@example.com",
            true,
        )));
        let session_cookie = login_and_get_session_cookie(&harness, "me@example.com").await;

        let response = get_me(&harness, &session_cookie).await;
        assert_eq!(response.status(), StatusCode::OK);

        let body: Value = response.json();
        assert_eq!(body["email"], "me@example.com");
    }

    #[tokio::test]
    async fn me_without_session_cookie_returns_401() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "me@example.com",
            true,
        )));

        let response = harness.client.get("/v1/me").send().await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    /// A session whose account has since been removed names that, rather
    /// than answering as a user that no longer exists or as a bad cookie.
    #[tokio::test]
    async fn me_for_a_removed_account_is_its_problem_type() {
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "gone@example.com",
            true,
        )));
        let session_cookie = harness
            .session_store
            .create(
                &beam_auth::utils::session_store::SessionData {
                    user_id: uuid::Uuid::from_u128(0xdead).to_string(),
                    device_hash: "test-device".to_owned(),
                    ip: "127.0.0.1".to_owned(),
                    ..beam_auth::utils::session_store::SessionData::default()
                },
                86_400,
                86_400,
            )
            .await
            .unwrap();

        let response = get_me(&harness, &session_cookie).await;
        response
            .assert_status(StatusCode::UNAUTHORIZED)
            .assert_problem_type("https://beam.justinchung.net/reference/errors/#account-removed");
        assert!(!response.text().contains("gone@example.com"));
    }

    /// A session store that fails the lookup is a 503 "I could not tell" (see
    /// `SessionAuthenticator::authenticate`) -- never a 401 that tells the
    /// client to discard a session that may be valid, and never the user the
    /// cookie named.
    #[tokio::test]
    async fn a_session_store_outage_is_503_not_401() {
        let harness = harness_failing("outage@example.com", SessionStoreOperation::Get);
        let session_cookie = login_and_get_session_cookie(&harness, "outage@example.com").await;

        let response = get_me(&harness, &session_cookie).await;

        response.assert_status(StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            !response.text().contains("outage@example.com"),
            "no account is answered for a cookie that could not be checked"
        );
    }

    /// A store that answers every token with a session whose user id is the
    /// one it was built with -- the corrupted session neither real store can
    /// produce, since both parse the id before writing it.
    #[derive(Debug)]
    struct CorruptedSessionStore {
        user_id: &'static str,
    }

    #[async_trait::async_trait]
    impl SessionStore for CorruptedSessionStore {
        fn now(&self) -> chrono::DateTime<chrono::Utc> {
            chrono::Utc::now()
        }

        async fn create(
            &self,
            _data: &SessionData,
            _idle_ttl_secs: u64,
            _absolute_ttl_secs: u64,
        ) -> Result<String, SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn get(&self, _token: &str) -> Result<Option<SessionData>, SessionError> {
            Ok(Some(SessionData {
                user_id: self.user_id.to_owned(),
                device_hash: "test-device".to_owned(),
                ip: "127.0.0.1".to_owned(),
                ..SessionData::default()
            }))
        }

        async fn get_by_id(&self, _id: uuid::Uuid) -> Result<Option<SessionData>, SessionError> {
            unreachable!("the corrupted store is only read by token")
        }

        async fn rename(
            &self,
            _id: uuid::Uuid,
            _user_id: &str,
            _name: &str,
        ) -> Result<bool, SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn delete_by_provider_session(
            &self,
            _provider_session: &str,
            _user_id: Option<uuid::Uuid>,
        ) -> Result<u64, SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn touch(&self, _token: &str, _idle_ttl_secs: u64) -> Result<(), SessionError> {
            Ok(())
        }

        async fn delete(&self, _token: &str) -> Result<(), SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn delete_all_for_user(&self, _user_id: &str) -> Result<u64, SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn list_for_user(
            &self,
            _user_id: &str,
        ) -> Result<Vec<(uuid::Uuid, SessionData)>, SessionError> {
            unreachable!("the corrupted store is only read")
        }

        async fn delete_by_id(
            &self,
            _id: uuid::Uuid,
            _user_id: &str,
        ) -> Result<bool, SessionError> {
            unreachable!("the corrupted store is only read")
        }
    }

    /// A session whose stored user id is not a UUID authenticates no one: a
    /// 401 on every guarded route, never a fallback id. Every watched-state
    /// row is keyed by this value, so resolving a malformed one to, say, the
    /// nil UUID would pool every affected user's history and progress into one
    /// shared, unowned account. Parsed once by the authenticator, so the
    /// routes that read the id, the ones that only need a caller, and the
    /// admin-scoped ones all refuse alike.
    #[tokio::test]
    async fn a_session_with_a_malformed_user_id_is_401_on_every_guarded_route() {
        for malformed in [
            "",
            "not-a-uuid",
            "1234",
            "00000000-0000-0000-0000-00000000000",
        ] {
            let state = crate::routes::test_support::state_with(|services| {
                services.session_store = Arc::new(CorruptedSessionStore { user_id: malformed });
            });
            let client = crate::routes::test_support::served_client(state);

            for path in ["/v1/me", "/v1/me/language-preferences", "/v1/admin/logs"] {
                client
                    .get(path)
                    .cookie(SESSION_COOKIE, "any-token")
                    .send()
                    .await
                    .assert_status(StatusCode::UNAUTHORIZED);
            }
        }
    }

    /// NFR-205: an account store that cannot read is a 500 on `/v1/me`, never
    /// the account-removed answer that would tell a client to discard its
    /// session.
    #[tokio::test]
    async fn an_account_store_failure_on_me_is_a_500_never_account_removed() {
        let users = Arc::new(FailingUserRepository::new(
            InMemoryUserRepository::default(),
            UserRepositoryOperation::FindById,
        ));
        let harness = make_harness_over_users(
            FakeOidcClient::with_identity(identity("me@example.com", true)),
            users,
        );
        let session_cookie = login_and_get_session_cookie(&harness, "me@example.com").await;

        get_me(&harness, &session_cookie)
            .await
            .assert_status(StatusCode::INTERNAL_SERVER_ERROR)
            .assert_problem_type("https://beam.justinchung.net/reference/errors/#internal");
    }

    /// The admin check reads the user row, and a row that cannot be read is
    /// the same "could not tell" as a session store outage: a 503, never the
    /// 401 that would sign a valid administrator out.
    #[tokio::test]
    async fn an_account_store_failure_on_an_admin_operation_is_503_not_401() {
        let users = Arc::new(FailingUserRepository::new(
            InMemoryUserRepository::default(),
            UserRepositoryOperation::FindById,
        ));
        let harness = make_harness_over_users(
            FakeOidcClient::with_identity(identity("admin@example.com", true)),
            users,
        );
        let session_cookie = login_and_get_session_cookie(&harness, "admin@example.com").await;

        harness
            .client
            .get("/v1/admin/logs")
            .cookie(SESSION_COOKIE, &session_cookie)
            .send()
            .await
            .assert_status(StatusCode::SERVICE_UNAVAILABLE);
    }

    /// A harness whose session store fails `operation` and nothing else, so a
    /// login still mints a session for the failing call to act on.
    pub(crate) fn harness_failing(email: &str, operation: SessionStoreOperation) -> Harness {
        make_harness_sharing_store(
            FakeOidcClient::with_identity(identity(email, true)),
            Arc::new(InMemoryUserRepository::default()),
            Arc::new(FailingSessionStore::new(
                InMemorySessionStore::default(),
                operation,
            )),
            test_config(),
        )
    }

    /// An identity with an explicit name and picture, for the profile-refresh
    /// tests. `identity_with` deliberately leaves `picture` unset.
    fn identity_with_profile(email: &str, name: &str, picture: &str) -> OidcIdentity {
        OidcIdentity {
            issuer: "https://idp.test".to_string(),
            subject: format!("sub-{email}"),
            email: Some(email.to_string()),
            email_verified: true,
            name: Some(name.to_string()),
            picture: Some(picture.to_string()),
            claims: json!({}),
        }
    }

    #[tokio::test]
    async fn a_second_login_with_an_unchanged_profile_does_not_rewrite_it() {
        // `display_name != .. || avatar_url != ..` gates the profile refresh.
        // Inverting either comparison writes on every login (or never writes),
        // and the response body looks identical either way -- so this asserts
        // the stored row instead.
        let user_repo = Arc::new(InMemoryUserRepository::default());
        let steady = identity_with_profile(
            "steady@example.com",
            "Steady Eddie",
            "https://idp.test/steady.png",
        );

        let first = make_harness_full(
            FakeOidcClient::with_identity(steady.clone()),
            user_repo.clone(),
            test_config(),
        );
        let _ = login_and_get_session_cookie(&first, "steady@example.com").await;
        let user = user_repo
            .find_by_oidc_identity("https://idp.test", "sub-steady@example.com")
            .await
            .unwrap()
            .expect("provisioned on first login");
        assert_eq!(user.display_name, "Steady Eddie");
        assert_eq!(
            user.avatar_url.as_deref(),
            Some("https://idp.test/steady.png")
        );

        let second = make_harness_full(
            FakeOidcClient::with_identity(steady),
            user_repo.clone(),
            test_config(),
        );
        let _ = login_and_get_session_cookie(&second, "steady@example.com").await;

        let after = user_repo
            .find_by_oidc_identity("https://idp.test", "sub-steady@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.id, user.id, "the same account, not a second one");
        assert_eq!(after.display_name, "Steady Eddie");
        assert_eq!(
            after.avatar_url.as_deref(),
            Some("https://idp.test/steady.png")
        );
    }

    /// Log in once with `before`, then again with `after`, over one user
    /// repository, and return the stored row afterwards.
    async fn relogin_with(subject: &str, before: OidcIdentity, after: OidcIdentity) -> User {
        let user_repo = Arc::new(InMemoryUserRepository::default());
        let first = make_harness_full(
            FakeOidcClient::with_identity(before),
            user_repo.clone(),
            test_config(),
        );
        let _ = login_and_get_session_cookie(&first, subject).await;

        let second = make_harness_full(
            FakeOidcClient::with_identity(after),
            user_repo.clone(),
            test_config(),
        );
        let _ = login_and_get_session_cookie(&second, subject).await;

        user_repo
            .find_by_oidc_identity("https://idp.test", subject)
            .await
            .unwrap()
            .expect("provisioned on the first login")
    }

    #[tokio::test]
    async fn a_changed_name_alone_is_written_through() {
        // The refresh condition is `name != .. || picture != ..`. With `&&`
        // instead, a change to only one field is silently dropped -- and a
        // display name is the field users actually change.
        let stored = relogin_with(
            "sub-nameonly@example.com",
            identity_with_profile(
                "nameonly@example.com",
                "Old Name",
                "https://idp.test/same.png",
            ),
            identity_with_profile(
                "nameonly@example.com",
                "New Name",
                "https://idp.test/same.png",
            ),
        )
        .await;

        assert_eq!(stored.display_name, "New Name");
        assert_eq!(
            stored.avatar_url.as_deref(),
            Some("https://idp.test/same.png")
        );
    }

    #[tokio::test]
    async fn a_changed_picture_alone_is_written_through() {
        let stored = relogin_with(
            "sub-piconly@example.com",
            identity_with_profile(
                "piconly@example.com",
                "Same Name",
                "https://idp.test/old.png",
            ),
            identity_with_profile(
                "piconly@example.com",
                "Same Name",
                "https://idp.test/new.png",
            ),
        )
        .await;

        assert_eq!(stored.display_name, "Same Name");
        assert_eq!(
            stored.avatar_url.as_deref(),
            Some("https://idp.test/new.png")
        );
    }

    #[tokio::test]
    async fn a_changed_name_or_picture_at_the_idp_is_written_through_on_the_next_login() {
        let stored = relogin_with(
            "sub-changing@example.com",
            identity_with_profile(
                "changing@example.com",
                "Old Name",
                "https://idp.test/old.png",
            ),
            identity_with_profile(
                "changing@example.com",
                "New Name",
                "https://idp.test/new.png",
            ),
        )
        .await;

        assert_eq!(stored.display_name, "New Name");
        assert_eq!(
            stored.avatar_url.as_deref(),
            Some("https://idp.test/new.png")
        );
    }

    // ─── Sign-in records (NFR-403) ─────────────────────────────────────────

    use beam_domain::models::{AdminLogCategory, AdminLogLevel};

    /// Every `Auth` entry the harness's admin log holds, oldest first, as its
    /// level and details.
    async fn sign_in_records(harness: &Harness) -> Vec<(AdminLogLevel, Value)> {
        let mut entries = harness
            .admin_log
            .list_by_category(AdminLogCategory::Auth, 100, 0)
            .await
            .unwrap();
        entries.reverse();
        entries
            .into_iter()
            .map(|entry| (entry.level, entry.details.unwrap_or(Value::Null)))
            .collect()
    }

    /// Process log output, captured for one test.
    #[derive(Clone, Default)]
    pub(crate) struct CapturedLogs(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLogs {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl CapturedLogs {
        /// Captures every event on this thread until the guard drops.
        pub(crate) fn install(&self) -> tracing::subscriber::DefaultGuard {
            Self::keep_every_callsite_live();
            let logs = self.clone();
            tracing::subscriber::set_default(
                tracing_subscriber::fmt()
                    .with_ansi(false)
                    .with_max_level(tracing::Level::INFO)
                    .with_writer(move || logs.clone())
                    .finish(),
            )
        }
    }

    /// A process-wide subscriber that takes no event but never lets a
    /// callsite be switched off.
    ///
    /// `tracing` caches each callsite's interest across every thread. A
    /// callsite another test thread registers while no capturing subscriber is
    /// live is cached as "never", and its events then skip this thread's
    /// subscriber too, so a capture loses events at random under the parallel
    /// test runner. With this as the global default every callsite is at
    /// least "sometimes", which asks the current thread's subscriber each
    /// time.
    struct EveryCallsite;

    impl tracing::Subscriber for EveryCallsite {
        fn register_callsite(
            &self,
            _metadata: &'static tracing::Metadata<'static>,
        ) -> tracing::subscriber::Interest {
            tracing::subscriber::Interest::sometimes()
        }

        fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
            false
        }

        /// What the captures here read, so `debug` and `trace` callsites stay
        /// off unless another subscriber asks for them.
        fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
            Some(tracing::level_filters::LevelFilter::INFO)
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn event(&self, _event: &tracing::Event<'_>) {}

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}
    }

    impl CapturedLogs {
        fn keep_every_callsite_live() {
            static INSTALLED: std::sync::Once = std::sync::Once::new();
            INSTALLED.call_once(|| {
                // Another test may have set one first; either way callsites
                // are then decided per thread.
                let _ = tracing::subscriber::set_global_default(EveryCallsite);
            });
        }

        pub(crate) fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    /// NFR-403: a failed and a successful browser sign-in each reach the
    /// process log and the admin log, with the account, the method and the
    /// outcome -- and none of the round-trip's secrets: not the session
    /// token, the authorization code, the state, the nonce or the PKCE
    /// verifier.
    #[tokio::test]
    async fn a_failed_and_a_successful_sign_in_are_logged_without_secrets() {
        let logs = CapturedLogs::default();
        let _guard = logs.install();

        let failing = make_harness(FakeOidcClient::with_exchange_error("the code was refused"));
        let (state_cookie, _) = do_login(&failing, None).await;
        let failed_begin = failing.oidc_client.last_begin().unwrap();
        do_callback(&failing, &state_cookie, &failed_begin.state)
            .await
            .assert_status(StatusCode::BAD_REQUEST);

        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));
        let (state_cookie, _) = do_login(&harness, None).await;
        let begin = harness.oidc_client.last_begin().unwrap();
        let response = do_callback(&harness, &state_cookie, &begin.state).await;
        response.assert_status(StatusCode::FOUND);
        let token = live_cookie(&response, SESSION_COOKIE)
            .expect("a session")
            .to_owned();
        let user = harness
            .user_repo
            .find_by_oidc_identity("https://dex.test", "subj-1")
            .await
            .unwrap()
            .expect("provisioned");

        let failure = sign_in_records(&failing).await;
        assert_eq!(failure.len(), 1, "{failure:?}");
        let (level, details) = &failure[0];
        assert_eq!(*level, AdminLogLevel::Warning);
        assert_eq!(details["method"], "browser");
        assert_eq!(details["outcome"], "verification_failed");
        assert!(
            details["error"]
                .as_str()
                .is_some_and(|error| error.contains("the code was refused")),
            "{details}"
        );

        let success = sign_in_records(&harness).await;
        assert_eq!(success.len(), 1, "{success:?}");
        let (level, details) = &success[0];
        assert_eq!(*level, AdminLogLevel::Info);
        assert_eq!(details["method"], "browser");
        assert_eq!(details["outcome"], "signed_in");
        assert_eq!(details["user_id"], user.id.to_string());

        let logged = logs.text();
        assert!(logged.contains("WARN"), "{logged}");
        assert!(logged.contains("verification_failed"), "{logged}");
        assert!(
            logged.contains(&format!("User {} signed in", user.id)),
            "{logged}"
        );

        let stored = format!("{failure:?} {success:?}");
        for secret in [
            token.as_str(),
            "fake-code",
            begin.state.as_str(),
            begin.nonce.as_str(),
            begin.pkce_verifier.as_str(),
            failed_begin.state.as_str(),
            failed_begin.nonce.as_str(),
            failed_begin.pkce_verifier.as_str(),
        ] {
            assert!(!logged.contains(secret), "{secret} reached the process log");
            assert!(!stored.contains(secret), "{secret} reached the admin log");
        }
    }

    /// A callback this server never began -- a forged or replayed one -- is
    /// logged for the operator but never stored, so nobody can fill the admin
    /// log with requests alone.
    #[tokio::test]
    async fn a_callback_this_server_did_not_begin_is_logged_but_not_stored() {
        let logs = CapturedLogs::default();
        let _guard = logs.install();
        let harness = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));

        do_callback(&harness, "forged-state", "forged-state")
            .await
            .assert_status(StatusCode::BAD_REQUEST);
        harness
            .client
            .get("/v1/auth/callback?error=access_denied")
            .send()
            .await
            .assert_status(StatusCode::BAD_REQUEST);

        assert!(sign_in_records(&harness).await.is_empty());
        let logged = logs.text();
        assert!(logged.contains("attempt_invalid"), "{logged}");
        assert!(logged.contains("idp_error"), "{logged}");
        assert!(!logged.contains("forged-state"), "{logged}");
    }

    // ─── sign-in metrics (#458) ────────────────────────────────────────────

    /// `beam_auth_logins_total{flow="browser"}`: a refused exchange is a
    /// failure, an account store that cannot answer is an error, and a minted
    /// session a success -- each counted once, under its own result.
    #[tokio::test]
    async fn each_callback_is_counted_as_a_browser_sign_in_by_result() {
        use crate::routes::test_support::Recorded;

        let recorder = metrics_util::debugging::DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _local = metrics::set_default_local_recorder(&recorder);
        // Sign-ins by result since the previous call, which drains them.
        let logins = || {
            let recorded = Recorded::of(&snapshotter);
            ["success", "failure", "error"].map(|result| {
                recorded
                    .counter(
                        "beam_auth_logins_total",
                        &[("flow", "browser"), ("result", result)],
                    )
                    .unwrap_or(0)
            })
        };

        let refused = make_harness(FakeOidcClient::with_exchange_error("bad code"));
        let (state_cookie, _) = do_login(&refused, None).await;
        let begin = refused.oidc_client.last_begin().unwrap();
        do_callback(&refused, &state_cookie, &begin.state)
            .await
            .assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(
            logins(),
            [0, 1, 0],
            "a refusal is a failure: the IdP's verdict, not a fault"
        );

        let broken = make_harness_over_users(
            FakeOidcClient::with_identity(identity("user@example.com", true)),
            Arc::new(FailingUserRepository::new(
                InMemoryUserRepository::default(),
                UserRepositoryOperation::FindByOidcIdentity,
            )),
        );
        let (state_cookie, _) = do_login(&broken, None).await;
        let begin = broken.oidc_client.last_begin().unwrap();
        do_callback(&broken, &state_cookie, &begin.state)
            .await
            .assert_status(StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            logins(),
            [0, 0, 1],
            "a store that cannot answer is an error"
        );

        let working = make_harness(FakeOidcClient::with_identity(identity(
            "user@example.com",
            true,
        )));
        login_and_get_session_cookie(&working, "user@example.com").await;
        assert_eq!(logins(), [1, 0, 0]);
    }
}
