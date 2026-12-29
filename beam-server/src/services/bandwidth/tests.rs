use std::future::Future;
use std::pin::pin;
use std::task::Poll;

use beam_domain::repositories::upload_limits::in_memory::InMemoryUploadLimitsRepository;
use beam_domain::services::TestClock;

use super::*;

const PIECE: u64 = 64 * 1024;

fn limits(server_kbps: Option<u32>, per_user_kbps: Option<u32>) -> UploadLimits {
    let rate = |kbps| UploadRate::from_kbps(kbps).unwrap();
    UploadLimits {
        server: server_kbps.map(rate),
        per_user: per_user_kbps.map(rate),
    }
}

fn budget(configured: UploadLimits) -> (Arc<UploadBudget>, Arc<TestClock>) {
    let clock = Arc::new(TestClock::new());
    let exemptions = Exemptions {
        networks: networks(&["192.168.1.0/24", "fd12::/16"]),
        proxies: networks(&["192.168.1.10/32", "172.18.0.0/16"]),
    };
    let budget = UploadBudget::new(clock.clone(), configured, exemptions);
    (Arc::new(budget), clock)
}

fn networks(entries: &[&str]) -> Vec<Network> {
    entries.iter().map(|entry| entry.parse().unwrap()).collect()
}

fn from(address: &str) -> Origin {
    Origin {
        client: Some(address.parse().unwrap()),
        ..Origin::default()
    }
}

fn remote(budget: &Arc<UploadBudget>, user: u128, kind: StreamKind) -> UploadShare {
    budget.share(Uuid::from_u128(user), kind, &from("203.0.113.9"))
}

/// Lets every task run as far as it can without the clock moving.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// What `future` is ready with, if it is.
async fn ready<F: Future>(future: std::pin::Pin<&mut F>) -> Option<F::Output> {
    let mut future = Some(future);
    std::future::poll_fn(|context| {
        Poll::Ready(match future.take().map(|future| future.poll(context)) {
            Some(Poll::Ready(output)) => Some(output),
            _ => None,
        })
    })
    .await
}

#[tokio::test]
async fn a_piece_waits_until_the_one_before_it_is_paid_for() {
    // One megabyte a second.
    let (budget, clock) = budget(limits(Some(8_000), None));
    let share = remote(&budget, 1, StreamKind::Playback);
    // A rested limit lets a tenth of a second through, and then one more piece.
    assert_eq!(share.take(1_100_000).await, Some(Duration::ZERO));

    let mut next = pin!(share.take(PIECE));
    settle().await;
    assert_eq!(ready(next.as_mut()).await, None);
    settle().await;
    clock.advance(Duration::from_millis(999));
    settle().await;
    assert_eq!(ready(next.as_mut()).await, None);
    clock.advance(Duration::from_millis(1));
    settle().await;
    assert_eq!(
        ready(next.as_mut()).await,
        Some(Some(Duration::from_secs(1)))
    );
}

#[tokio::test]
async fn nobody_waits_without_a_limit_or_from_a_named_network() {
    let (unlimited, _) = budget(UploadLimits::default());
    let (limited, _) = budget(limits(Some(500), Some(500)));
    let everywhere = remote(&unlimited, 1, StreamKind::Download);
    let at_home = limited.share(Uuid::nil(), StreamKind::Download, &from("192.168.1.20"));
    for share in [everywhere, at_home] {
        for _ in 0..1000 {
            assert_eq!(share.take(PIECE).await, None);
        }
    }
}

#[tokio::test]
async fn a_new_limit_reaches_a_response_already_running() {
    let store = InMemoryUploadLimitsRepository::default();
    let (budget, _clock) = budget(UploadLimits::default());
    let share = remote(&budget, 1, StreamKind::Playback);
    assert_eq!(share.take(PIECE).await, None);

    budget
        .change(&store, Some(limits(Some(500), None)))
        .await
        .unwrap();
    assert_eq!(share.take(PIECE).await, Some(Duration::ZERO));
    let mut waiting = pin!(share.take(PIECE));
    assert_eq!(ready(waiting.as_mut()).await, None);

    // And lifting it lets go what waits, with no time passing.
    budget
        .change(&store, Some(UploadLimits::default()))
        .await
        .unwrap();
    assert_eq!(ready(waiting.as_mut()).await, Some(Some(Duration::ZERO)));
}

/// The task that lets pieces go sleeps until the first may go; a piece that may
/// go sooner has to wake it.
#[tokio::test]
async fn somebody_with_a_short_wait_does_not_sit_out_somebody_elses_long_one() {
    let (budget, clock) = budget(limits(None, Some(8_000)));
    let (slow, quick) = (
        remote(&budget, 1, StreamKind::Playback),
        remote(&budget, 2, StreamKind::Playback),
    );
    slow.take(60_100_000).await;
    let mut slow = pin!(slow.take(PIECE));
    assert_eq!(ready(slow.as_mut()).await, None);
    settle().await;
    quick.take(1_100_000).await;
    let mut quick = pin!(quick.take(PIECE));
    assert_eq!(ready(quick.as_mut()).await, None);
    settle().await;

    clock.advance(Duration::from_secs(1));
    settle().await;

    assert!(ready(quick.as_mut()).await.is_some());
    assert_eq!(ready(slow.as_mut()).await, None);
}

#[tokio::test]
async fn an_administrators_limits_hold_until_they_are_cleared() {
    let store = InMemoryUploadLimitsRepository::default();
    let configured = limits(Some(20_000), None);
    let set = limits(None, Some(4_000));
    let (running, _) = budget(configured);
    running.restore(&store).await.unwrap();
    assert_eq!(running.limits(), configured);

    running.change(&store, Some(set)).await.unwrap();
    assert_eq!(running.limits(), set);
    let (restarted, _) = budget(configured);
    restarted.restore(&store).await.unwrap();
    assert_eq!(restarted.limits(), set);

    restarted.change(&store, None).await.unwrap();
    assert_eq!(restarted.limits(), configured);
    assert_eq!(store.find().await.unwrap(), None);
}

#[test]
fn only_what_is_certainly_at_home_is_exempt() {
    let (budget, _) = budget(UploadLimits::default());
    let claiming = |address: &str, claimed: &[&str]| Origin {
        claimed: claimed.iter().map(|entry| entry.parse().ok()).collect(),
        ..from(address)
    };
    for (origin, is_exempt, why) in [
        (from("192.168.1.20"), true, "a named network"),
        (from("fd12::1"), true, "a named IPv6 network"),
        (from("::ffff:192.168.1.20"), true, "an IPv4 address in IPv6"),
        (from("192.168.2.20"), false, "a network nobody named"),
        (from("192.168.1.10"), false, "a proxy, not saying for whom"),
        (Origin::default(), false, "no address"),
        (
            claiming("192.168.1.20", &["192.168.1.20", "172.18.0.2"]),
            true,
            "through trusted proxies alone",
        ),
        (
            claiming("192.168.1.30", &["203.0.113.9", "192.168.1.30"]),
            false,
            "a tunnel's near end, naming who it speaks for",
        ),
        (
            claiming("192.168.1.20", &["unknown", "192.168.1.20"]),
            false,
            "an address that cannot be read",
        ),
        (
            Origin {
                is_tunnelled: true,
                ..from("192.168.1.30")
            },
            false,
            "a tunnel's near end",
        ),
    ] {
        assert_eq!(budget.exemptions.covers(&origin), is_exempt, "{why}");
    }
}

#[test]
fn a_vpns_addresses_are_remote_even_inside_a_named_network() {
    let exemptions = Exemptions {
        networks: networks(&["100.0.0.0/8", "fd00::/8"]),
        proxies: Vec::new(),
    };
    for (address, is_exempt) in [
        ("100.63.0.1", true),
        ("100.64.0.1", false),
        ("fd12::1", true),
        ("fd7a:115c:a1e0::1", false),
    ] {
        assert_eq!(exemptions.covers(&from(address)), is_exempt, "{address}");
    }
}

#[test]
fn a_configuration_that_cannot_be_kept_is_refused_by_name() {
    let config = |kbps, per_user, network: &str| UploadConfig {
        limit_kbps: kbps,
        limit_per_user_kbps: per_user,
        exempt_networks: vec![network.to_owned(), String::new()],
    };
    assert!(
        config(Some(20_000), None, " 192.168.1.0/24")
            .validate()
            .is_ok()
    );
    for (config, variable) in [
        (config(Some(20), None, ""), "BEAM_UPLOAD_LIMIT_KBPS"),
        (config(None, Some(0), ""), "BEAM_UPLOAD_LIMIT_PER_USER_KBPS"),
        (config(None, None, "home"), "BEAM_UPLOAD_EXEMPT_NETWORKS"),
        (
            config(None, None, "0.0.0.0/0"),
            "BEAM_UPLOAD_EXEMPT_NETWORKS",
        ),
        (
            config(None, None, "100.64.0.0/10"),
            "BEAM_UPLOAD_EXEMPT_NETWORKS",
        ),
    ] {
        let refused = config.validate().unwrap_err().to_string();
        assert!(refused.contains(variable), "{refused}");
    }
}
