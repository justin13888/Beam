//! What this process knows and no database does: gone with a restart, and
//! shared by nothing outside it. Beam runs as exactly one replica (ADR-0018),
//! so there is no other process to agree with.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use beam_auth::utils::backchannel_logout::UsedLogoutTokens;
use beam_domain::services::Clock;

use crate::services::bandwidth::UploadBudget;
use crate::services::media_grant::MediaGrantSigner;
use crate::services::stream_registry::StreamRegistry;

/// See the module documentation.
#[derive(Debug)]
pub struct LiveState {
    pub media_grants: MediaGrantSigner,
    pub streams: Arc<StreamRegistry>,
    pub uploads: Arc<UploadBudget>,
    pub used_logout_tokens: UsedLogoutTokens,
    /// Requests arriving through a proxy Beam was not told to trust, so every
    /// client looks like that proxy (`BEAM_TRUSTED_PROXIES`).
    pub untrusted_proxy: Sighting,
    /// Requests for `/metrics` that came from outside.
    pub public_metrics: Sighting,
}

impl LiveState {
    pub fn new(clock: Arc<dyn Clock>, uploads: UploadBudget) -> Self {
        Self {
            media_grants: MediaGrantSigner::random(),
            streams: Arc::new(StreamRegistry::new(clock)),
            uploads: Arc::new(uploads),
            used_logout_tokens: UsedLogoutTokens::default(),
            untrusted_proxy: Sighting::default(),
            public_metrics: Sighting::default(),
        }
    }
}

/// Where a request came from, as far as the problems list needs to know.
#[derive(Debug, Clone, Copy)]
pub struct Arrival {
    /// The address on the other end of the connection.
    pub peer: IpAddr,
    /// Who the request is from, as far as proxies are trusted.
    pub client: Option<IpAddr>,
    /// Whether something named the client in `X-Forwarded-For`.
    pub was_forwarded: bool,
    pub is_for_metrics: bool,
}

impl LiveState {
    /// Notes what `arrival` shows about how this server is set up.
    pub fn observe(&self, arrival: Arrival, now: Instant) {
        let Arrival {
            peer,
            client,
            was_forwarded,
            is_for_metrics,
        } = arrival;
        // A trusted proxy's word is taken for who the client is. A peer on a
        // public address is a stranger writing headers rather than a proxy.
        if was_forwarded && client == Some(peer) && is_nearby(peer) {
            self.untrusted_proxy.note(now);
        }
        if is_for_metrics && (was_forwarded || !is_nearby(peer)) {
            self.public_metrics.note(now);
        }
    }
}

/// Whether `address` is on this machine or a private network. Shared address
/// space (100.64.0.0/10, RFC 6598) counts: Tailscale and some Kubernetes pod
/// networks use it, and it is not reachable from the internet.
fn is_nearby(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || is_shared(v4)
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// `Ipv4Addr::is_shared`, which is not stable yet.
pub(crate) fn is_shared(address: Ipv4Addr) -> bool {
    let [first, second, _, _] = address.octets();
    first == 100 && (64..128).contains(&second)
}

/// When something was last seen, for as long as that counts.
#[derive(Debug, Default)]
pub struct Sighting(Mutex<Option<Instant>>);

impl Sighting {
    /// How long one sighting counts. A server somebody uses sees another well
    /// within it, so what was fixed goes away by itself.
    pub const REMEMBERED: Duration = Duration::from_secs(24 * 60 * 60);

    pub fn note(&self, now: Instant) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
    }

    pub fn is_recent(&self, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|seen| now.saturating_duration_since(seen) < Self::REMEMBERED)
    }
}

#[cfg(test)]
mod tests {
    use beam_domain::services::TestClock;

    use super::*;

    /// Whether the proxy looks untrusted, and the metrics public, after one
    /// request from `peer`.
    fn after(peer: &str, client: &str, was_forwarded: bool, is_for_metrics: bool) -> (bool, bool) {
        let clock = Arc::new(TestClock::new());
        let uploads = UploadBudget::new(clock.clone(), Default::default(), Default::default());
        let live = LiveState::new(clock, uploads);
        let now = Instant::now();
        let arrival = Arrival {
            peer: peer.parse().unwrap(),
            client: Some(client.parse().unwrap()),
            was_forwarded,
            is_for_metrics,
        };
        live.observe(arrival, now);
        let seen = |now| {
            (
                live.untrusted_proxy.is_recent(now),
                live.public_metrics.is_recent(now),
            )
        };
        assert_eq!(seen(now + Sighting::REMEMBERED), (false, false));
        seen(now)
    }

    #[test]
    fn a_nearby_proxy_whose_word_is_not_taken_is_untrusted() {
        for nearby in [
            "127.0.0.1",
            "172.18.0.2",
            "::ffff:10.0.0.1",
            "fd00::1",
            "100.64.0.1",
        ] {
            assert_eq!(
                after(nearby, nearby, true, false),
                (true, false),
                "{nearby}"
            );
            assert_eq!(after(nearby, nearby, false, false), (false, false));
        }
        let trusted = after("172.18.0.2", "203.0.113.9", true, false);
        assert_eq!(trusted, (false, false));
        let stranger = after("203.0.113.9", "203.0.113.9", true, false);
        assert_eq!(stranger, (false, false));
    }

    #[test]
    fn shared_address_space_is_nearby_and_what_surrounds_it_is_not() {
        for (address, is_public) in [
            ("100.63.255.255", true),
            ("100.64.0.0", false),
            ("100.127.255.255", false),
            ("100.128.0.0", true),
            ("101.64.0.0", true),
        ] {
            let seen = after(address, address, false, true);
            assert_eq!(seen, (false, is_public), "{address}");
        }
    }

    #[test]
    fn metrics_read_from_outside_or_through_a_proxy_are_public() {
        assert_eq!(after("10.0.0.5", "10.0.0.5", false, true), (false, false));
        assert_eq!(
            after("203.0.113.9", "203.0.113.9", false, true),
            (false, true)
        );
        assert_eq!(
            after("172.18.0.2", "203.0.113.9", true, true),
            (false, true)
        );
    }
}
