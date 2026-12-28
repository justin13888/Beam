//! What this process knows and no database does: gone with a restart, and
//! shared by nothing outside it. Beam runs as exactly one replica (ADR-0018),
//! so there is no other process to agree with.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use beam_auth::utils::backchannel_logout::UsedLogoutTokens;
use beam_domain::services::Clock;

use crate::services::media_grant::MediaGrantSigner;
use crate::services::stream_registry::StreamRegistry;

/// See the module documentation.
#[derive(Debug)]
pub struct LiveState {
    pub media_grants: MediaGrantSigner,
    pub streams: Arc<StreamRegistry>,
    pub used_logout_tokens: UsedLogoutTokens,
    pub untrusted_proxy: UntrustedProxy,
}

impl LiveState {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            media_grants: MediaGrantSigner::random(),
            streams: Arc::new(StreamRegistry::new(clock)),
            used_logout_tokens: UsedLogoutTokens::default(),
            untrusted_proxy: UntrustedProxy::default(),
        }
    }
}

/// Whether requests are arriving through a proxy Beam was not told to trust,
/// so every client looks like that proxy (`BEAM_TRUSTED_PROXIES`).
#[derive(Debug, Default)]
pub struct UntrustedProxy(Mutex<Option<Instant>>);

impl UntrustedProxy {
    /// How long one sighting counts for. A server somebody uses sees another
    /// well within it, and a fixed setup needs a restart, which forgets this.
    pub const REMEMBERED: Duration = Duration::from_secs(24 * 60 * 60);

    /// Notes a request that carried a forwarding header its peer is not
    /// trusted to set. A peer on a public address is ignored: that is a
    /// stranger writing headers, not a proxy.
    pub fn saw(&self, peer: IpAddr, now: Instant) {
        let near = match peer.to_canonical() {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local()
            }
        };
        if near {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
        }
    }

    pub fn is_suspected(&self, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|seen| now.saturating_duration_since(seen) < Self::REMEMBERED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_nearby_peer_is_a_proxy_and_only_for_a_day() {
        let start = Instant::now();
        for (peer, near) in [
            ("127.0.0.1", true),
            ("172.18.0.2", true),
            ("::ffff:10.0.0.1", true),
            ("fd00::1", true),
            ("203.0.113.9", false),
            ("2001:db8::1", false),
        ] {
            let seen = UntrustedProxy::default();
            assert!(!seen.is_suspected(start));
            seen.saw(peer.parse().unwrap(), start);
            assert_eq!(seen.is_suspected(start), near, "{peer}");
            assert!(!seen.is_suspected(start + UntrustedProxy::REMEMBERED));
        }
    }
}
