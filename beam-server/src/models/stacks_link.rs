//! Wire types of the administrator's view of the connected Stacks server
//! (ADR-0029). None holds a secret.

use jiff::Timestamp;
use kynos::Schema;
use serde::{Deserialize, Serialize};
use stacks_link::PeerAddress;
use stacks_link::verify::CLOCK_SKEW_SECS;

use crate::models::time::timestamp;
use crate::services::stacks_link::{StacksLink, StacksStatus};

/// The Stacks server this one is connected to, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct StacksConnection {
    /// `null` when the operator configured none.
    pub server: Option<StacksServer>,
}

/// The connected Stacks server, and how it is doing since this server started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct StacksServer {
    /// The fingerprint of this server's own link key, for the administrator of
    /// the Stacks server.
    pub own_fingerprint: String,
    /// The fingerprint the Stacks server's link key has to have.
    pub fingerprint: String,
    /// The address users open Stacks at.
    pub url: String,
    /// The address this server calls Stacks at.
    pub server_url: String,
    pub state: StacksServerState,
    /// When it was last checked.
    pub checked_at: Option<Timestamp>,
    /// When it last passed a check, or sent a request that was accepted.
    pub last_contact_at: Option<Timestamp>,
    /// How many seconds its clock is ahead of this server's; negative when it
    /// is behind.
    pub clock_difference_secs: Option<i64>,
    /// How far apart the clocks may be before signed requests are refused.
    pub clock_tolerance_secs: i64,
    /// The last check that failed, kept once the server is back.
    pub last_failure: Option<StacksFailure>,
}

/// Whether the Stacks server is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum StacksServerState {
    /// Not checked yet; the first check runs at startup.
    Unchecked,
    /// It answered the last check with the configured key.
    Reachable,
    /// It did not; `last_failure` says why.
    Unreachable,
}

/// A check of the Stacks server that failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct StacksFailure {
    pub failed_at: Timestamp,
    /// Why, in a sentence for the administrator.
    pub reason: String,
}

/// An address as an administrator writes it, without the final slash.
fn origin(address: &PeerAddress) -> String {
    address.as_url().as_str().trim_end_matches('/').to_owned()
}

impl From<&StacksLink> for StacksServer {
    fn from(link: &StacksLink) -> Self {
        let StacksStatus {
            reachable,
            checked_at,
            last_contact_at,
            clock_difference_secs,
            last_failure,
        } = link.status();
        Self {
            own_fingerprint: link.public_key().fingerprint().to_string(),
            fingerprint: link.stacks_fingerprint().to_string(),
            url: origin(link.address()),
            server_url: origin(link.server_address()),
            state: match reachable {
                None => StacksServerState::Unchecked,
                Some(true) => StacksServerState::Reachable,
                Some(false) => StacksServerState::Unreachable,
            },
            checked_at: checked_at.map(timestamp),
            last_contact_at: last_contact_at.map(timestamp),
            clock_difference_secs,
            clock_tolerance_secs: CLOCK_SKEW_SECS,
            last_failure: last_failure.map(|(failed_at, error)| StacksFailure {
                failed_at: timestamp(failed_at),
                reason: error.to_string(),
            }),
        }
    }
}
