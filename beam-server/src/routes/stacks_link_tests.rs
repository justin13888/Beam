//! Linking accounts through the served router, from both sides: the user's
//! browser, and a Stacks server whose requests are signed for real.

use std::time::Duration;

use beam_auth::utils::models::User;
use beam_domain::repositories::StacksLinkRepository as _;
use beam_domain::services::Clock as _;
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};
use serde_json::json;
use stacks_link::Token;
use stacks_link::wire::{
    EndLink, LinkAccount, LookUpPairing, PairingRequest, RedeemPairing, RedeemedPairing, problems,
};
use uuid::Uuid;

use super::*;
use crate::models::LinkedStacksAccount;
use crate::models::time::timestamp;
use crate::routes::peers::{LinkRefused, Signatures, Signed, SignedPeer};
use crate::routes::stacks_test_support::{Servers, account, browser};
use crate::routes::tags::Peer;
use crate::routes::test_support::{make_app_state, signed_in_client};
use crate::routes::v1_group;

const LOOK_UP: &str = "/v1/peer/pairings/lookup";
const REDEEM: &str = "/v1/peer/pairings/redeem";
const END: &str = "/v1/peer/links/end";

const MINUTE: Duration = Duration::from_secs(60);

/// Both servers, and Ada signed in to Beam.
struct World {
    servers: Servers,
    state: AppState,
    ada: User,
    browser: TestClient<AppState>,
}

impl World {
    async fn new() -> Self {
        let servers = Servers::new();
        let state = servers.start();
        let ada = account(&state, "Ada", false).await;
        let browser = browser(&state, &ada).await;
        Self {
            servers,
            state,
            ada,
            browser,
        }
    }

    /// Ada chooses to connect Stacks, and her browser leaves with this code.
    async fn begin(&self) -> Token {
        let response = self.browser.post("/v1/me/stacks/pairing").send().await;
        response.assert_status(StatusCode::OK);
        assert_eq!(response.header("cache-control"), Some("no-store"));
        let StacksPairingStart { approval_url } = response.json();
        let beam = self.servers.beam.fingerprint();
        let page = format!("https://stacks.example.com/connect/beam#peer={beam}&code=");
        let code = approval_url.strip_prefix(&page);
        code.expect("the page on Stacks").parse().unwrap()
    }

    async fn look_up(&self, code: &Token) -> TestResponse {
        let asked = LookUpPairing { code: code.clone() };
        self.servers.call(&self.browser, LOOK_UP, &asked).await
    }

    async fn redeem(&self, code: &Token, link: Uuid) -> TestResponse {
        let approved = RedeemPairing {
            code: code.clone(),
            link,
            account: LinkAccount {
                id: "stacks-7".to_owned(),
                display_name: "ada\u{0} reads ".to_owned(),
            },
        };
        self.servers.call(&self.browser, REDEEM, &approved).await
    }

    /// The user approves on Stacks, and comes back with the confirmation.
    async fn approved(&self) -> (Uuid, Token) {
        let code = self.begin().await;
        let link = Uuid::new_v4();
        self.redeem(&code, link).await.assert_status(StatusCode::OK);
        (link, self.servers.peer.approved(link))
    }

    async fn linked(&self) -> Uuid {
        let (link, confirmation) = self.approved().await;
        confirm(&self.browser, &confirmation)
            .await
            .assert_status(StatusCode::OK);
        assert!(self.shown().await.unwrap().linked_at.is_some());
        link
    }

    /// The link Ada's profile shows.
    async fn shown(&self) -> Option<LinkedStacksAccount> {
        self.status().await.link
    }

    async fn status(&self) -> StacksAccountStatus {
        let response = self.browser.get("/v1/me/stacks").send().await;
        let status: StacksAccountStatus = response.json();
        assert_eq!(
            status.server_url.as_deref(),
            Some("https://stacks.example.com")
        );
        status
    }

    /// Wait until the background made `link` active.
    async fn activated(&self, link: Uuid) {
        while self.servers.links.find(link).await.unwrap().is_none() {
            tokio::task::yield_now().await;
        }
    }

    /// What Stacks is answered when it asks something of `link`.
    async fn used(&self, link: Uuid) -> TestResponse {
        let router = Router::new().group(
            v1_group()
                .mount(kynos::routes![use_link])
                .intercept(Signatures),
        );
        let beam = TestClient::new(router.build(self.state.clone()).unwrap());
        self.servers.call(&beam, USE_LINK, &EndLink { link }).await
    }

    async fn end_from_stacks(&self, link: Uuid) {
        self.servers
            .call(&self.browser, END, &EndLink { link })
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }

    fn run_in_background(&self) {
        let accounts = connected(&self.state).unwrap().accounts().clone();
        tokio::spawn(async move { accounts.run().await });
    }

    /// Wait until what runs in the background sleeps.
    async fn settled(&self) {
        while self.servers.clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
    }

    async fn untold(&self) -> Vec<Uuid> {
        self.servers.links.untold().await.unwrap()
    }
}

async fn confirm(browser: &TestClient<AppState>, confirmation: &Token) -> TestResponse {
    browser
        .post("/v1/me/stacks/confirmation")
        .json(&json!({ "confirmation": confirmation.expose() }))
        .send()
        .await
}

const USE_LINK: &str = "/peer/use-link";

/// Stands for every operation on a link there will be.
#[kynos::post("/peer/use-link", tag = Peer, operation_id = "useLink")]
async fn use_link(
    kynos::security::auth::Auth(_head): SignedPeer,
    Inject(state): Inject<AppState>,
    Signed(Json(named)): Signed<Json<EndLink>>,
) -> Result<NoContent, LinkRefused> {
    connected(&state)
        .unwrap()
        .accounts()
        .usable(named.link)
        .await?;
    Ok(NoContent)
}

#[track_caller]
fn assert_protocol(response: &TestResponse, status: StatusCode, slug: &str) {
    response.assert_problem(status, &format!("{}{slug}", problems::BASE));
}

#[track_caller]
fn assert_code_refused(response: &TestResponse) {
    assert_protocol(response, StatusCode::NOT_FOUND, problems::PAIRING_REFUSED);
}

#[track_caller]
fn assert_ended(response: &TestResponse) {
    assert_protocol(response, StatusCode::GONE, problems::LINK_ENDED);
}

#[track_caller]
fn assert_confirmation_refused(response: &TestResponse) {
    response.assert_problem(
        StatusCode::NOT_FOUND,
        &format!("{ERROR_BASE}stacks-pairing-refused"),
    );
}

#[tokio::test]
async fn a_user_links_their_accounts() {
    let world = World::new().await;
    assert_eq!(world.shown().await, None);

    let code = world.begin().await;
    let ada = LinkAccount {
        id: world.ada.id.to_string(),
        display_name: "Ada".to_owned(),
    };
    let asked: PairingRequest = world.look_up(&code).await.json();
    assert_eq!(asked.account, ada);
    let in_ten_minutes = world.servers.clock.now() + chrono::Duration::minutes(10);
    assert_eq!(asked.expires_at, timestamp(in_ten_minutes));
    assert_eq!(world.shown().await, None, "nobody approved yet");

    let link = Uuid::new_v4();
    let redeemed: RedeemedPairing = world.redeem(&code, link).await.json();
    assert_eq!(redeemed.account, ada);
    let pending = LinkedStacksAccount {
        account_name: "ada reads".to_owned(),
        linked_at: None,
    };
    assert_eq!(world.shown().await.as_ref(), Some(&pending));
    assert_protocol(
        &world.used(link).await,
        StatusCode::CONFLICT,
        problems::LINK_PENDING,
    );

    let confirmation = world.servers.peer.approved(link);
    let confirmed: StacksAccountStatus = confirm(&world.browser, &confirmation).await.json();
    let linked = LinkedStacksAccount {
        linked_at: Some(timestamp(world.servers.clock.now())),
        ..pending
    };
    assert_eq!(confirmed.link.as_ref(), Some(&linked));
    assert_eq!(world.shown().await, Some(linked));
    world.used(link).await.assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_code_that_is_unknown_expired_or_used_is_refused() {
    let world = World::new().await;
    let unknown = Token::generate().unwrap();
    assert_code_refused(&world.look_up(&unknown).await);
    assert_code_refused(&world.redeem(&unknown, Uuid::new_v4()).await);

    let expired = world.begin().await;
    world.servers.clock.advance(10 * MINUTE);
    assert_code_refused(&world.look_up(&expired).await);
    assert_code_refused(&world.redeem(&expired, Uuid::new_v4()).await);

    let used = world.begin().await;
    let link = Uuid::new_v4();
    let first: RedeemedPairing = world.redeem(&used, link).await.json();
    assert_code_refused(&world.look_up(&used).await);
    assert_code_refused(&world.redeem(&used, Uuid::new_v4()).await);
    // Stacks did not hear the answer, and asks for the same link.
    let again: RedeemedPairing = world.redeem(&used, link).await.json();
    assert_eq!(again, first);

    let replaced = world.begin().await;
    world.begin().await;
    assert_code_refused(&world.look_up(&replaced).await);
}

/// A code sent to somebody else comes back in their browser, and a
/// confirmation sent to somebody else is not theirs.
#[tokio::test]
async fn a_confirmation_counts_only_in_the_session_that_began() {
    let world = World::new().await;
    let (link, confirmation) = world.approved().await;
    let eve = account(&world.state, "Eve", false).await;
    for other in [&eve, &world.ada] {
        let elsewhere = browser(&world.state, other).await;
        assert_confirmation_refused(&confirm(&elsewhere, &confirmation).await);
    }
    assert_eq!(world.servers.peer.calls(), 0, "Stacks is not even asked");
    assert_protocol(
        &world.used(link).await,
        StatusCode::CONFLICT,
        problems::LINK_PENDING,
    );

    confirm(&world.browser, &confirmation)
        .await
        .assert_status(StatusCode::OK);
    assert_confirmation_refused(&confirm(&world.browser, &confirmation).await);
    assert!(world.shown().await.is_some());
}

#[tokio::test]
async fn a_confirmation_stacks_does_not_know_links_nothing() {
    let world = World::new().await;
    let code = world.begin().await;
    let made_up = Token::generate().unwrap();
    assert_confirmation_refused(&confirm(&world.browser, &made_up).await);

    let link = Uuid::new_v4();
    world.redeem(&code, link).await;
    assert_confirmation_refused(&confirm(&world.browser, &made_up).await);
    assert_eq!(world.shown().await, None);
    assert_ended(&world.used(link).await);
}

/// Another answer than the protocol's, as from a server that does not accept
/// Beam's signature.
#[tokio::test]
async fn an_error_from_stacks_is_told_apart_from_a_refusal() {
    let world = World::new().await;
    let (_, confirmation) = world.approved().await;
    world.servers.peer.fail(Some(StatusCode::BAD_REQUEST));
    confirm(&world.browser, &confirmation).await.assert_problem(
        StatusCode::BAD_GATEWAY,
        &format!("{ERROR_BASE}stacks-pairing-failed"),
    );
    assert_eq!(world.shown().await, None);
}

#[tokio::test]
async fn a_confirmation_stacks_did_not_answer_is_repeated_until_it_does() {
    let world = World::new().await;
    let (link, confirmation) = world.approved().await;
    world
        .servers
        .peer
        .fail(Some(StatusCode::SERVICE_UNAVAILABLE));
    let waiting: StacksAccountStatus = confirm(&world.browser, &confirmation).await.json();
    assert_eq!(waiting.link.unwrap().linked_at, None);
    assert_protocol(
        &world.used(link).await,
        StatusCode::CONFLICT,
        problems::LINK_PENDING,
    );
    world.settled().await;
    assert_eq!(world.servers.peer.calls(), 1);

    // Sent again by the browser, it is not handed over twice.
    confirm(&world.browser, &confirmation)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(world.servers.peer.calls(), 1);

    world.servers.peer.fail(None);
    world.servers.clock.advance(MINUTE);
    world.activated(link).await;
    assert!(world.shown().await.unwrap().linked_at.is_some());
}

/// Stacks holds the link by then, so Beam must come to hold it too.
#[tokio::test]
async fn a_link_stacks_confirmed_is_made_once_the_database_is_back() {
    let world = World::new().await;
    let (link, confirmation) = world.approved().await;
    world.servers.links.fail_activation(true);
    let waiting: StacksAccountStatus = confirm(&world.browser, &confirmation).await.json();
    assert_eq!(waiting.link.unwrap().linked_at, None);
    world.settled().await;
    assert_protocol(
        &world.used(link).await,
        StatusCode::CONFLICT,
        problems::LINK_PENDING,
    );

    world.servers.links.fail_activation(false);
    world.servers.clock.advance(MINUTE);
    world.activated(link).await;
    world.used(link).await.assert_status(StatusCode::NO_CONTENT);
    assert!(world.shown().await.unwrap().linked_at.is_some());
}

#[tokio::test]
async fn a_pending_link_expires() {
    let world = World::new().await;
    world.run_in_background();
    world.settled().await;
    let (link, confirmation) = world.approved().await;
    world.servers.peer.fail(Some(StatusCode::TOO_MANY_REQUESTS));
    confirm(&world.browser, &confirmation).await;
    world.servers.clock.advance(10 * MINUTE);
    assert_eq!(world.shown().await, None);
    assert_confirmation_refused(&confirm(&world.browser, &confirmation).await);
    // A call under way could still succeed, so Stacks is not told otherwise.
    assert_protocol(
        &world.used(link).await,
        StatusCode::CONFLICT,
        problems::LINK_PENDING,
    );

    world.servers.clock.advance(MINUTE);
    assert_ended(&world.used(link).await);
    while world
        .servers
        .links
        .pairing_by_link(link)
        .await
        .unwrap()
        .is_some()
    {
        world.servers.clock.advance(MINUTE);
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_disconnect_holds_at_once_and_stacks_hears_of_it_when_it_is_back() {
    let world = World::new().await;
    world.run_in_background();
    let link = world.linked().await;
    world.servers.peer.fail(Some(StatusCode::BAD_GATEWAY));
    let calls = world.servers.peer.calls();

    let disconnect = || world.browser.delete("/v1/me/stacks/link").send();
    disconnect().await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(world.shown().await, None);
    assert_ended(&world.used(link).await);
    // With nothing left to end.
    disconnect().await.assert_status(StatusCode::NO_CONTENT);

    while world.servers.peer.calls() == calls {
        tokio::task::yield_now().await;
    }
    assert_eq!(world.untold().await, [link]);

    world.servers.peer.fail(None);
    while !world.untold().await.is_empty() {
        world.servers.clock.advance(MINUTE);
        tokio::task::yield_now().await;
    }
    assert_eq!(world.servers.peer.ended(), [link]);
}

/// One link Stacks will not hear of does not keep it from hearing of others.
#[tokio::test]
async fn a_refused_end_is_kept_and_the_other_links_are_told() {
    let world = World::new().await;
    let refused = world.linked().await;
    let other = world.linked().await;
    world.browser.delete("/v1/me/stacks/link").send().await;
    assert_eq!(world.untold().await, [refused, other]);

    world.servers.peer.refuse_end_of(Some(refused));
    world.run_in_background();
    world.settled().await;
    assert_eq!(world.servers.peer.ended(), [other]);
    assert_eq!(world.untold().await, [refused]);

    world.servers.peer.refuse_end_of(None);
    while !world.untold().await.is_empty() {
        world.servers.clock.advance(MINUTE);
        tokio::task::yield_now().await;
    }
    assert_eq!(world.servers.peer.ended(), [other, refused]);
}

#[tokio::test]
async fn disconnecting_ends_a_pending_link_too() {
    let world = World::new().await;
    let (link, confirmation) = world.approved().await;
    world.browser.delete("/v1/me/stacks/link").send().await;
    assert_eq!(world.shown().await, None);
    assert_ended(&world.used(link).await);
    assert_confirmation_refused(&confirm(&world.browser, &confirmation).await);
    assert_eq!(world.untold().await, [link]);
}

#[tokio::test]
async fn a_link_stacks_ends_is_gone_here() {
    let world = World::new().await;
    let link = world.linked().await;
    world.end_from_stacks(Uuid::new_v4()).await;
    assert!(world.shown().await.is_some());
    for _ in 0..2 {
        world.end_from_stacks(link).await;
        assert_eq!(world.shown().await, None);
        assert_ended(&world.used(link).await);
    }

    let (pending, confirmation) = world.approved().await;
    world.end_from_stacks(pending).await;
    assert_eq!(world.shown().await, None);
    assert_confirmation_refused(&confirm(&world.browser, &confirmation).await);
    assert_eq!(world.untold().await, [] as [Uuid; 0]);
}

#[tokio::test]
async fn linking_again_replaces_the_link_once_it_is_confirmed() {
    let world = World::new().await;
    let first = world.linked().await;
    let (second, confirmation) = world.approved().await;
    world
        .used(first)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    confirm(&world.browser, &confirmation).await;
    world
        .used(second)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_ended(&world.used(first).await);
    assert_eq!(world.untold().await, [first]);
}

#[tokio::test]
async fn a_replacement_stacks_has_yet_to_answer_is_shown_as_pending() {
    let world = World::new().await;
    let first = world.linked().await;
    let held = world.status().await;
    let (_, confirmation) = world.approved().await;
    world.servers.peer.fail(Some(StatusCode::BAD_GATEWAY));

    let waiting: StacksAccountStatus = confirm(&world.browser, &confirmation).await.json();
    assert_eq!(waiting.link.as_ref().unwrap().linked_at, None);
    assert_eq!(waiting.replaces, held.link);
    assert_eq!(world.status().await, waiting);
    world
        .used(first)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Stacks never answers, and the first link is what is left.
    world.servers.clock.advance(10 * MINUTE);
    assert_eq!(world.status().await, held);
}

#[tokio::test]
async fn disabling_a_user_suspends_their_link() {
    let world = World::new().await;
    let link = world.linked().await;
    let code = world.begin().await;
    let admin = account(&world.state, "Admin", true).await;
    let users = world.state.services.admin_users();
    let set = |disabled| users.set_disabled(admin.id, world.ada.id, disabled);

    set(true).await.unwrap();
    assert_protocol(
        &world.used(link).await,
        StatusCode::FORBIDDEN,
        problems::LINK_SUSPENDED,
    );
    assert_code_refused(&world.look_up(&code).await);
    assert_code_refused(&world.redeem(&code, Uuid::new_v4()).await);

    set(false).await.unwrap();
    world.used(link).await.assert_status(StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn an_account_stacks_names_badly_is_not_kept() {
    let world = World::new().await;
    let code = world.begin().await;
    let approved = RedeemPairing {
        code: code.clone(),
        link: Uuid::new_v4(),
        account: LinkAccount {
            id: "seven\n".to_owned(),
            display_name: "Ada".to_owned(),
        },
    };
    let refused = world.servers.call(&world.browser, REDEEM, &approved).await;
    assert_code_refused(&refused);

    // A name that is blank is the id.
    let named = RedeemPairing {
        account: LinkAccount {
            id: "7".to_owned(),
            display_name: " \t".to_owned(),
        },
        ..approved
    };
    let kept = world.servers.call(&world.browser, REDEEM, &named).await;
    kept.assert_status(StatusCode::OK);
    assert_eq!(world.shown().await.unwrap().account_name, "7");
}

#[tokio::test]
async fn without_a_stacks_server_there_is_nothing_to_link() {
    let client = signed_in_client(make_app_state()).await;
    let status: StacksAccountStatus = client.get("/v1/me/stacks").send().await.json();
    assert_eq!(status, StacksAccountStatus::unconnected());
    let code = format!("{ERROR_BASE}link-not-configured");
    for response in [
        client.post("/v1/me/stacks/pairing").send().await,
        confirm(&client, &Token::generate().unwrap()).await,
        client.delete("/v1/me/stacks/link").send().await,
    ] {
        response.assert_problem(StatusCode::NOT_FOUND, &code);
    }
}
