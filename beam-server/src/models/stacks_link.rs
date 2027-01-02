//! Wire types of the connected Stacks server (ADR-0030): the administrator's
//! view of it, and a user's link with their account there (issue #725).

use beam_domain::models::stacks_link::StacksAccountLink;
use jiff::Timestamp;
use kynos::Schema;
use serde::{Deserialize, Serialize};
use stacks_link::verify::CLOCK_SKEW_SECS;
use stacks_link::{PeerAddress, Token};

use crate::models::time::timestamp;
use crate::services::stacks_link::accounts::StacksLinkState;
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

/// What the caller's account has to do with Stacks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct StacksAccountStatus {
    /// The address of the connected Stacks server, or `null` when none is
    /// connected, and there is nothing to link with.
    pub server_url: Option<String>,
    /// The Stacks account the caller's is linked to, if any. A pending link
    /// comes before the one it replaces.
    pub link: Option<LinkedStacksAccount>,
    /// The link that `link`, which is pending, replaces once Stacks answers.
    /// It stays in use until then, and if Stacks never does.
    pub replaces: Option<LinkedStacksAccount>,
}

/// The Stacks account a Beam account is linked to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct LinkedStacksAccount {
    /// What Stacks calls it. Text from another server.
    pub account_name: String,
    /// When they were linked. `null` while the link is pending: the user
    /// approved it, and Stacks has yet to answer. It then links within ten
    /// minutes, or is gone.
    pub linked_at: Option<Timestamp>,
}

/// A link that was begun.
#[derive(Clone, Serialize, Deserialize, Schema)]
pub struct StacksPairingStart {
    /// Where the browser goes for the user to approve it on Stacks. It holds a
    /// secret, works once, and for ten minutes.
    pub approval_url: String,
}

/// What Stacks sent the browser back with.
#[derive(Clone, Debug, Serialize, Deserialize, Schema)]
pub struct StacksPairingConfirmation {
    /// The `confirmation` in the fragment of the address.
    pub confirmation: Token,
}

impl StacksAccountStatus {
    /// Without a connected server.
    pub fn unconnected() -> Self {
        Self {
            server_url: None,
            link: None,
            replaces: None,
        }
    }

    pub fn new(server: &StacksLink, state: StacksLinkState) -> Self {
        let (link, replaces) = match state {
            StacksLinkState::Unlinked => (None, None),
            StacksLinkState::Pending { account, replaces } => {
                let pending = LinkedStacksAccount {
                    account_name: account.name,
                    linked_at: None,
                };
                (Some(pending), replaces.map(Into::into))
            }
            StacksLinkState::Linked(link) => (Some(link.into()), None),
        };
        Self {
            server_url: Some(origin(server.address())),
            link,
            replaces,
        }
    }
}

impl From<StacksAccountLink> for LinkedStacksAccount {
    fn from(link: StacksAccountLink) -> Self {
        Self {
            account_name: link.account.name,
            linked_at: Some(timestamp(link.linked_at)),
        }
    }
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
