use super::*;
use crate::utils::oidc::discovered::wire_tests::{CLIENT_ID, CLIENT_SECRET, FakeIdp};
use beam_domain::services::TestClock;

async fn connect(idp: &FakeIdp, clock: &Arc<TestClock>) -> Arc<RefreshingOidcClient> {
    Arc::new(
        RefreshingOidcClient::connect(
            OidcSettings {
                issuer: idp.issuer.clone(),
                client_id: CLIENT_ID.to_owned(),
                credential: ClientCredential::Secret {
                    secret: CLIENT_SECRET.to_owned(),
                    method: ClientAuthMethod::ClientSecretBasic,
                },
                redirect_url: "http://127.0.0.1/v1/auth/callback".to_owned(),
                scopes: vec!["openid".to_owned()],
            },
            clock.clone(),
        )
        .await
        .expect("a client secret asks nothing of the IdP"),
    )
}

/// A whole browser sign-in, for a token signed with whatever key the IdP
/// signs with now.
async fn sign_in(idp: &FakeIdp, client: &RefreshingOidcClient) -> Result<OidcIdentity, OidcError> {
    let begin = client.begin_auth().await?;
    let code = idp.authorize(&begin.auth_url).await;
    idp.will_issue(idp.id_token(&idp.issuer, CLIENT_ID, Some(&begin.nonce)));
    client
        .exchange_code(&code, &begin.pkce_verifier, &begin.nonce, None)
        .await
}

/// Let `run` reach its next sleep.
async fn until_waiting(clock: &TestClock) {
    while clock.waiter_count() == 0 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn an_idp_down_at_boot_signs_users_in_once_it_is_back() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    idp.set_down(true);
    let client = connect(&idp, &clock).await;
    let refused = client.begin_auth().await;
    assert!(
        matches!(refused, Err(OidcError::Discovery(ref reason)) if reason.contains("keeps trying")),
        "{refused:?}"
    );

    let running = client.clone();
    let run = tokio::spawn(async move { running.run().await });
    // Still down at the first retry, back for the second.
    until_waiting(&clock).await;
    clock.advance(Duration::from_secs(5));
    until_waiting(&clock).await;
    assert!(client.begin_auth().await.is_err());
    idp.set_down(false);
    clock.advance(Duration::from_secs(10));
    until_waiting(&clock).await;

    let identity = sign_in(&idp, &client).await.expect("the IdP is back");
    assert_eq!(identity.subject, "tv-user");
    run.abort();
}

#[tokio::test]
async fn a_key_rotated_in_since_discovery_is_fetched_by_the_sign_in_that_meets_it() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    sign_in(&idp, &client).await.expect("the first key");

    idp.rotate_key("second");
    // The same sign-in succeeds: its code is spent, so there is no retrying.
    sign_in(&idp, &client).await.expect("the second key");
    assert_eq!(idp.discoveries(), 2);
    // And the key is kept for the next one.
    sign_in(&idp, &client).await.expect("the second key again");
    assert_eq!(idp.discoveries(), 2);
}

#[tokio::test]
async fn a_device_sign_in_fetches_a_rotated_key_too() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    let started = client.begin_device_auth().await.unwrap();
    assert!(matches!(
        client.poll_device_token(&started.device_code).await,
        Ok(DevicePoll::Pending)
    ));

    idp.rotate_key("second");
    idp.will_issue(idp.id_token(&idp.issuer, CLIENT_ID, None));

    let polled = client.poll_device_token(&started.device_code).await;
    assert!(matches!(polled, Ok(DevicePoll::Complete(_))), "{polled:?}");
}

#[tokio::test]
async fn tokens_no_key_verifies_cost_the_idp_one_discovery_a_minute() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    // Signed with a key the IdP never publishes.
    idp.sign_with("unpublished");

    for _ in 0..3 {
        let refused = sign_in(&idp, &client).await;
        assert!(
            matches!(refused, Err(OidcError::ClaimsVerification(_))),
            "{refused:?}"
        );
    }
    assert_eq!(idp.discoveries(), 2, "one at boot, one for the unknown key");

    clock.advance(UNKNOWN_KEY_REFRESH_INTERVAL);
    assert!(sign_in(&idp, &client).await.is_err());
    assert_eq!(idp.discoveries(), 3);
}

#[tokio::test]
async fn a_token_refused_for_anything_but_its_key_fetches_no_keys() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    let begin = client.begin_auth().await.unwrap();
    let code = idp.authorize(&begin.auth_url).await;
    idp.will_issue(idp.id_token(&idp.issuer, "another-client", Some(&begin.nonce)));

    let refused = client
        .exchange_code(&code, &begin.pkce_verifier, &begin.nonce, None)
        .await;

    assert!(
        matches!(refused, Err(OidcError::ClaimsVerification(_))),
        "{refused:?}"
    );
    assert_eq!(idp.discoveries(), 1);
}

#[tokio::test]
async fn a_scheduled_refresh_that_fails_keeps_the_keys_it_had() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    let running = client.clone();
    let run = tokio::spawn(async move { running.run().await });
    until_waiting(&clock).await;

    idp.set_down(true);
    clock.advance(REFRESH_INTERVAL);
    until_waiting(&clock).await;
    idp.set_down(false);

    assert_eq!(idp.discoveries(), 2, "the refresh was attempted");
    sign_in(&idp, &client)
        .await
        .expect("the keys found at boot");
    run.abort();
}

#[test]
fn failed_discoveries_back_off_to_a_minute_and_a_success_waits_the_hour() {
    let waits: Vec<u64> = (0..=6)
        .chain([u32::MAX])
        .map(|failures| next_attempt_in(failures).as_secs())
        .collect();
    assert_eq!(waits, [3600, 5, 10, 20, 40, 60, 60, 60]);
}

#[tokio::test]
async fn the_client_secret_is_not_in_the_debug_output() {
    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    assert!(!format!("{client:?}").contains(CLIENT_SECRET));
}

#[tokio::test]
async fn a_logout_token_is_checked_with_the_providers_keys_even_a_new_one() {
    use crate::utils::oidc::logout::tests::{claims, signed};

    let clock = Arc::new(TestClock::new());
    let idp = FakeIdp::start(ClientAuthMethod::ClientSecretBasic).await;
    let client = connect(&idp, &clock).await;
    let logout = |kid: &str| {
        signed(
            &serde_json::json!({ "alg": "RS256", "kid": kid }),
            &claims(&idp.issuer, clock.now()),
            kid,
        )
    };

    // The IdP publishes a key Beam has not seen, and signs with it.
    idp.rotate_key("second");
    let ended = client
        .verify_logout_token(&logout("second"))
        .await
        .expect("the new key is fetched");
    assert_eq!(ended.session.as_deref(), Some("their-session"));

    // Forgeries naming a key that does not exist are not a way to make Beam
    // ask the IdP once per request.
    let before = idp.discoveries();
    for _ in 0..3 {
        let refused = client.verify_logout_token(&logout("forged")).await;
        assert!(
            matches!(refused, Err(LogoutTokenError::Refused(_))),
            "{refused:?}"
        );
    }
    assert_eq!(idp.discoveries(), before);
}
