//! Subcutaneous tests for an app's sign-in through the system browser
//! (ADR-0024).
//!
//! These drive the whole flow through the router the process serves --
//! `create_router`, with its same-origin check, rate limiters and response
//! headers -- over a `FakeOidcClient` and the in-memory stores, all on one
//! `TestClock`. No IdP, no browser, no Postgres (NFR-201).

use std::sync::Arc;
use std::time::Duration;

use beam_auth::utils::app_login::{CODE_TTL_SECS, TICKET_TTL_SECS};
use beam_auth::utils::app_login_store::in_memory::InMemoryAppLoginStore;
use beam_auth::utils::app_login_store::{
    AppChallenge, AppLogin, AppLoginStore, AppLoginStoreError, Stage,
};
use beam_auth::utils::oidc::OidcIdentity;
use beam_auth::utils::oidc::fake::FakeOidcClient;
use beam_auth::utils::oidc_config::OidcRuntimeConfig;
use beam_auth::utils::opaque_token;
use beam_auth::utils::pending_auth_store::in_memory::InMemoryPendingAuthStore;
use beam_auth::utils::repository::UserRepository;
use beam_auth::utils::repository::in_memory::InMemoryUserRepository;
use beam_auth::utils::session_store::in_memory::InMemorySessionStore;
use beam_domain::models::{AdminLog, AdminLogCategory};
use beam_domain::repositories::AdminLogRepository;
use beam_domain::services::TestClock;
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};
use serde_json::{Value, json};

use crate::bootstrap::AllowedOrigins;
use crate::routes::auth::STATE_COOKIE;
use crate::routes::create_router;
use crate::routes::session_auth::SESSION_COOKIE;
use crate::routes::test_support::make_app_state_full;
use crate::services::health::InMemoryDependencyProbe;
use crate::state::{AppServices, AppState};

const ERRORS: &str = "https://beam.justinchung.net/reference/errors/";
const VERIFIER: &str = "a-verifier-only-the-app-that-began-this-sign-in-has";
const SERVER_URL: &str = "https://beam.example";
/// What an operator's own policy looks like; the page must not be served it.
const OPERATOR_POLICY: &str = "default-src 'self'";

struct Harness {
    client: TestClient<AppState>,
    oidc: Arc<FakeOidcClient>,
    logins: Arc<InMemoryAppLoginStore>,
    users: Arc<InMemoryUserRepository>,
    clock: Arc<TestClock>,
    admin_log: Arc<dyn AdminLogRepository>,
}

fn identity(name: &str) -> OidcIdentity {
    OidcIdentity {
        issuer: "https://dex.test".to_owned(),
        subject: "phone-user".to_owned(),
        email: Some("phone@example.com".to_owned()),
        email_verified: true,
        name: Some(name.to_owned()),
        picture: None,
        claims: json!({}),
    }
}

fn harness() -> Harness {
    harness_over(FakeOidcClient::with_identity(identity("Phone User")), None)
}

/// The served router over `oidc`, with `store` in place of the in-memory one
/// where a test needs it to fail.
fn harness_over(oidc: FakeOidcClient, store: Option<Arc<dyn AppLoginStore>>) -> Harness {
    let clock = Arc::new(TestClock::new());
    let oidc = Arc::new(oidc);
    let logins = Arc::new(InMemoryAppLoginStore::new(clock.clone()));
    let users = Arc::new(InMemoryUserRepository::new(clock.clone()));

    let base = make_app_state_full(
        |config| {
            config.server_url = SERVER_URL.to_owned();
            config.cookie_secure = Some(true);
            config.response_headers.content_security_policy =
                crate::bootstrap::parse_content_security_policy(OPERATOR_POLICY).unwrap();
        },
        clock.clone(),
        Arc::new(InMemoryDependencyProbe::healthy()),
        None,
    );
    let admin_log = base.services.admin_log.clone();
    let services = AppServices {
        user_repo: users.clone(),
        session_store: Arc::new(InMemorySessionStore::new(clock.clone())),
        oidc_client: oidc.clone(),
        pending_auth_store: Arc::new(InMemoryPendingAuthStore::new(clock.clone())),
        app_login_store: store.unwrap_or_else(|| logins.clone()),
        oidc_config: OidcRuntimeConfig {
            cookie_secure: true,
            session_idle_days: base.config.session_idle_days,
            session_max_days: base.config.session_max_days,
            ..base.services.oidc_config.clone()
        },
        ..base.services.clone()
    };
    let state = AppState::with_clock(
        base.config.clone(),
        services,
        base.probe.clone(),
        clock.clone(),
        None,
    );
    let service = create_router(&AllowedOrigins::none())
        .build(state)
        .expect("the served router describes itself");

    Harness {
        client: TestClient::new(service),
        oidc,
        logins,
        users,
        clock,
        admin_log,
    }
}

impl Harness {
    /// Asks how to begin, as the app does, and returns the path to open.
    async fn login_path(&self) -> String {
        let response = self
            .client
            .post("/v1/auth/app")
            .json(&json!({ "app_challenge": AppChallenge::of(VERIFIER).as_str() }))
            .send()
            .await;
        response.assert_status(StatusCode::OK);
        response.json::<Value>()["login_path"]
            .as_str()
            .expect("a path")
            .to_owned()
    }

    /// The browser's half up to the identity provider's callback, holding
    /// `session` as its own session where there is one.
    async fn callback_after(&self, login_path: &str, session: Option<&str>) -> TestResponse {
        self.callback_with(login_path, "code=idp-code", session)
            .await
    }

    /// As [`Self::callback_after`], where the identity provider sent the
    /// browser back with `answer` beside the state.
    async fn callback_with(
        &self,
        login_path: &str,
        answer: &str,
        session: Option<&str>,
    ) -> TestResponse {
        let login = self.client.get(login_path).send().await;
        login.assert_status(StatusCode::FOUND);
        let state = self.oidc.last_begin().expect("the IdP was asked").state;
        let mut cookies = format!("{STATE_COOKIE}={state}");
        if let Some(session) = session {
            cookies = format!("{cookies}; {SESSION_COOKIE}={session}");
        }
        self.client
            .get(&format!("/v1/auth/callback?{answer}&state={state}"))
            .header("Cookie", &cookies)
            .send()
            .await
    }

    /// The ticket of a confirmation page the user has yet to answer.
    async fn ticket(&self) -> String {
        let path = self.login_path().await;
        let page = self.callback_after(&path, None).await;
        page.assert_status(StatusCode::OK);
        ticket_of(page.text())
    }

    async fn confirm(&self, ticket: &str) -> TestResponse {
        self.confirm_from(ticket, SERVER_URL).await
    }

    async fn confirm_from(&self, ticket: &str, origin: &str) -> TestResponse {
        self.client
            .post("/v1/auth/app/confirm")
            .header("Origin", origin)
            .body(
                "application/x-www-form-urlencoded",
                format!("ticket={ticket}"),
            )
            .send()
            .await
    }

    /// A confirmed sign-in's code.
    async fn code(&self) -> String {
        let ticket = self.ticket().await;
        code_of(&self.confirm(&ticket).await)
    }

    async fn exchange(&self, code: &str, verifier: &str) -> TestResponse {
        self.client
            .post("/v1/auth/app/token")
            .header("User-Agent", "Beam/1.0 (Android)")
            .json(&json!({ "code": code, "verifier": verifier }))
            .send()
            .await
    }

    /// Every sign-in the admin log holds, oldest first.
    async fn sign_in_records(&self) -> Vec<AdminLog> {
        let mut entries = self
            .admin_log
            .list_by_category(AdminLogCategory::Auth, 100, 0)
            .await
            .unwrap();
        entries.reverse();
        entries
    }

    /// The details of each of [`Self::sign_in_records`].
    async fn record_details(&self) -> Vec<Value> {
        self.sign_in_records()
            .await
            .into_iter()
            .map(|record| record.details.unwrap_or_default())
            .collect()
    }

    /// Disables the account an earlier callback provisioned, and returns its ID.
    async fn disable_the_user(&self) -> String {
        let user = self
            .users
            .find_by_oidc_identity("https://dex.test", "phone-user")
            .await
            .unwrap()
            .expect("provisioned by the callback");
        self.users.set_disabled(user.id, true).await.unwrap();
        user.id.to_string()
    }

    /// The admin log holds one sign-in: the app's, refused because `user_id` is
    /// disabled.
    async fn assert_only_record_is_disabled(&self, user_id: &str) {
        let details = self.record_details().await;
        assert_eq!(details.len(), 1, "{details:?}");
        assert_eq!(details[0]["method"], "app");
        assert_eq!(details[0]["outcome"], "account_disabled");
        assert_eq!(details[0]["user_id"], user_id);
    }
}

/// The hidden field's value in the confirmation page.
fn ticket_of(page: &str) -> String {
    page.split_once(r#"name="ticket" value=""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .expect("the page carries a ticket")
        .0
        .to_owned()
}

/// The code in a confirmation's redirect.
fn code_of(response: &TestResponse) -> String {
    response.assert_status(StatusCode::SEE_OTHER);
    response
        .header("location")
        .expect("a Location")
        .strip_prefix("net.justinchung.beam://sign-in?code=")
        .expect("the app's own address")
        .to_owned()
}

fn problem(name: &str) -> String {
    format!("{ERRORS}#{name}")
}

#[track_caller]
fn assert_refused(response: &TestResponse) {
    response
        .assert_status(StatusCode::BAD_REQUEST)
        .assert_problem_type(&problem("app-login-invalid"));
    assert!(!response.text().contains("session_token"));
}

// ─── The whole flow ───────────────────────────────────────────────────────────

/// The session belongs to the app: `GET /v1/me` accepts it, the session list
/// names the app rather than the browser, and the browser itself is given no
/// session at any point.
#[tokio::test]
async fn a_confirmed_sign_in_gives_the_app_a_session_and_the_browser_none() {
    let harness = harness();
    let path = harness.login_path().await;
    let page = harness.callback_after(&path, None).await;
    page.assert_status(StatusCode::OK);
    assert!(page.cookies().is_empty(), "{:?}", page.cookies());

    let confirmed = harness.confirm(&ticket_of(page.text())).await;
    assert!(confirmed.cookies().is_empty());
    assert_eq!(confirmed.header("cache-control"), Some("no-store"));

    let response = harness.exchange(&code_of(&confirmed), VERIFIER).await;
    response.assert_status(StatusCode::OK);
    assert_eq!(response.header("cache-control"), Some("no-store"));
    let body: Value = response.json();
    let cookie = format!(
        "{SESSION_COOKIE}={}",
        body["session_token"].as_str().expect("a token")
    );

    let me = harness
        .client
        .get("/v1/me")
        .header("Cookie", &cookie)
        .send()
        .await;
    me.assert_status(StatusCode::OK);
    assert_eq!(me.json::<Value>(), body["user"]);
    assert_eq!(body["user"]["email"], "phone@example.com");

    let sessions = harness
        .client
        .get("/v1/sessions")
        .header("Cookie", &cookie)
        .send()
        .await;
    let sessions: Value = sessions.json();
    let sessions = sessions["items"].as_array().expect("a list");
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(
        sessions[0]["device_hash"],
        beam_auth::utils::login::device_hash(Some("Beam/1.0 (Android)")),
        "the app's session, not the browser's"
    );
}

/// Signing an app in says nothing about the browser, which may be signed in as
/// somebody else: its session is neither replaced nor ended.
#[tokio::test]
async fn an_apps_sign_in_leaves_the_browsers_own_session_alone() {
    let harness = harness();
    let first = harness.code().await;
    let body: Value = harness.exchange(&first, VERIFIER).await.json();
    let browsers = body["session_token"].as_str().unwrap().to_owned();

    let path = harness.login_path().await;
    let page = harness.callback_after(&path, Some(&browsers)).await;
    page.assert_status(StatusCode::OK);
    let code = code_of(&harness.confirm(&ticket_of(page.text())).await);
    harness
        .exchange(&code, VERIFIER)
        .await
        .assert_status(StatusCode::OK);

    harness
        .client
        .get("/v1/me")
        .header("Cookie", &format!("{SESSION_COOKIE}={browsers}"))
        .send()
        .await
        .assert_status(StatusCode::OK);
}

/// Until the user confirms there is no code to steal, only a ticket -- which
/// is not one.
#[tokio::test]
async fn nothing_can_be_exchanged_before_the_user_confirms() {
    let harness = harness();
    let ticket = harness.ticket().await;
    assert_eq!(
        harness.logins.stored(),
        [(opaque_token::hash(&ticket), Stage::Ticket)],
        "kept by hash, as a ticket"
    );

    assert_refused(&harness.exchange(&ticket, VERIFIER).await);

    // The refused attempt cost the user nothing: they can still confirm.
    let code = code_of(&harness.confirm(&ticket).await);
    assert_eq!(
        harness.logins.stored(),
        [(opaque_token::hash(&code), Stage::Code)]
    );
}

// ─── The code ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_code_is_refused_the_second_time() {
    let harness = harness();
    let code = harness.code().await;
    harness
        .exchange(&code, VERIFIER)
        .await
        .assert_status(StatusCode::OK);

    assert_refused(&harness.exchange(&code, VERIFIER).await);
}

#[tokio::test]
async fn a_code_is_refused_once_it_expires() {
    let harness = harness();
    let code = harness.code().await;
    harness.clock.advance(Duration::from_secs(CODE_TTL_SECS));

    assert_refused(&harness.exchange(&code, VERIFIER).await);
}

/// The wrong verifier is another app that caught the code. It gets nothing, and
/// uses the code up, so guessing is not an option either.
#[tokio::test]
async fn a_code_is_refused_with_the_wrong_verifier_and_is_then_used_up() {
    let harness = harness();
    let code = harness.code().await;

    let wrong = harness.exchange(&code, "another-apps-verifier").await;
    assert_refused(&wrong);
    let unknown = harness.exchange("never-issued", VERIFIER).await;
    assert_eq!(
        wrong.json::<Value>()["detail"],
        unknown.json::<Value>()["detail"],
        "a holder of a stolen code learns nothing from the refusal"
    );

    assert_refused(&harness.exchange(&code, VERIFIER).await);
}

#[tokio::test]
async fn an_account_disabled_before_the_exchange_gets_no_session() {
    let harness = harness();
    let code = harness.code().await;
    let user_id = harness.disable_the_user().await;

    let response = harness.exchange(&code, VERIFIER).await;
    response
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(&problem("account-disabled"));
    assert!(!response.text().contains("session_token"));
    harness.assert_only_record_is_disabled(&user_id).await;
}

// ─── The callback ─────────────────────────────────────────────────────────────

/// An account disabled already is refused before there is anything to confirm:
/// no page, and no ticket behind it.
#[tokio::test]
async fn an_account_already_disabled_is_refused_at_the_callback() {
    let harness = harness();
    // The first sign-in provisions the account; its code is then used up.
    let code = harness.code().await;
    let user_id = harness.disable_the_user().await;
    harness.logins.consume(Stage::Code, &code).await.unwrap();
    assert!(harness.logins.stored().is_empty());

    let path = harness.login_path().await;
    let response = harness.callback_after(&path, None).await;

    response
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(&problem("account-disabled"));
    assert!(harness.logins.stored().is_empty(), "a ticket was stored");
    harness.assert_only_record_is_disabled(&user_id).await;
}

/// A sign-in that fails at the callback is the app's, not the browser's: it is
/// recorded and counted as one, and leaves nothing to confirm. Its answer
/// carries the operator's policy, as only the confirmation page does not.
#[tokio::test]
async fn a_sign_in_that_fails_at_the_callback_is_recorded_as_the_apps() {
    use crate::routes::test_support::Recorded;

    let recorder = metrics_util::debugging::DebuggingRecorder::new();
    let snapshotter = recorder.snapshotter();
    let _local = metrics::set_default_local_recorder(&recorder);

    let cases = [
        (
            FakeOidcClient::with_identity(identity("Phone User")),
            "session_state=x",
            "login-attempt-invalid",
            "attempt_invalid",
        ),
        (
            FakeOidcClient::with_exchange_error("the code has expired"),
            "code=idp-code",
            "login-failed",
            "verification_failed",
        ),
    ];
    for (oidc, answer, problem_name, outcome) in cases {
        let harness = harness_over(oidc, None);
        let path = harness.login_path().await;
        let response = harness.callback_with(&path, answer, None).await;

        response.assert_problem_type(&problem(problem_name));
        assert_eq!(
            response.header("content-security-policy"),
            Some(OPERATOR_POLICY),
            "{outcome}"
        );
        assert!(harness.logins.stored().is_empty(), "{outcome}");

        let recorded = Recorded::of(&snapshotter);
        let failures = |flow| {
            recorded
                .counter(
                    "beam_auth_logins_total",
                    &[("flow", flow), ("result", "failure")],
                )
                .unwrap_or(0)
        };
        assert_eq!((failures("app"), failures("browser")), (1, 0), "{outcome}");

        let details = harness.record_details().await;
        assert_eq!(details.len(), 1, "{details:?}");
        assert_eq!(details[0]["method"], "app");
        assert_eq!(details[0]["outcome"], outcome);
    }
}

// ─── The return address ───────────────────────────────────────────────────────

/// Whatever a request adds, at any step, the sign-in ends at the one address:
/// `code_of` accepts no other.
#[tokio::test]
async fn no_request_can_send_a_code_anywhere_else() {
    for extra in [
        "redirect=https://evil.example/",
        "redirect=/libraries",
        "redirect_uri=evil.app://sign-in",
        "return_to=https://evil.example/",
    ] {
        // One each: four sign-ins in a minute is more than the auth budget.
        let harness = harness();
        let path = format!("{}&{extra}", harness.login_path().await);
        let page = harness.callback_after(&path, None).await;
        page.assert_status(StatusCode::OK);
        assert!(!page.text().contains("evil"), "{extra}");
        let ticket = ticket_of(page.text());

        code_of(&harness.confirm(&format!("{ticket}&{extra}")).await);
    }
}

/// A login that quietly fell back would sign in the browser and leave the app
/// waiting.
#[tokio::test]
async fn a_malformed_challenge_is_refused_and_never_becomes_a_browser_login() {
    let harness = harness();
    for challenge in ["", "short", &"a".repeat(44)] {
        harness
            .client
            .post("/v1/auth/app")
            .json(&json!({ "app_challenge": challenge }))
            .send()
            .await
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(&problem("app-challenge-invalid"));
        harness
            .client
            .get(&format!("/v1/auth/login?app_challenge={challenge}"))
            .send()
            .await
            .assert_status(StatusCode::BAD_REQUEST)
            .assert_problem_type(&problem("app-challenge-invalid"));
    }
    assert!(harness.oidc.last_begin().is_none(), "the IdP was asked");
}

// ─── The confirmation ─────────────────────────────────────────────────────────

/// The page's own policy is what lets the form reach the app and nothing frame
/// it, so an operator's must not replace it.
#[tokio::test]
async fn the_page_is_served_with_its_own_policy_and_cannot_be_framed_or_cached() {
    let harness = harness();
    let path = harness.login_path().await;
    let page = harness.callback_after(&path, None).await;

    let policy = page.header("content-security-policy").expect("a policy");
    let nonce = page
        .text()
        .split_once("<style nonce=\"")
        .and_then(|(_, rest)| rest.split_once('"').map(|(nonce, _)| nonce.to_owned()))
        .expect("the page's one style carries a nonce");
    for directive in [
        "default-src 'none'",
        "form-action 'self' net.justinchung.beam:",
        "frame-ancestors 'none'",
        &format!("style-src 'nonce-{nonce}'"),
    ] {
        assert!(policy.contains(directive), "{directive} in {policy}");
    }
    assert_eq!(page.header("cache-control"), Some("no-store"));
    assert_eq!(page.header("x-frame-options"), Some("DENY"));
    assert_eq!(page.header("referrer-policy"), Some("same-origin"));
}

/// A display name is whatever the identity provider says it is.
#[tokio::test]
async fn a_name_cannot_put_markup_in_the_page() {
    let harness = harness_over(
        FakeOidcClient::with_identity(identity(r#"<script>'&"</script>"#)),
        None,
    );
    let path = harness.login_path().await;
    let page = harness.callback_after(&path, None).await;
    let page = page.text();

    assert!(!page.contains("<script"), "{page}");
    assert!(
        page.contains("&lt;script&gt;&#39;&amp;&quot;&lt;/script&gt; (phone@example.com)"),
        "{page}"
    );
}

#[tokio::test]
async fn a_page_confirms_once_and_only_while_it_is_fresh() {
    let harness = harness();
    let ticket = harness.ticket().await;
    code_of(&harness.confirm(&ticket).await);
    assert_refused(&harness.confirm(&ticket).await);

    let stale = harness.ticket().await;
    harness.clock.advance(Duration::from_secs(TICKET_TTL_SECS));
    assert_refused(&harness.confirm(&stale).await);
}

/// Another site cannot confirm for the user, even holding a ticket.
#[tokio::test]
async fn another_origin_cannot_confirm() {
    let harness = harness();
    let ticket = harness.ticket().await;

    harness
        .confirm_from(&ticket, "https://evil.example")
        .await
        .assert_status(StatusCode::FORBIDDEN)
        .assert_problem_type(&problem("cross-origin-rejected"));

    code_of(&harness.confirm(&ticket).await);
}

// ─── What is recorded ─────────────────────────────────────────────────────────

/// NFR-403: a completed sign-in and a code presented without its verifier are
/// recorded, with no secret among them. An unknown code is not: any request can
/// present one. Each sign-in counts once, when it ends.
#[tokio::test]
async fn each_sign_in_is_recorded_and_counted_when_it_ends() {
    use crate::routes::test_support::Recorded;

    let recorder = metrics_util::debugging::DebuggingRecorder::new();
    let snapshotter = recorder.snapshotter();
    let _local = metrics::set_default_local_recorder(&recorder);
    let logins = || {
        let recorded = Recorded::of(&snapshotter);
        ["success", "failure", "error"].map(|result| {
            recorded
                .counter(
                    "beam_auth_logins_total",
                    &[("flow", "app"), ("result", result)],
                )
                .unwrap_or(0)
        })
    };

    let harness = harness();
    let good = harness.code().await;
    assert_eq!(logins(), [0, 0, 0], "confirming ends nothing");
    let body: Value = harness.exchange(&good, VERIFIER).await.json();
    assert_eq!(logins(), [1, 0, 0]);

    let stolen = harness.code().await;
    harness.exchange(&stolen, "another-apps-verifier").await;
    harness.exchange("never-issued", VERIFIER).await;
    assert_eq!(logins(), [0, 2, 0]);

    let records = harness.sign_in_records().await;
    let details = harness.record_details().await;
    assert_eq!(
        details
            .iter()
            .map(|entry| (entry["method"].as_str(), entry["outcome"].as_str()))
            .collect::<Vec<_>>(),
        [
            (Some("app"), Some("signed_in")),
            (Some("app"), Some("wrong_verifier"))
        ]
    );
    let everything = format!("{records:?}");
    for secret in [
        good.as_str(),
        stolen.as_str(),
        VERIFIER,
        "another-apps-verifier",
        body["session_token"].as_str().unwrap(),
    ] {
        assert!(!everything.contains(secret), "{secret} in {everything}");
    }
}

/// A store that fails every call: a database outage, as the handlers see one.
#[derive(Debug)]
struct FailingAppLogins;

#[async_trait::async_trait]
impl AppLoginStore for FailingAppLogins {
    async fn create(
        &self,
        _: Stage,
        _: &str,
        _: &AppLogin,
        _: u64,
    ) -> Result<(), AppLoginStoreError> {
        Err(crate::routes::test_support::outage().into())
    }

    async fn consume(&self, _: Stage, _: &str) -> Result<Option<AppLogin>, AppLoginStoreError> {
        Err(crate::routes::test_support::outage().into())
    }
}

/// NFR-205: an outage is a 500 at every step, never a page that cannot be
/// confirmed or a refusal that blames the code.
#[tokio::test]
async fn a_store_failure_is_a_500_at_every_step() {
    let harness = harness_over(
        FakeOidcClient::with_identity(identity("Phone User")),
        Some(Arc::new(FailingAppLogins)),
    );
    let path = harness.login_path().await;

    for response in [
        harness.callback_after(&path, None).await,
        harness.confirm("a-ticket").await,
        harness.exchange("a-code", VERIFIER).await,
    ] {
        response
            .assert_status(StatusCode::INTERNAL_SERVER_ERROR)
            .assert_problem_type(&problem("internal"));
    }
}
