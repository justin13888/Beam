//! How the link keeps track of the Stacks server. What a request must be to be
//! accepted is tested through the routes, in `routes/peers_tests.rs`.

use beam_auth::utils::repository::in_memory::InMemoryUserRepository;
use beam_domain::repositories::link_nonce::in_memory::InMemoryLinkNonceRepository;
use beam_domain::repositories::movie::in_memory::InMemoryMovieRepository;
use beam_domain::repositories::show::in_memory::InMemoryShowRepository;
use beam_domain::repositories::stacks_link::in_memory::InMemoryStacksLinkRepository;
use beam_domain::repositories::watch_state::in_memory::InMemoryWatchStateRepository;
use beam_domain::repositories::watch_sync::in_memory::InMemoryWatchSyncRepository;
use beam_domain::services::TestClock;
use stacks_link::SecretKey;

use super::in_memory::{InMemoryStacksKeySource, InMemoryStacksPeer};
use super::*;
use crate::routes::test_support::sources_over;

struct Fixture {
    link: Arc<StacksLink>,
    source: Arc<InMemoryStacksKeySource>,
    nonces: Arc<InMemoryLinkNonceRepository>,
    clock: Arc<TestClock>,
    stacks: SecretKey,
}

fn fixture() -> Fixture {
    let (key, _) = SecretKey::generate().unwrap();
    let (stacks, _) = SecretKey::generate().unwrap();
    let address = PeerAddress::new("https://stacks.example.com").unwrap();
    let source = Arc::new(InMemoryStacksKeySource::showing(stacks.public_key()));
    let nonces = Arc::new(InMemoryLinkNonceRepository::default());
    let clock = Arc::new(TestClock::new());
    let (movies, shows) = (Arc::default(), Arc::default());
    let sync = InMemoryWatchSyncRepository::new(Arc::default(), movies, shows);
    let repositories = StacksRepositories {
        nonces: nonces.clone(),
        links: Arc::new(InMemoryStacksLinkRepository::default()),
        sync: Arc::new(sync),
        users: Arc::new(InMemoryUserRepository::default()),
        movies: Arc::new(InMemoryMovieRepository::default()),
        shows: Arc::new(InMemoryShowRepository::default()),
        watch: Arc::new(InMemoryWatchStateRepository::default()),
        sources: sources_over(&Arc::default(), &Arc::default()),
    };
    let settings = StacksSettings {
        key: Arc::new(key),
        address: address.clone(),
        server_address: address,
        fingerprint: stacks.fingerprint(),
    };
    Fixture {
        link: Arc::new(StacksLink::new(
            settings,
            StacksDependencies {
                source: source.clone(),
                peer: Arc::new(InMemoryStacksPeer::default()),
                repositories,
                clock: clock.clone(),
            },
        )),
        source,
        nonces,
        clock,
        stacks,
    }
}

impl Fixture {
    /// Start the loop, and wait until its first check is done.
    async fn started(self) -> Self {
        let link = self.link.clone();
        tokio::spawn(async move { link.run().await });
        self.checked(1).await;
        self
    }

    /// Wait until `times` checks are done and the loop sleeps.
    async fn checked(&self, times: usize) {
        while self.source.asked() < times || self.clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
    }
}

fn down() -> Answer {
    Answer {
        date: None,
        key: Err(CheckError::Timeout),
    }
}

#[tokio::test]
async fn an_outage_is_recorded_and_the_last_contact_and_failure_are_kept() {
    let link = fixture();
    assert_eq!(link.link.status(), StacksStatus::default());
    let link = link.started().await;
    let began = link.clock.now();
    let up = link.link.status();
    assert_eq!(up.reachable, Some(true));
    assert_eq!(
        (up.checked_at, up.last_contact_at),
        (Some(began), Some(began))
    );
    assert_eq!(up.last_failure, None);

    link.source.answer(down());
    link.clock.advance(CHECK_INTERVAL);
    link.checked(2).await;
    let failed = link.clock.now();
    let status = link.link.status();
    assert_eq!(status.reachable, Some(false));
    assert_eq!(status.checked_at, Some(failed));
    assert_eq!(status.last_contact_at, Some(began));
    assert_eq!(status.last_failure, Some((failed, CheckError::Timeout)));

    link.source.answer(Answer {
        date: None,
        key: Ok(link.stacks.public_key().document()),
    });
    link.clock.advance(CHECK_INTERVAL);
    link.checked(3).await;
    let status = link.link.status();
    assert_eq!(status.reachable, Some(true));
    assert_eq!(status.last_contact_at, Some(link.clock.now()));
    assert_eq!(status.last_failure, Some((failed, CheckError::Timeout)));
}

/// The server answers, but it is not the one the administrator named.
#[tokio::test]
async fn another_servers_key_is_a_failure_that_names_both_fingerprints() {
    let link = fixture();
    let (stranger, _) = SecretKey::generate().unwrap();
    link.source.answer(Answer {
        date: None,
        key: Ok(stranger.public_key().document()),
    });
    let link = link.started().await;
    let status = link.link.status();
    assert_eq!(status.reachable, Some(false));
    assert_eq!(status.last_contact_at, None);
    let reason = status.last_failure.unwrap().1.to_string();
    for fingerprint in [stranger.fingerprint(), link.stacks.fingerprint()] {
        assert!(reason.contains(&fingerprint.to_string()), "{reason}");
    }
}

/// Measured from any answer, and kept when there is none.
#[tokio::test]
async fn the_clock_difference_outlives_an_outage() {
    let link = fixture();
    link.source.answer(Answer {
        date: Some(link.clock.now() + chrono::Duration::seconds(45)),
        key: Err(CheckError::NotAKey),
    });
    let link = link.started().await;
    assert_eq!(link.link.status().clock_difference_secs, Some(45));

    link.source.answer(down());
    link.clock.advance(CHECK_INTERVAL);
    link.checked(2).await;
    assert_eq!(link.link.status().clock_difference_secs, Some(45));
}

#[test]
fn the_clock_difference_is_what_the_round_trip_does_not_explain() {
    let at = |seconds: i64| DateTime::from_timestamp(1_800_000_000 + seconds, 0).unwrap();
    let measured = |theirs| clock_difference(at(theirs), at(0), at(3));
    assert_eq!(measured(0), 0);
    assert_eq!(measured(3), 0);
    assert_eq!(measured(45), 42);
    assert_eq!(measured(-40), -40);
    // A clock set back between the two readings is no reason to panic.
    assert_eq!(clock_difference(at(5), at(3), at(0)), 2);
}

#[tokio::test]
async fn expired_nonces_are_forgotten_each_minute() {
    let link = fixture().started().await;
    let soon = link.clock.now() + chrono::Duration::seconds(30);
    assert!(link.nonces.spend("sha256:ab", "nonce", soon).await.unwrap());
    link.clock.advance(CHECK_INTERVAL);
    link.checked(2).await;
    assert!(link.nonces.spend("sha256:ab", "nonce", soon).await.unwrap());
}
