//! Signing in through the system browser: what goes on the wire, what is kept
//! while the browser is in front, and which links are believed.

use super::*;
use crate::transport::CannedAnswer;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

const PROBLEM: &str = "application/problem+json";
const JSON: &str = "application/json";
const STARTED: &str = r#"{"login_path":"/v1/auth/login?app_challenge=abc"}"#;
const LINK: &str = "net.justinchung.beam://sign-in?code=the-code";
const REFUSED: &str = r#"{"type":"https://beam.justinchung.net/reference/errors/#app-login-invalid","status":400,"detail":"expired"}"#;
/// What the server answers for a path it does not serve.
const NO_SUCH_PATH: &str = r#"{"type":"about:blank","title":"Not Found","status":404}"#;

fn started() -> CannedAnswer {
    CannedAnswer::respond(200, JSON, STARTED)
}

fn exchanged() -> Vec<CannedAnswer> {
    vec![
        CannedAnswer::respond(200, JSON, DEVICE_APPROVED),
        CannedAnswer::respond(200, JSON, ME),
    ]
}

fn json_body(request: &crate::transport::RecordedRequest) -> serde_json::Value {
    serde_json::from_slice(&request.body).expect("a JSON body")
}

/// The whole sign-in, across the app being closed while the browser was in
/// front: the code goes out with the verifier the challenge was made from, and
/// the session is the one the server issued.
#[tokio::test]
async fn a_sign_in_the_app_was_closed_during_still_finishes() {
    let (client, id, backend, storage) =
        device_client(CannedBackend::saying(vec![started()])).await;

    let url = client.start_browser_login(id.clone()).await.expect("begun");
    assert_eq!(
        url.as_deref(),
        Some("https://beam.test/v1/auth/login?app_challenge=abc")
    );
    let challenge = json_body(&backend.recorded()[0])["app_challenge"].clone();
    drop(client);

    let restarted = BeamClient::new(Arc::clone(&storage) as Arc<dyn KeyValueStore>);
    restarted.restore().await.expect("restored");
    let backend = Arc::new(CannedBackend::saying(exchanged()));
    restarted
        .use_transport(
            &id,
            Arc::clone(&backend) as Arc<dyn crate::api::HttpBackend>,
        )
        .expect("the server is registered");

    let signed_in = restarted
        .complete_browser_login(LINK.to_owned())
        .await
        .expect("finished")
        .expect("there was one to finish");
    assert_eq!(signed_in.server_id, id);
    assert_eq!(signed_in.user.display_name, "Ada");

    let requests = backend.recorded();
    let sent = json_body(&requests[0]);
    assert_eq!(sent["code"], "the-code");
    let verifier = sent["verifier"].as_str().expect("a verifier");
    assert_eq!(
        challenge,
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        "the verifier is the one the server was promised"
    );
    assert_eq!(
        cookies_of(&requests[1]),
        ["__Host-beam_session=issued-value"]
    );
    assert!(storage.has_secret(&session_key(&id)));

    assert_eq!(
        restarted.complete_browser_login(LINK.to_owned()).await,
        Ok(None),
        "the same link delivered again finds nothing to finish"
    );
}

/// Guessing a verifier has to be hopeless, and repeating one would let an old
/// sign-in's code in.
#[tokio::test]
async fn every_sign_in_has_a_challenge_of_its_own() {
    let (client, id, backend, _) = device_client(CannedBackend::saying(vec![started()])).await;
    client.start_browser_login(id.clone()).await.expect("begun");
    client.start_browser_login(id).await.expect("begun again");

    let requests = backend.recorded();
    let challenges = [&requests[0], &requests[1]].map(json_body);
    assert_ne!(challenges[0], challenges[1]);
}

/// A server from before this existed: the caller falls back, and nothing is
/// left waiting for a link that will never come.
#[tokio::test]
async fn a_server_that_predates_it_says_so_and_nothing_is_kept() {
    let (client, id, backend, _) =
        device_client(CannedBackend::saying(vec![CannedAnswer::respond(
            404,
            PROBLEM,
            NO_SUCH_PATH,
        )]))
        .await;

    assert_eq!(client.start_browser_login(id).await, Ok(None));
    assert_eq!(
        client.complete_browser_login(LINK.to_owned()).await,
        Ok(None)
    );
    assert_eq!(backend.recorded().len(), 1);
}

/// A server cannot send the user to sign in somewhere else.
#[tokio::test]
async fn a_login_path_off_the_server_is_refused() {
    let (client, id, ..) = device_client(CannedBackend::saying(vec![CannedAnswer::respond(
        200,
        JSON,
        r#"{"login_path":"https://evil.example/login"}"#,
    )]))
    .await;

    assert!(matches!(
        client.start_browser_login(id).await,
        Err(BeamError::InvalidServerUrl { .. })
    ));
}

/// Any app can open this one with a link. None that is not a sign-in's reaches
/// the server.
#[tokio::test]
async fn a_link_that_is_not_a_sign_ins_is_ignored() {
    let (client, id, backend, _) = device_client(CannedBackend::saying(vec![started()])).await;
    client.start_browser_login(id).await.expect("begun");

    for link in [
        "net.justinchung.beam://sign-in",
        "net.justinchung.beam://sign-in?state=x",
        "net.justinchung.beam://elsewhere?code=x",
        "https://sign-in/?code=x",
        "not a link",
    ] {
        assert_eq!(
            client.complete_browser_login(link.to_owned()).await,
            Ok(None),
            "{link}"
        );
    }
    assert_eq!(backend.recorded().len(), 1, "only the start went out");
}

/// A forged link is refused by the server, and the user -- still in the browser
/// -- can finish the sign-in it interrupted.
#[tokio::test]
async fn a_refused_code_leaves_the_sign_in_open() {
    let mut answers = vec![started(), CannedAnswer::respond(400, PROBLEM, REFUSED)];
    answers.extend(exchanged());
    let (client, id, _, storage) = device_client(CannedBackend::saying(answers)).await;
    client.start_browser_login(id.clone()).await.expect("begun");

    assert!(matches!(
        client
            .complete_browser_login("net.justinchung.beam://sign-in?code=forged".to_owned())
            .await,
        Err(BeamError::BadRequest { .. })
    ));
    assert!(!storage.has_secret(&session_key(&id)));

    let signed_in = client.complete_browser_login(LINK.to_owned()).await;
    assert!(matches!(signed_in, Ok(Some(_))), "{signed_in:?}");
}

#[tokio::test]
async fn removing_the_server_abandons_its_sign_in_and_no_others() {
    let (client, id, backend, storage) =
        device_client(CannedBackend::saying(vec![started()])).await;
    let other = client
        .add_server("https://other.test".to_owned(), None)
        .await
        .expect("added")
        .id;
    client.start_browser_login(id.clone()).await.expect("begun");

    client.remove_server(other).await.expect("removed");
    assert!(storage.has_secret("browser_login"));

    client.remove_server(id).await.expect("removed");
    assert!(!storage.has_secret("browser_login"));
    assert_eq!(
        client.complete_browser_login(LINK.to_owned()).await,
        Ok(None)
    );
    assert_eq!(backend.recorded().len(), 1);
}
