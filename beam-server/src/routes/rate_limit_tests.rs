//! Subcutaneous tests for the token bucket behind [`BeamRateLimit`].
//!
//! Kynos owns the 429, the `Retry-After` and the `X-RateLimit-*` triple; Beam
//! owns the bucket and the key. So these drive a real `RateLimit` interceptor
//! over a one-route router and assert what a client actually receives, which
//! is the only place the two halves meet.
//!
//! Time moves through `AppState::clock()` -- a `TestClock` the harness holds a
//! handle to -- so the test that proves a bucket *refills* moves the clock
//! rather than sleeping (AGENTS.md's canonical time seam).
//!
//! The client is set with `TestRequest::peer`, not with `X-Forwarded-For`:
//! Kynos resolves the client through the router's trusted-proxy policy, and
//! unless a test turns on `rate_limit_trust_forwarded_for` this router trusts
//! nobody.

use std::sync::Arc;
use std::time::Duration;

use beam_domain::services::TestClock;
use kynos::extract::body::text::Text;
use kynos::http::StatusCode;
use kynos::prelude::*;
use kynos::test::{TestClient, TestResponse};

use super::{BeamRateLimit, Class};
use crate::config::ServerConfig;
use crate::routes::test_support::make_app_state_with_clock;
use crate::state::AppState;

/// The socket every request arrives on unless a test says otherwise.
const CLIENT: &str = "203.0.113.7:41000";

/// A second socket, for the tests about who shares a bucket with whom.
const OTHER_CLIENT: &str = "198.51.100.9:41000";

/// A route that does nothing, so the only thing under test is the limiter.
#[kynos::get("/probe", operation_id = "rateLimitProbe")]
async fn probe() -> Text {
    Text("ok".to_owned())
}

/// A limiter plus a handle to its clock, so a test can both drive requests and
/// move time.
struct Harness {
    client: TestClient<AppState>,
    clock: Arc<TestClock>,
}

/// One limiter of `class`, over a configuration the caller writes.
fn harness(class: Class, adjust: impl FnOnce(&mut ServerConfig)) -> Harness {
    let clock = Arc::new(TestClock::new());
    let state = make_app_state_with_clock(adjust, clock.clone());
    // The same mapping `main` applies, so the trusted-proxy tests below drive
    // the policy the server actually runs with.
    let proxies = state
        .config
        .trusted_proxy_policy()
        .expect("the test configuration names valid networks");
    let service = Router::new()
        .mount(kynos::routes![probe])
        .intercept(BeamRateLimit::interceptor(class))
        .trusted_proxies(proxies)
        .build(state)
        .expect("the probe router describes itself");

    Harness {
        client: TestClient::new(service),
        clock,
    }
}

/// An auth-class limiter with `per_minute` of burst.
///
/// The search ceiling is set far apart so a limiter reading the wrong key
/// would be visible rather than coincidentally correct.
fn auth(per_minute: u32) -> Harness {
    harness(Class::Auth, |config| {
        config.rate_limit_auth_per_minute = per_minute;
        config.rate_limit_search_per_minute = 1_000;
    })
}

/// One GET from `peer`.
async fn get(client: &TestClient<AppState>, peer: &str) -> TestResponse {
    client
        .get("/probe")
        .peer(peer.parse().expect("a socket address a test wrote"))
        .send()
        .await
}

/// The value of one `X-RateLimit-*` field, as the number it is.
fn field(response: &TestResponse, name: &str) -> u64 {
    response
        .header(name)
        .unwrap_or_else(|| panic!("`{name}` must be on every rate-limited response"))
        .parse()
        .unwrap_or_else(|_| panic!("`{name}` must be a whole number"))
}

#[tokio::test]
async fn a_burst_is_allowed_and_then_refused_with_a_problem_document() {
    // Burst capacity == 3; the 4th request in the same instant is refused.
    let Harness { client, .. } = auth(3);

    for spent in 0..3 {
        let response = get(&client, CLIENT).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "request {spent} is within the burst"
        );
        assert_eq!(
            field(&response, "x-ratelimit-remaining"),
            2 - spent,
            "each allowed request must spend exactly one token"
        );
        assert_eq!(field(&response, "x-ratelimit-limit"), 3);
    }

    let response = get(&client, CLIENT).await;
    response.assert_status(StatusCode::TOO_MANY_REQUESTS);

    // Retry-After is a positive whole number of seconds, and the triple agrees
    // with it: nothing left, and the window resets when the retry says.
    let retry_after = field(&response, "retry-after");
    assert!(retry_after >= 1, "Retry-After should be at least 1s");
    assert_eq!(field(&response, "x-ratelimit-remaining"), 0);
    assert_eq!(field(&response, "x-ratelimit-limit"), 3);
    assert_eq!(field(&response, "x-ratelimit-reset"), retry_after);

    // The refusal is RFC 9457, not the `{"error": ...}` shape Salvo's handler
    // wrote, and it names itself: a client branches on the code to wait out
    // `Retry-After` rather than reading the status alone.
    response.assert_problem_type("https://beam.justinchung.net/reference/errors/#rate-limited");
    assert_eq!(
        response.header("content-type"),
        Some("application/problem+json")
    );
    let document: serde_json::Value = response.json();
    assert_eq!(document["status"], 429);
}

/// `beam_rate_limited_total{route_class}` (#458) counts each refusal under the
/// budget that ran out, and never an allowed request.
#[tokio::test]
async fn each_refusal_is_counted_under_its_class() {
    use crate::routes::test_support::Recorded;

    let recorder = metrics_util::debugging::DebuggingRecorder::new();
    let snapshotter = recorder.snapshotter();
    let _local = metrics::set_default_local_recorder(&recorder);
    // Refusals as `[auth, search]` since the previous call, which drains them.
    let refused = || {
        let recorded = Recorded::of(&snapshotter);
        ["auth", "search"].map(|class| {
            recorded
                .counter("beam_rate_limited_total", &[("route_class", class)])
                .unwrap_or(0)
        })
    };

    let auth = auth(1);
    assert_eq!(get(&auth.client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(refused(), [0, 0], "an allowed request is not refused");
    for _ in 0..2 {
        assert_eq!(
            get(&auth.client, CLIENT).await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
    }
    assert_eq!(refused(), [2, 0]);

    let search = harness(Class::Search, |config| {
        config.rate_limit_search_per_minute = 1;
    });
    get(&search.client, CLIENT).await;
    get(&search.client, CLIENT)
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused(), [0, 1], "each refusal is its own class's");
}

#[tokio::test]
async fn distinct_clients_get_independent_budgets() {
    // Capacity 1: each distinct client gets its own single token.
    let Harness { client, .. } = auth(1);

    assert_eq!(get(&client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    assert_eq!(
        get(&client, OTHER_CLIENT).await.status(),
        StatusCode::OK,
        "a second client is unaffected by the first's exhaustion"
    );
}

/// The security property the old per-limiter `trust_forwarded_for` flag could
/// not provide: the bucket is chosen by the router's trusted-proxy policy, and
/// this router trusts nobody, so a client cannot name its own bucket.
#[tokio::test]
async fn an_untrusted_forwarded_for_cannot_buy_a_fresh_budget() {
    let Harness { client, .. } = auth(1);

    let first = client
        .get("/probe")
        .peer(CLIENT.parse().unwrap())
        .header("X-Forwarded-For", "1.1.1.1")
        .send()
        .await;
    assert_eq!(first.status(), StatusCode::OK);

    let second = client
        .get("/probe")
        .peer(CLIENT.parse().unwrap())
        .header("X-Forwarded-For", "2.2.2.2")
        .send()
        .await;
    assert_eq!(
        second.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "a spoofed X-Forwarded-For must not pick a bucket while no proxy is trusted"
    );
}

/// An auth-class limiter with a burst of one, behind a trusted proxy.
fn behind_a_trusted_proxy() -> Harness {
    harness(Class::Auth, |config| {
        config.rate_limit_trust_forwarded_for = true;
        config.rate_limit_auth_per_minute = 1;
    })
}

/// One GET that arrives through the proxy at `CLIENT`, carrying `header`.
async fn through_the_proxy(
    client: &TestClient<AppState>,
    header: &str,
    value: &str,
) -> TestResponse {
    client
        .get("/probe")
        .peer(CLIENT.parse().unwrap())
        .header(header, value)
        .send()
        .await
}

/// With `BEAM_RATE_LIMIT_TRUST_FORWARDED_FOR` on, the hop the proxy appended
/// to `X-Forwarded-For` is the client: two clients behind one proxy get two
/// buckets, and the same client keeps its own however many proxies it shares.
#[tokio::test]
async fn a_trusted_forwarded_for_keys_the_bucket() {
    let Harness { client, .. } = behind_a_trusted_proxy();

    assert_eq!(
        through_the_proxy(&client, "X-Forwarded-For", "192.0.2.1")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        through_the_proxy(&client, "X-Forwarded-For", "192.0.2.1")
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the same forwarded client spends the same bucket"
    );
    assert_eq!(
        through_the_proxy(&client, "X-Forwarded-For", "192.0.2.2")
            .await
            .status(),
        StatusCode::OK,
        "a second client behind the same proxy has a budget of its own"
    );
}

/// Trusting is trusting `X-Forwarded-For` only. A `Forwarded` the client wrote
/// is not a field the proxy appended to, so varying it must not buy a fresh
/// budget: every such request is keyed by the peer and shares one bucket.
#[tokio::test]
async fn a_client_written_forwarded_does_not_key_the_bucket() {
    let Harness { client, .. } = behind_a_trusted_proxy();

    assert_eq!(
        through_the_proxy(&client, "Forwarded", "for=192.0.2.1")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        through_the_proxy(&client, "Forwarded", "for=192.0.2.2")
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS,
        "a `Forwarded` must not pick a bucket when only `X-Forwarded-For` is trusted"
    );
}

/// `BEAM_TRUSTED_PROXIES` keys the limiter too: the router has one policy, so
/// a listed proxy's clients get a bucket each, and a peer outside the list is
/// keyed by itself however its `X-Forwarded-For` varies (issue #200).
#[tokio::test]
async fn a_listed_proxy_keys_the_bucket_and_an_unlisted_peer_does_not() {
    let Harness { client, .. } = harness(Class::Auth, |config| {
        config.trusted_proxies = vec!["203.0.113.0/24".to_owned()];
        config.rate_limit_auth_per_minute = 1;
    });

    for forwarded in ["192.0.2.1", "192.0.2.2"] {
        assert_eq!(
            through_the_proxy(&client, "X-Forwarded-For", forwarded)
                .await
                .status(),
            StatusCode::OK,
            "{forwarded} behind the listed proxy has a budget of its own"
        );
    }

    let unlisted = |forwarded: &'static str| {
        client
            .get("/probe")
            .peer(OTHER_CLIENT.parse().unwrap())
            .header("X-Forwarded-For", forwarded)
            .send()
    };
    assert_eq!(unlisted("192.0.2.3").await.status(), StatusCode::OK);
    assert_eq!(
        unlisted("192.0.2.4").await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "an unlisted peer cannot buy a fresh budget by varying the header"
    );
}

#[tokio::test]
async fn a_blocked_client_recovers_after_the_clock_advances() {
    // Capacity 1, refill 1/60 per second. Spend the token, get blocked, then
    // advance a full minute so exactly one token has accrued.
    let Harness { client, clock } = auth(1);

    assert_eq!(get(&client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    clock.advance(Duration::from_secs(60));

    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::OK,
        "a full token should have refilled after 60s"
    );
}

#[tokio::test]
async fn a_partial_wait_refills_proportionally_rather_than_wholesale() {
    // The refill is `elapsed * refill_per_sec`. The recovery test above waits a
    // full window, where the result is clamped to capacity either way -- so it
    // cannot tell that multiplication from an addition. Waiting for *part* of a
    // window is what distinguishes them: 30s at 10/minute is exactly 5 tokens,
    // not 10.
    let Harness { client, clock } = auth(10);

    for spent in 0..10 {
        assert_eq!(
            get(&client, CLIENT).await.status(),
            StatusCode::OK,
            "burst request {spent} is within capacity"
        );
    }
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    clock.advance(Duration::from_secs(30));

    for spent in 0..5 {
        assert_eq!(
            get(&client, CLIENT).await.status(),
            StatusCode::OK,
            "half a window refills half the budget; request {spent} of 5"
        );
    }
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the sixth request is past what 30 seconds bought"
    );
}

#[tokio::test]
async fn retry_after_reflects_the_wait_for_a_whole_token() {
    // A client that honours `Retry-After` must not come back to another 429.
    // At 1/minute an exhausted bucket needs the full 60 seconds.
    let Harness { client, clock } = auth(1);
    assert_eq!(get(&client, CLIENT).await.status(), StatusCode::OK);

    let response = get(&client, CLIENT).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after = field(&response, "retry-after");
    assert_eq!(retry_after, 60);

    clock.advance(Duration::from_secs(retry_after - 1));
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "one second early is still too early"
    );
    clock.advance(Duration::from_secs(1));
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::OK,
        "waiting exactly as long as instructed must work"
    );
}

/// The classes exist only to name which config key supplies `per_minute`,
/// so the thing worth asserting is that each reads its own.
#[tokio::test]
async fn each_class_enforces_its_own_configured_ceiling() {
    let auth = harness(Class::Auth, |config| {
        config.rate_limit_auth_per_minute = 1;
        config.rate_limit_search_per_minute = 1_000;
    });
    assert_eq!(get(&auth.client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(
        get(&auth.client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the auth class must spend the auth budget, not the search one"
    );

    let search = harness(Class::Search, |config| {
        config.rate_limit_auth_per_minute = 1_000;
        config.rate_limit_search_per_minute = 1;
    });
    assert_eq!(get(&search.client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(
        get(&search.client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the search class must spend the search budget, not the auth one"
    );

    let device_poll = harness(Class::DevicePoll, |config| {
        config.rate_limit_auth_per_minute = 1_000;
        config.rate_limit_search_per_minute = 1_000;
        config.rate_limit_device_poll_per_minute = 1;
    });
    assert_eq!(
        get(&device_poll.client, CLIENT).await.status(),
        StatusCode::OK
    );
    let refused = get(&device_poll.client, CLIENT).await;
    assert_eq!(
        refused.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the device-poll class must spend its own budget"
    );
    assert_eq!(field(&refused, "x-ratelimit-limit"), 1);
}

#[tokio::test]
async fn separate_limiter_instances_keep_separate_state() {
    // As mounted: one instance per group, so exhausting the budget on one
    // group leaves the other untouched even at the same ceiling.
    let first = auth(1);
    let second = auth(1);

    assert_eq!(get(&first.client, CLIENT).await.status(), StatusCode::OK);
    assert_eq!(
        get(&first.client, CLIENT).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    assert_eq!(get(&second.client, CLIENT).await.status(), StatusCode::OK);
}

/// `BEAM_RATE_LIMIT_ENABLED=false` is a runtime exemption rather than an
/// unmounted interceptor, so the 429 stays declared and the headers stay on
/// the wire -- reporting the full quota, every request, past the ceiling.
#[tokio::test]
async fn disabling_the_limiter_allows_past_the_ceiling_and_reports_a_full_quota() {
    let Harness { client, .. } = harness(Class::Auth, |config| {
        config.rate_limit_enabled = false;
        config.rate_limit_auth_per_minute = 1;
    });

    for attempt in 0..5 {
        let response = get(&client, CLIENT).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "request {attempt} is past a ceiling nobody is enforcing"
        );
        assert_eq!(
            field(&response, "x-ratelimit-remaining"),
            field(&response, "x-ratelimit-limit"),
            "an exempt request spends nothing, so the quota stays full"
        );
    }
}

/// The router the process serves, over a configuration the caller writes --
/// so the groups and the limiters on them are the ones `rest_routes`
/// mounts, not a probe's.
fn served(adjust: impl FnOnce(&mut ServerConfig)) -> TestClient<AppState> {
    let state = make_app_state_with_clock(adjust, Arc::new(TestClock::new()));
    TestClient::new(
        crate::routes::create_router(&crate::bootstrap::AllowedOrigins::none())
            .build(state)
            .expect("the served router describes itself"),
    )
}

/// One request through the served router, from `peer`.
async fn send_from(
    client: &TestClient<AppState>,
    method: kynos::http::Method,
    path: &str,
    peer: &str,
) -> StatusCode {
    client
        .method(method, path)
        .peer(peer.parse().expect("a socket address a test wrote"))
        .send()
        .await
        .status()
}

/// The operations a sign-in is made of -- starting a browser login, finishing
/// one, starting a device login, and an app confirming and exchanging its code
/// -- spend one budget between them, as `rest_routes` groups them: spending it
/// on all but one leaves none for the last, whichever it is.
#[tokio::test]
async fn the_operations_of_a_sign_in_share_one_budget_through_the_served_router() {
    use kynos::http::Method;

    let operations = [
        (Method::GET, "/v1/auth/login"),
        (Method::GET, "/v1/auth/callback?state=s&code=c"),
        (Method::POST, "/v1/auth/device"),
        (Method::POST, "/v1/auth/app/confirm"),
        (Method::POST, "/v1/auth/app/token"),
    ];
    let all_but_one = u32::try_from(operations.len() - 1).unwrap();
    for refused in 0..operations.len() {
        let client = served(|config| {
            config.rate_limit_auth_per_minute = all_but_one;
            config.rate_limit_search_per_minute = 1_000;
            config.rate_limit_device_poll_per_minute = 1_000;
        });
        let spent = operations
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != refused);
        for (_, (method, path)) in spent {
            assert_ne!(
                send_from(&client, method.clone(), path, CLIENT).await,
                StatusCode::TOO_MANY_REQUESTS,
                "{path} is within the shared budget"
            );
        }
        let (method, path) = &operations[refused];
        assert_eq!(
            send_from(&client, method.clone(), path, CLIENT).await,
            StatusCode::TOO_MANY_REQUESTS,
            "{path} finds the budget the others spent"
        );
        assert_ne!(
            send_from(&client, method.clone(), path, OTHER_CLIENT).await,
            StatusCode::TOO_MANY_REQUESTS,
            "another client's budget is its own"
        );
    }
}

/// Browsing and people search are both searches and spend one budget, and
/// neither spends the auth budget.
#[tokio::test]
async fn browse_and_people_search_share_one_budget_through_the_served_router() {
    use kynos::http::Method;

    let client = served(|config| {
        config.rate_limit_auth_per_minute = 1_000;
        config.rate_limit_search_per_minute = 2;
    });

    assert_ne!(
        send_from(&client, Method::GET, "/v1/media", CLIENT).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_ne!(
        send_from(&client, Method::GET, "/v1/people?query=a", CLIENT).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        send_from(&client, Method::GET, "/v1/media", CLIENT).await,
        StatusCode::TOO_MANY_REQUESTS,
        "people search spent browse's budget"
    );
    assert_eq!(
        send_from(&client, Method::GET, "/v1/people?query=a", CLIENT).await,
        StatusCode::TOO_MANY_REQUESTS,
        "browse spent people search's budget"
    );
    assert_ne!(
        send_from(&client, Method::GET, "/v1/auth/login", CLIENT).await,
        StatusCode::TOO_MANY_REQUESTS,
        "the search budget is not the auth one"
    );
}

/// A request no client address can be resolved for is not a way past the
/// limit: Kynos's `ByClientAddress` keys every such request to one shared
/// bucket, so they are limited together -- and apart from any addressed
/// client's.
#[tokio::test]
async fn requests_with_no_client_address_share_one_budget() {
    let Harness { client, .. } = auth(1);

    // No `peer`: the request carries no connection, so no address.
    client
        .get("/probe")
        .send()
        .await
        .assert_status(StatusCode::OK);
    client
        .get("/probe")
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        get(&client, CLIENT).await.status(),
        StatusCode::OK,
        "an addressed client does not share the anonymous bucket"
    );
}

/// With the bucket map full of clients still spending, a new client is let
/// through without a bucket rather than evicting an active one -- the
/// documented fail-open -- and an active client is still limited.
#[test]
fn a_full_map_of_active_clients_fails_open_for_a_new_one() {
    let limiter = BeamRateLimit::new(Class::Auth);
    let now = std::time::Instant::now();
    let (capacity, refill) = (2.0, 2.0 / 60.0);

    for client in 0..BeamRateLimit::MAX_ENTRIES {
        let outcome = limiter.spend(&format!("client-{client}"), now, capacity, refill);
        assert_eq!(outcome.retry_after, None);
    }

    let newcomer = limiter.spend("newcomer", now, capacity, refill);
    assert_eq!(newcomer.retry_after, None, "a new client is let through");
    assert_eq!(newcomer.remaining, 2, "and charged nothing");
    let again = limiter.spend("newcomer", now, capacity, refill);
    assert_eq!(again.remaining, 2, "it was given no bucket to spend from");

    // An active client keeps its bucket and its limit.
    assert_eq!(
        limiter.spend("client-0", now, capacity, refill).retry_after,
        None
    );
    assert!(
        limiter
            .spend("client-0", now, capacity, refill)
            .retry_after
            .is_some(),
        "an active client is still limited"
    );
}

/// A full map whose clients have gone quiet is emptied of them, so a new
/// client gets a bucket of its own and is limited like any other.
#[test]
fn a_full_map_of_idle_clients_evicts_them_for_a_new_one() {
    let limiter = BeamRateLimit::new(Class::Auth);
    let start = std::time::Instant::now();
    let (capacity, refill) = (2.0, 2.0 / 60.0);

    for client in 0..BeamRateLimit::MAX_ENTRIES {
        limiter.spend(&format!("client-{client}"), start, capacity, refill);
    }
    // Long enough for every bucket to have refilled.
    let later = start + Duration::from_secs(120);

    assert_eq!(
        limiter.spend("newcomer", later, capacity, refill).remaining,
        1
    );
    assert_eq!(
        limiter.spend("newcomer", later, capacity, refill).remaining,
        0
    );
    assert!(
        limiter
            .spend("newcomer", later, capacity, refill)
            .retry_after
            .is_some(),
        "the newcomer has a bucket, and spends it"
    );
}
