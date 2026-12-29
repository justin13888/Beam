//! What a request's headers say about where it came from, for the upload limits
//! to tell a home device from a remote one.

use std::convert::Infallible;
use std::net::IpAddr;

use kynos::extract::FromRequestParts;
use kynos::extract::describe::Describe;
use kynos::http::forwarded::Forwarded;
use kynos::http::{HeaderMap, Parts};
use kynos::router::operation::OperationCx;

use crate::services::bandwidth::Origin;

/// What the services that tunnel to a home server add to a request. A tunnel's
/// near end is a program at home, so its address says nothing about the client.
const TUNNEL_HEADERS: [&str; 5] = [
    "cf-connecting-ip",
    "cf-ray",
    "tailscale-funnel-request",
    "tailscale-user-login",
    // RFC 7239's, which Beam reads from nobody: whoever sends it knows more
    // about the request than Beam does.
    "forwarded",
];

/// Every address the forwarding headers name. An entry that is not a plain
/// address is `None`, which makes the request a remote one: one with a port
/// too, which no proxy Beam supports sends.
fn claimed(headers: &HeaderMap) -> Vec<Option<IpAddr>> {
    ["x-forwarded-for", "x-real-ip"]
        .iter()
        .flat_map(|name| headers.get_all(*name))
        .flat_map(|value| match value.to_str() {
            Ok(value) => value
                .split(',')
                .map(|entry| entry.trim().parse().ok())
                .collect(),
            Err(_) => vec![None],
        })
        .collect()
}

impl<C: Sync> FromRequestParts<C> for Origin {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, context: &C) -> Result<Self, Self::Rejection> {
        let forwarded = Forwarded::from_request_parts(parts, context).await?;
        let headers = &parts.headers;
        Ok(Self {
            client: forwarded.client(),
            claimed: claimed(headers),
            is_tunnelled: TUNNEL_HEADERS
                .iter()
                .any(|name| headers.contains_key(*name)),
        })
    }
}

/// Undescribed, like the client address: what proxies say on the way, never
/// something a client sends.
impl Describe for Origin {
    fn describe(operation: &mut OperationCx<'_>) {
        let _ = operation;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_a_header_names_is_read_and_what_is_not_one_is_kept_as_unreadable() {
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", "203.0.113.9, unknown".parse().unwrap());
        headers.append("x-forwarded-for", "192.168.1.30".parse().unwrap());
        headers.append("x-real-ip", "fd12::1".parse().unwrap());
        assert_eq!(
            claimed(&headers),
            [
                Some("203.0.113.9".parse().unwrap()),
                None,
                Some("192.168.1.30".parse().unwrap()),
                Some("fd12::1".parse().unwrap()),
            ]
        );
    }
}
