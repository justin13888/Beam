//! Beam against [`StrictIdp`]. The sign-ins prove Beam meets every rule; the
//! refusals, each of a Beam altered in one way, prove the rule is enforced
//! there and not only believed to be.

use std::collections::HashSet;

use beam_domain::services::{RealClock, TestClock, UuidGenerator};
use serde_json::Value;
use uuid::Uuid;

use super::strict_idp::{CLIENT_ID, CLIENT_KEY, REDIRECT_URL, StrictIdp};
use super::*;
use crate::utils::oidc::{
    ClientAuthMethod, ClientCredential, DevicePoll, OidcClient, OidcIdentity, OidcSettings,
    RefreshingOidcClient,
};

fn client_key() -> ClientKey {
    ClientKey::try_from(CLIENT_KEY.to_owned()).unwrap()
}

fn secret() -> ClientCredential {
    ClientCredential::Secret {
        secret: "s3cret".to_owned(),
        method: ClientAuthMethod::ClientSecretPost,
    }
}

async fn connect(
    idp: &StrictIdp,
    credential: ClientCredential,
) -> Result<RefreshingOidcClient, OidcError> {
    connect_at(idp, credential, Arc::new(RealClock)).await
}

async fn connect_at(
    idp: &StrictIdp,
    credential: ClientCredential,
    clock: Arc<dyn Clock>,
) -> Result<RefreshingOidcClient, OidcError> {
    let settings = OidcSettings {
        issuer: idp.issuer.clone(),
        client_id: CLIENT_ID.to_owned(),
        credential,
        redirect_url: REDIRECT_URL.to_owned(),
        scopes: vec!["openid".to_owned(), "email".to_owned()],
    };
    RefreshingOidcClient::connect(settings, clock).await
}

async fn with_key(idp: &StrictIdp) -> RefreshingOidcClient {
    connect(idp, ClientCredential::Key(client_key()))
        .await
        .unwrap()
}

/// The parts Beam's requests are made of, for a test to alter one of.
async fn parts(idp: &StrictIdp) -> StrictClient {
    let http = OidcHttpClient::new().unwrap();
    let document = DiscoveryDocument::discover_async(
        openidconnect::IssuerUrl::new(idp.issuer.clone()).unwrap(),
        &http,
    )
    .await
    .unwrap();
    StrictClient::new(
        &document,
        CLIENT_ID,
        client_key(),
        http,
        Arc::new(RealClock),
        Arc::new(UuidGenerator),
    )
    .unwrap()
}

/// A whole browser sign-in.
async fn sign_in(idp: &StrictIdp, client: &dyn OidcClient) -> Result<OidcIdentity, OidcError> {
    let begin = client.begin_auth().await?;
    let code = idp.visit(&begin.auth_url).await.unwrap();
    client
        .exchange_code(&code, &begin.pkce_verifier, &begin.nonce, Some(&idp.issuer))
        .await
}

/// A sign-in request as Beam would send it.
fn auth_url(idp: &StrictIdp) -> Url {
    let mut url = Url::parse(&format!("{}/auth", idp.issuer)).unwrap();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", REDIRECT_URL)
        // RFC 7636 appendix B's challenge, whose verifier is `VERIFIER`.
        .append_pair(
            "code_challenge",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        )
        .append_pair("code_challenge_method", "S256");
    url
}

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

/// Pushes a sign-in, approves it, and returns the form that trades its code.
async fn approved(idp: &StrictIdp, beam: &StrictClient) -> Vec<(&'static str, String)> {
    let url = beam.push(&auth_url(idp)).await.unwrap();
    let code = idp.visit(&url).await.unwrap();
    vec![
        ("grant_type", "authorization_code".to_owned()),
        ("code", code),
        ("redirect_uri", REDIRECT_URL.to_owned()),
        ("code_verifier", VERIFIER.to_owned()),
    ]
}

fn fields<'a>(form: &'a [(&'static str, String)]) -> Vec<Field<'a>> {
    form.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

fn error_code(response: &HttpResponse) -> String {
    let body: Value = serde_json::from_slice(response.body()).unwrap();
    body["error"].as_str().unwrap_or("none").to_owned()
}

#[tokio::test]
async fn a_client_key_signs_in_and_tells_the_browser_nothing_but_the_request_name() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;

    let begin = client.begin_auth().await.unwrap();
    let url = Url::parse(&begin.auth_url).unwrap();
    let names: Vec<_> = url.query_pairs().map(|(name, _)| name).collect();
    assert_eq!(names, ["client_id", "request_uri"]);
    assert_eq!(url.path(), "/auth");
    let pushed = &idp.received("/par")[0].form;
    assert_eq!(pushed["state"], begin.state);
    assert_eq!(pushed["nonce"], begin.nonce);

    let identity = sign_in(&idp, &client).await.unwrap();
    assert_eq!(
        (identity.issuer.as_str(), identity.subject.as_str()),
        (idp.issuer.as_str(), "ada")
    );
    assert_eq!(identity.claims["groups"][0], "beam-admin");
}

#[tokio::test]
async fn every_assertion_is_new_and_lasts_a_minute() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;
    sign_in(&idp, &client).await.unwrap();
    sign_in(&idp, &client).await.unwrap();

    let claims: Vec<Value> = [idp.received("/par"), idp.received("/token")]
        .concat()
        .iter()
        .map(|request| request.assertion_claims())
        .collect();
    assert_eq!(claims.len(), 4);
    let ids: HashSet<&str> = claims.iter().filter_map(|c| c["jti"].as_str()).collect();
    assert_eq!(ids.len(), 4);
    for claims in &claims {
        let lifetime = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
        assert_eq!(lifetime, 60);
    }
}

#[tokio::test]
async fn a_sign_in_ends_at_another_server_with_the_same_key() {
    let idp = StrictIdp::start().await;
    let (first, second) = (with_key(&idp).await, with_key(&idp).await);

    let begin = first.begin_auth().await.unwrap();
    let code = idp.visit(&begin.auth_url).await.unwrap();
    let identity = second
        .exchange_code(&code, &begin.pkce_verifier, &begin.nonce, Some(&idp.issuer))
        .await;

    assert!(identity.is_ok(), "{identity:?}");
}

#[tokio::test]
async fn a_client_secret_and_a_request_that_was_not_pushed_are_refused() {
    let idp = StrictIdp::start().await;
    let client = connect(&idp, secret()).await.unwrap();

    let begin = client.begin_auth().await.unwrap();
    let visited = idp.visit(&begin.auth_url).await;
    assert_eq!(visited.unwrap_err(), "the request was not pushed");

    let exchanged = client
        .exchange_code("code", &begin.pkce_verifier, &begin.nonce, None)
        .await;
    assert!(
        matches!(exchanged, Err(OidcError::Exchange(ref why)) if why.contains("invalid_client")),
        "{exchanged:?}"
    );
}

#[tokio::test]
async fn an_assertion_for_another_audience_is_refused() {
    let idp = StrictIdp::start().await;
    let mut beam = parts(&idp).await;
    beam.issuer = format!("{}/token", idp.issuer);

    let refused = beam.push(&auth_url(&idp)).await;

    assert!(
        matches!(refused, Err(OidcError::Push(ref why))
            if why.contains("invalid_client: aud must be the issuer alone")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn an_assertion_used_twice_is_refused() {
    /// Forgets which identifiers it has given out.
    #[derive(Debug)]
    struct Repeating;
    impl IdGenerator for Repeating {
        fn new_id(&self) -> Uuid {
            Uuid::nil()
        }
    }
    let idp = StrictIdp::start().await;
    let mut beam = parts(&idp).await;
    beam.ids = Arc::new(Repeating);

    beam.push(&auth_url(&idp)).await.unwrap();
    let refused = beam.push(&auth_url(&idp)).await;

    assert!(
        matches!(refused, Err(OidcError::Push(ref why)) if why.contains("jti already used")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_code_is_worth_nothing_without_the_proof_it_is_bound_to() {
    let idp = StrictIdp::start().await;
    let token_url = format!("{}/token", idp.issuer);
    let beam = parts(&idp).await;
    let mut thief = parts(&idp).await;
    thief.dpop_key = client_key();

    let spent = beam.proof(&token_url).unwrap();
    let form = approved(&idp, &beam).await;
    let first = beam
        .post(&token_url, &fields(&form), Some(spent.clone()))
        .await;
    assert_eq!(first.unwrap().status(), 200);

    for (what, proof, expected) in [
        ("missing", None, "invalid_dpop_proof"),
        ("used twice", Some(spent), "invalid_dpop_proof"),
        (
            "for another address",
            Some(beam.proof(&format!("{}/par", idp.issuer)).unwrap()),
            "invalid_dpop_proof",
        ),
        (
            "by another key",
            Some(thief.proof(&token_url).unwrap()),
            "invalid_grant",
        ),
    ] {
        let form = approved(&idp, &beam).await;
        let refused = beam.post(&token_url, &fields(&form), proof).await.unwrap();
        assert_eq!(error_code(&refused), expected, "a proof {what}");
    }
}

#[tokio::test]
async fn a_nonce_is_picked_up_with_one_retry_and_kept() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;

    idp.demand_new_nonce();
    sign_in(&idp, &client).await.unwrap();
    assert_eq!(idp.received("/token").len(), 2, "refused once, then good");
    sign_in(&idp, &client).await.unwrap();
    assert_eq!(idp.received("/token").len(), 3, "the nonce was kept");

    // One that expired is replaced the same way.
    idp.demand_new_nonce();
    sign_in(&idp, &client).await.unwrap();
    assert_eq!(idp.received("/token").len(), 5);
}

#[tokio::test]
async fn a_provider_that_refuses_every_nonce_is_asked_twice_and_no_more() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;
    idp.demand_endless_nonces();

    let refused = sign_in(&idp, &client).await;

    assert!(
        matches!(refused, Err(OidcError::Exchange(ref why)) if why.contains("use_dpop_nonce")),
        "{refused:?}"
    );
    assert_eq!(idp.received("/token").len(), 2);
}

#[tokio::test]
async fn a_token_that_is_not_bound_to_the_proof_is_refused() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;
    // The name is compared without regard to case (RFC 6749 section 5.1).
    idp.answer_with_token_type("dpop");
    sign_in(&idp, &client).await.unwrap();

    idp.answer_with_token_type("Bearer");

    let browser = sign_in(&idp, &client).await;
    assert!(
        matches!(browser, Err(OidcError::UnboundToken)),
        "{browser:?}"
    );
    let device = client.begin_device_auth().await.unwrap();
    let device = client.poll_device_token(&device.device_code).await;
    assert!(matches!(device, Err(OidcError::UnboundToken)), "{device:?}");
}

#[tokio::test]
async fn a_callback_from_another_issuer_never_costs_the_code() {
    let idp = StrictIdp::start().await;
    let strict = with_key(&idp).await;
    let lenient = connect(&idp, secret()).await.unwrap();
    let elsewhere = Some("https://evil.example.com");

    for (client, issuer) in [(&strict, elsewhere), (&strict, None), (&lenient, elsewhere)] {
        let refused = client
            .exchange_code("code", VERIFIER, "nonce", issuer)
            .await;
        assert!(
            matches!(refused, Err(OidcError::CallbackIssuer(_))),
            "{issuer:?}: {refused:?}"
        );
    }
    assert!(idp.received("/token").is_empty(), "no code was sent");

    // Most providers a client secret is for name no issuer.
    let sent = lenient.exchange_code("code", VERIFIER, "nonce", None).await;
    assert!(matches!(sent, Err(OidcError::Exchange(_))), "{sent:?}");
    assert_eq!(idp.received("/token").len(), 1);
}

#[tokio::test]
async fn a_provider_that_cannot_do_it_is_refused_at_startup_by_name() {
    for (member, instead) in [
        ("token_endpoint_auth_methods_supported", Value::Null),
        (
            "token_endpoint_auth_methods_supported",
            json!(["client_secret_basic"]),
        ),
        (
            "token_endpoint_auth_signing_alg_values_supported",
            Value::Null,
        ),
        (
            "token_endpoint_auth_signing_alg_values_supported",
            json!(["PS256", "ES256"]),
        ),
        ("dpop_signing_alg_values_supported", Value::Null),
        ("dpop_signing_alg_values_supported", json!(["ES256"])),
        ("pushed_authorization_request_endpoint", Value::Null),
        (
            "authorization_response_iss_parameter_supported",
            Value::Null,
        ),
        (
            "authorization_response_iss_parameter_supported",
            json!(false),
        ),
    ] {
        let idp = StrictIdp::start_with(json!({ member: instead })).await;

        let refused = connect(&idp, ClientCredential::Key(client_key())).await;
        assert!(
            matches!(refused, Err(OidcError::Unsupported(ref what))
                if what.ends_with(member) && !what.contains(", ")),
            "{member}: {refused:?}"
        );
        // It is only the key that needs any of this.
        let lenient = connect(&idp, secret()).await.unwrap();
        assert!(lenient.begin_auth().await.is_ok(), "{member}");
    }
}

#[tokio::test]
async fn a_provider_found_later_to_lack_support_is_not_called_unreached() {
    let member = "pushed_authorization_request_endpoint";
    let idp = StrictIdp::start_with(json!({ member: null })).await;
    idp.set_down(true);
    let clock = Arc::new(TestClock::new());
    let client = connect_at(&idp, ClientCredential::Key(client_key()), clock.clone())
        .await
        .expect("a provider that is down does not stop the server");
    let refused = client.begin_auth().await;
    assert!(
        matches!(refused, Err(OidcError::Discovery(_))),
        "{refused:?}"
    );

    idp.set_down(false);
    let client = Arc::new(client);
    let running = client.clone();
    let run = tokio::spawn(async move { running.run().await });
    // To the first retry, and past it to the wait for the second.
    for wait in [5, 0] {
        while clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
        clock.advance(std::time::Duration::from_secs(wait));
    }

    let refused = client.begin_auth().await;
    assert!(
        matches!(refused, Err(OidcError::Unsupported(ref what)) if what == member),
        "{refused:?}"
    );
    assert!(!run.is_finished(), "Beam keeps looking for support");
    run.abort();
}

#[tokio::test]
async fn a_provider_that_goes_quiet_fails_the_push_and_not_a_code_exchange() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;
    idp.set_down(true);

    let begun = client.begin_auth().await;

    assert!(matches!(begun, Err(OidcError::Push(_))), "{begun:?}");
}

#[tokio::test]
async fn a_device_sign_in_uses_the_key_too() {
    let idp = StrictIdp::start().await;
    let client = with_key(&idp).await;

    let started = client.begin_device_auth().await.unwrap();
    let polled = client.poll_device_token(&started.device_code).await;

    assert!(
        matches!(polled, Ok(DevicePoll::Complete(ref identity)) if identity.subject == "ada"),
        "{polled:?}"
    );
    assert_eq!(idp.received("/device")[0].form["scope"], "openid email");
    assert!(idp.received("/token")[0].header("dpop").is_some());
}

#[test]
fn a_secret_and_a_key_are_never_both_used() {
    let method = ClientAuthMethod::ClientSecretBasic;
    let choose = |secret: Option<&str>, key| {
        ClientCredential::choose(secret.map(str::to_owned), method, key)
    };
    assert!(choose(Some("s3cret"), Some(client_key())).is_err());
    // An empty variable is an unset one.
    for blank in [None, Some(""), Some("  ")] {
        assert!(matches!(choose(blank, None), Ok(None)));
        assert!(matches!(
            choose(blank, Some(client_key())),
            Ok(Some(ClientCredential::Key(_)))
        ));
    }
    // A secret is used as it is written.
    assert!(matches!(
        choose(Some(" s3cret "), None),
        Ok(Some(ClientCredential::Secret { secret, .. })) if secret == " s3cret "
    ));
}
