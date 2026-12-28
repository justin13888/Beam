//! A logout token is accepted only when every check passes: each case below
//! breaks one thing about a good one.

use openidconnect::core::CoreRsaPrivateSigningKey;
use openidconnect::{JsonWebKeyId, PrivateSigningKey as _};
use serde_json::{Value, json};

use super::*;

const PEM: &str = include_str!("../testdata/fake-idp-rs256.pem");
const ISSUER: &str = "https://idp.example.com";

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_700_000_000, 0).expect("valid instant")
}

/// `header.payload.signature`, signed with the test key under `kid`.
pub(in crate::utils::oidc) fn signed(header: &Value, claims: &Value, kid: &str) -> String {
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let message = format!("{}.{}", encode(header), encode(claims));
    let signature = signing_key(kid)
        .sign(
            &CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            message.as_bytes(),
        )
        .expect("the test key signs");
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn signing_key(kid: &str) -> CoreRsaPrivateSigningKey {
    CoreRsaPrivateSigningKey::from_pem(PEM, Some(JsonWebKeyId::new(kid.to_owned())))
        .expect("the test key parses")
}

/// The claims of a good logout token from `issuer`, issued at `at`.
pub(in crate::utils::oidc) fn claims(issuer: &str, at: DateTime<Utc>) -> Value {
    json!({
        "iss": issuer,
        "aud": "beam",
        "iat": at.timestamp(),
        "exp": at.timestamp() + 120,
        "jti": "token-1",
        "sub": "someone",
        "sid": "their-session",
        "events": { LOGOUT_EVENT: {} },
    })
}

fn header() -> Value {
    json!({ "alg": "RS256", "kid": "k1", "typ": "logout+jwt" })
}

fn verifier() -> LogoutVerifier {
    LogoutVerifier {
        issuer: ISSUER.to_owned(),
        client_id: "beam".to_owned(),
        keys: CoreJsonWebKeySet::new(vec![signing_key("k1").as_verification_key()]),
        algorithms: vec![CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256],
    }
}

/// `base` with `changes` merged over it; a `null` removes a member.
fn with(mut base: Value, changes: Value) -> Value {
    let members = base.as_object_mut().expect("an object");
    for (name, value) in changes.as_object().expect("an object") {
        if value.is_null() {
            members.remove(name);
        } else {
            members.insert(name.clone(), value.clone());
        }
    }
    base
}

#[test]
fn a_good_token_says_whose_sessions_ended() {
    for (header_changes, claim_changes) in [
        (json!({}), json!({})),
        (json!({ "typ": null }), json!({})),
        (json!({ "typ": "JWT" }), json!({ "aud": ["other", "beam"] })),
        // No `kid`: every key is tried.
        (json!({ "kid": null }), json!({})),
    ] {
        let token = signed(
            &with(header(), header_changes),
            &with(claims(ISSUER, now()), claim_changes),
            "k1",
        );
        assert_eq!(
            verifier().verify(&token, now()),
            Ok(LogoutClaims {
                issuer: ISSUER.to_owned(),
                subject: Some("someone".to_owned()),
                session: Some("their-session".to_owned()),
                token_id: "token-1".to_owned(),
                expires_at: now() + TimeDelta::seconds(120),
            })
        );
    }
}

#[test]
fn a_token_wrong_in_any_one_claim_is_refused() {
    let at = |offset: i64| now().timestamp() + offset;
    for changes in [
        json!({ "iss": "https://other.example.com" }),
        json!({ "aud": "other" }),
        json!({ "aud": ["other"] }),
        json!({ "aud": null }),
        json!({ "exp": at(0) }),
        json!({ "exp": null }),
        json!({ "iat": null }),
        json!({ "iat": at(61), "exp": at(600) }),
        // Old, however long it says it is good for.
        json!({ "iat": at(-300), "exp": at(86_400) }),
        json!({ "jti": null }),
        json!({ "jti": "" }),
        json!({ "sub": null, "sid": null }),
        json!({ "events": null }),
        json!({ "events": { "http://schemas.openid.net/event/other": {} } }),
        json!({ "nonce": "n" }),
    ] {
        let token = signed(
            &header(),
            &with(claims(ISSUER, now()), changes.clone()),
            "k1",
        );
        assert!(
            matches!(verifier().verify(&token, now()), Err(Refusal::Invalid(_))),
            "{changes}"
        );
    }
}

#[test]
fn a_token_is_good_to_the_edges_of_its_age_and_of_a_fast_clock() {
    for (iat, exp) in [(60, 120), (-299, 86_400)] {
        let at = |offset: i64| now().timestamp() + offset;
        let changes = json!({ "iat": at(iat), "exp": at(exp) });
        let token = signed(&header(), &with(claims(ISSUER, now()), changes), "k1");
        assert!(verifier().verify(&token, now()).is_ok(), "{iat} {exp}");
    }
}

#[test]
fn a_token_beam_cannot_trace_to_the_provider_is_refused() {
    let good = signed(&header(), &claims(ISSUER, now()), "k1");
    let parts: Vec<&str> = good.split('.').collect();
    let tampered = URL_SAFE_NO_PAD
        .encode(with(claims(ISSUER, now()), json!({ "sub": "someone-else" })).to_string());

    for (what, token, expected) in [
        (
            "changed after it was signed",
            format!("{}.{tampered}.{}", parts[0], parts[2]),
            Refusal::UnknownKey,
        ),
        (
            "signed with a key the provider does not publish",
            signed(
                &with(header(), json!({ "kid": "k2" })),
                &claims(ISSUER, now()),
                "k2",
            ),
            Refusal::UnknownKey,
        ),
        (
            "unsigned",
            format!(
                "{}.{}.",
                URL_SAFE_NO_PAD.encode(json!({ "alg": "none" }).to_string()),
                parts[1]
            ),
            Refusal::Invalid("its signature algorithm is not accepted"),
        ),
        (
            "signed with a shared secret",
            signed(
                &with(header(), json!({ "alg": "HS256" })),
                &claims(ISSUER, now()),
                "k1",
            ),
            Refusal::Invalid("its signature algorithm is not accepted"),
        ),
        (
            "another type of token",
            signed(
                &with(header(), json!({ "typ": "at+jwt" })),
                &claims(ISSUER, now()),
                "k1",
            ),
            Refusal::Invalid("it is another type of token"),
        ),
        (
            "not a JWT",
            "nonsense".to_owned(),
            Refusal::Invalid("it is not a signed JWT"),
        ),
    ] {
        assert_eq!(verifier().verify(&token, now()), Err(expected), "{what}");
    }
}
