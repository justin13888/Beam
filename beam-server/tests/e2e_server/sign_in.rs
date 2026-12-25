//! Signing in: the RFC 8628 device grant a native client uses (#151, #215),
//! the browser's Authorization Code + PKCE flow, and an app's sign-in through
//! the system browser (#613), all through Dex's real login form. Admin rights come from the IdP's `groups` claim alone (FR-106).

use std::time::Duration;

use beam_entity::session;
use beam_test_support::e2e::StackOptions;
use beam_test_support::e2e::client::api;
use sea_orm::EntityTrait;

use crate::common::{self, ADMIN_ACCOUNT, VIEWER, assert_refused};

/// Held by a test whose server is on port 8000: Dex's static client registers
/// exactly that callback, so the tests that need it take turns.
static CALLBACK_PORT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The device grant end to end: the server hands out a code, says
/// `authorization_pending` until the user approves at Dex, then mints the
/// same opaque session a browser gets -- and the handle is spent once used.
#[tokio::test]
async fn the_device_grant_signs_a_native_client_in() {
    let stack = common::start().await;
    let anonymous = stack.anonymous();

    let started = anonymous
        .start_device_login()
        .await
        .expect("start a device sign-in")
        .into_inner();
    assert!(!started.user_code.is_empty(), "there is a code to show");
    assert!(
        started
            .verification_uri
            .starts_with(&beam_test_support::e2e::idp::issuer()),
        "the user approves at the identity provider: {}",
        started.verification_uri
    );
    let poll = api::types::DeviceLoginPoll {
        device_handle: started.device_handle.clone(),
    };

    let pending = anonymous
        .poll_device_login(poll.clone())
        .await
        .expect("poll before approval")
        .into_inner();
    let api::PollDeviceLoginResponse::Status202(pending) = pending else {
        panic!("an unapproved sign-in is still waiting, not {pending:?}");
    };
    assert_eq!(
        pending.status,
        api::types::DeviceLoginWait::AuthorizationPending
    );

    stack
        .browser()
        .approve_device(
            started
                .verification_uri_complete
                .as_option()
                .expect("a complete verification URI"),
            ADMIN_ACCOUNT,
        )
        .await;

    // The interval the server asked for, which a client must keep to.
    tokio::time::sleep(Duration::from_secs(pending.interval_secs.into())).await;
    let complete = anonymous
        .poll_device_login(poll.clone())
        .await
        .expect("poll after approval")
        .into_inner();
    let api::PollDeviceLoginResponse::Status200(complete) = complete else {
        panic!("an approved sign-in completes, not {complete:?}");
    };
    assert!(complete.user.is_admin, "admin@ is in the beam-admin group");
    assert_eq!(complete.user.email, ADMIN_ACCOUNT.email.to_owned().into());

    let signed_in = stack.client(&complete.session_token);
    let me = signed_in
        .get_current_user()
        .await
        .expect("GET /v1/me with the minted session")
        .into_inner();
    assert_eq!(me.id, complete.user.id);
    assert!(me.is_admin);

    let sessions = session::Entity::find()
        .all(stack.db())
        .await
        .expect("read the sessions table");
    assert_eq!(sessions.len(), 1, "exactly one session was minted");
    assert_eq!(sessions[0].user_id, me.id);
    assert_ne!(
        sessions[0].token_hash, complete.session_token,
        "the token itself is never stored"
    );

    let reused = anonymous.poll_device_login(poll.clone()).await;
    let status = common::status_of(&reused.expect_err("a spent handle is refused"));
    assert!(
        matches!(status, Some(400 | 410)),
        "a spent handle cannot mint a second session (answered {status:?})"
    );

    stack.finish().await;
}

/// An app's sign-in through the system browser: the browser is asked to
/// confirm, the app is opened with a code, and the code buys one session for
/// the app that holds the verifier and nothing for anybody else.
#[tokio::test]
async fn the_system_browser_hands_an_app_a_code_only_it_can_use() {
    // RFC 7636 appendix B's pair.
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    let _port = CALLBACK_PORT.lock().await;
    let stack = common::start_with(StackOptions::new().port(8000)).await;
    let anonymous = stack.anonymous();
    let login_path = anonymous
        .start_app_login(api::types::AppLoginRequest {
            app_challenge: CHALLENGE.to_owned(),
        })
        .await
        .expect("begin an app's sign-in")
        .into_inner()
        .login_path;
    let sign_in = async || {
        let link = stack
            .browser()
            .sign_in_app(stack.base_url(), &login_path, ADMIN_ACCOUNT)
            .await;
        let code = link
            .as_str()
            .strip_prefix("net.justinchung.beam://sign-in?code=")
            .unwrap_or_else(|| panic!("the browser opens the app, not {link}"));
        code.to_owned()
    };
    let exchange = async |code: &str, verifier: &str| {
        anonymous
            .exchange_app_login(api::types::AppLoginExchange {
                code: code.to_owned(),
                verifier: verifier.to_owned(),
            })
            .await
    };

    let stolen = sign_in().await;
    assert_refused(
        "a code with another app's verifier",
        400,
        exchange(&stolen, &VERIFIER.replace('d', "e")).await,
    );
    assert_refused(
        "a code already presented",
        400,
        exchange(&stolen, VERIFIER).await,
    );
    let sessions = session::Entity::find()
        .all(stack.db())
        .await
        .expect("read the sessions table");
    assert!(sessions.is_empty(), "no session was minted for either");

    let code = sign_in().await;
    let complete = exchange(&code, VERIFIER)
        .await
        .expect("exchange the code")
        .into_inner();
    let me = stack
        .client(&complete.session_token)
        .get_current_user()
        .await
        .expect("GET /v1/me with the app's session")
        .into_inner();
    assert_eq!(me.id, complete.user.id);
    assert!(me.is_admin, "admin@ is in the beam-admin group");
    assert_refused("a code used twice", 400, exchange(&code, VERIFIER).await);

    stack.finish().await;
}

/// The browser flow: login redirects to Dex, the callback checks the state
/// cookie and sets the session cookie, and the IdP's claim -- nothing else --
/// decides who is an administrator.
#[tokio::test]
async fn the_browser_flow_signs_in_and_only_the_idp_makes_an_administrator() {
    let _port = CALLBACK_PORT.lock().await;
    let stack = common::start_with(StackOptions::new().port(8000)).await;

    let admin_session = stack.sign_in_with_browser(ADMIN_ACCOUNT).await;
    let admin = stack.client(&admin_session);
    let me = admin
        .get_current_user()
        .await
        .expect("GET /v1/me as admin@")
        .into_inner();
    assert!(me.is_admin);
    admin
        .list_admin_users(None)
        .await
        .expect("an administrator lists users");

    let viewer_session = stack.sign_in_with_browser(VIEWER).await;
    let viewer = stack.client(&viewer_session);
    let me = viewer
        .get_current_user()
        .await
        .expect("GET /v1/me as user@")
        .into_inner();
    assert!(!me.is_admin, "user@ is in no group");
    assert_refused(
        "a viewer listing users",
        403,
        viewer.list_admin_users(None).await,
    );
    assert_refused(
        "a viewer creating a library",
        403,
        viewer
            .create_library(api::types::CreateLibraryRequest {
                name: "Films".to_owned(),
                root_path: ".".to_owned(),
            })
            .await,
    );

    // `POST /v1/logout` reads the session as an optional cookie parameter
    // rather than through the `BeamSession` scheme, so the generated client
    // sends it only when asked to.
    viewer
        .logout(api::LogoutParams {
            host_beam_session: Some(viewer_session.clone()),
            beam_session: None,
            host_beam_oidc_state: None,
            beam_oidc_state: None,
        })
        .await
        .expect("sign out");
    assert_refused(
        "GET /v1/me after signing out",
        401,
        viewer.get_current_user().await,
    );
    admin
        .get_current_user()
        .await
        .expect("another user's session is untouched");

    // The generated client refuses to send a secured call with no session at
    // all, so the server's own answer to one is asked for raw.
    let anonymous = common::raw_get(stack.base_url(), "/v1/me", None, None).await;
    assert_eq!(anonymous.status().as_u16(), 401, "no session, no user");

    stack.finish().await;
}
