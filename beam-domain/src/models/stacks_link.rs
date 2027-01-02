//! The link between a user's account and their account on the connected Stacks
//! server, and the pairing that makes one (issue #725).

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// An account on the Stacks server, as that server names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StacksAccount {
    /// Opaque: it means nothing here.
    pub id: String,
    /// Shown to the user, as text.
    pub name: String,
}

/// A link that both servers know of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StacksAccountLink {
    /// Chosen by Stacks. Both servers name the link by it.
    pub id: Uuid,
    pub user_id: Uuid,
    pub account: StacksAccount,
    pub linked_at: DateTime<Utc>,
}

/// A pairing a user begins: nothing is linked yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewStacksPairing {
    pub user_id: Uuid,
    /// The session that began, the only one that may complete it.
    pub session_id: Uuid,
    /// The SHA-256 of the code, in lower-case hex. The code is not stored.
    pub code_hash: String,
    pub expires_at: DateTime<Utc>,
}

/// A pairing under way. A user has at most one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StacksPairing {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub expires_at: DateTime<Utc>,
    /// Set once Stacks spent the code, because the user approved there.
    pub redeemed: Option<RedeemedPairing>,
}

/// What Stacks said as it spent a pairing's code: the link to be, which is
/// pending until Stacks accepts the confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedeemedPairing {
    pub link: Uuid,
    pub account: StacksAccount,
}
