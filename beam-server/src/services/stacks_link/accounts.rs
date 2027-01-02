//! Linking a user's account with their account on the Stacks server (issue
//! #725): Beam's side of "Pairing" and "Ending a link" in the peer protocol.
//!
//! 1. [`StacksAccounts::begin`] makes a code for one session, and the address
//!    on Stacks where the user approves it.
//! 2. Stacks asks whose the code is ([`StacksAccounts::look_up`]) and spends
//!    it ([`StacksAccounts::redeem`]). The link is pending from here on.
//! 3. [`StacksAccounts::confirm`] takes what the browser brought back, from
//!    the session that began and no other, and hands it to Stacks. The link is
//!    active once Stacks' answer is read.
//!
//! Ending a link works at once. Stacks is told from the background, again each
//! minute until it hears ([`StacksAccounts::run`]).

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use beam_auth::utils::models::User;
use beam_auth::utils::repository::UserRepository;
use beam_domain::models::stacks_link::{
    NewStacksPairing, RedeemedPairing, StacksAccount, StacksAccountLink, StacksPairing,
};
use beam_domain::repositories::StacksLinkRepository;
use beam_domain::services::Clock;
use beam_domain::utils::hex;
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::DbErr;
use stacks_link::client::REQUEST_TIMEOUT;
use stacks_link::wire::pairing::{PAIRING_LIFETIME_SECS, approval_url};
use stacks_link::wire::{
    ConfirmPairing, EndLink, LinkAccount, LinkEventBatch, PairingRequest, WatchStateQuery,
    WatchStates,
};
use stacks_link::{Client, ClientError, Fingerprint, KeyError, PeerAddress, StacksServer, Token};
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

use crate::models::time::timestamp;

/// How often Stacks is told again of the links that ended, and expired
/// pairings are deleted.
pub(super) const SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// The first wait before a confirmation is repeated. Each is twice the last.
pub(super) const FIRST_RETRY: Duration = Duration::from_secs(1);
/// The longest wait before a confirmation is repeated.
const LONGEST_RETRY: Duration = Duration::from_secs(30);

/// The longest id or name of an account that either server keeps.
const MAX_ACCOUNT_TEXT: usize = 255;

/// The operations of the Stacks server this needs.
#[async_trait]
pub trait StacksPeer: Send + Sync + std::fmt::Debug {
    /// Hand over the confirmation the user's browser brought back.
    async fn confirm(&self, pairing: &ConfirmPairing) -> Result<(), ClientError>;

    /// Tell Stacks that a link was ended here.
    async fn end(&self, link: &EndLink) -> Result<(), ClientError>;

    /// Tell Stacks what a linked user watched and unwatched.
    async fn deliver(&self, batch: &LinkEventBatch) -> Result<(), ClientError>;

    /// What a linked user's data on Stacks says of some titles.
    async fn watch_states(&self, query: &WatchStateQuery) -> Result<WatchStates, ClientError>;
}

#[async_trait]
impl StacksPeer for Client<StacksServer> {
    async fn confirm(&self, pairing: &ConfirmPairing) -> Result<(), ClientError> {
        self.confirm_pairing(pairing).await
    }

    async fn end(&self, link: &EndLink) -> Result<(), ClientError> {
        self.end_link(link).await
    }

    async fn deliver(&self, batch: &LinkEventBatch) -> Result<(), ClientError> {
        self.deliver_events(batch).await
    }

    async fn watch_states(&self, query: &WatchStateQuery) -> Result<WatchStates, ClientError> {
        Client::watch_states(self, query).await
    }
}

/// Whether the peer may yet answer the same call differently: it gave no
/// answer, a `429` or a `5xx`.
pub(super) fn is_unanswered(error: &ClientError) -> bool {
    match error {
        ClientError::Timeout | ClientError::Unreachable(_) => true,
        ClientError::Status(status) => status.as_u16() == 429 || status.is_server_error(),
        _ => false,
    }
}

/// What a user's account has to do with Stacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StacksLinkState {
    Unlinked,
    /// The user approved it, and Stacks has yet to answer the confirmation.
    /// The link it `replaces` stays in use until then.
    Pending {
        account: StacksAccount,
        replaces: Option<StacksAccountLink>,
    },
    Linked(StacksAccountLink),
}

/// Why no pairing could begin.
#[derive(Debug, thiserror::Error)]
pub enum BeginError {
    #[error("no pairing code could be made: {0}")]
    Code(#[from] KeyError),
    #[error(transparent)]
    Db(#[from] DbErr),
}

/// Why a code of a pairing was not accepted.
#[derive(Debug, thiserror::Error)]
pub enum PairingError {
    /// Unknown, expired or used: the protocol does not say which.
    #[error("the pairing code is unknown, expired or used")]
    Refused,
    #[error(transparent)]
    Db(#[from] DbErr),
}

/// Why a confirmation made no link.
#[derive(Debug, thiserror::Error)]
pub enum ConfirmError {
    /// This session began no pairing that waits for a confirmation, or Stacks
    /// does not know this confirmation.
    #[error("the pairing is unknown, expired or was completed")]
    Refused,
    /// Stacks answered something else than the protocol says.
    #[error("Stacks did not complete the pairing: {0}")]
    Stacks(ClientError),
    #[error(transparent)]
    Db(#[from] DbErr),
}

/// Why a request on a link is not acted on.
#[derive(Debug, thiserror::Error)]
pub enum LinkUnusable {
    /// It was ended, or never existed.
    #[error("the link was ended")]
    Ended,
    /// Its user is disabled.
    #[error("the account of the link is disabled")]
    Suspended,
    /// Stacks has yet to answer its confirmation.
    #[error("the link is not confirmed yet")]
    Pending,
    #[error(transparent)]
    Db(#[from] DbErr),
}

/// See the module documentation.
#[derive(Debug)]
pub struct StacksAccounts {
    /// This server's own key, which Stacks knows it by.
    own: Fingerprint,
    /// Where users open Stacks.
    address: PeerAddress,
    peer: Arc<dyn StacksPeer>,
    links: Arc<dyn StacksLinkRepository>,
    users: Arc<dyn UserRepository>,
    clock: Arc<dyn Clock>,
    /// The links whose confirmation is being handed over.
    confirming: StdMutex<HashSet<Uuid>>,
    /// Woken when there is an ended link to tell Stacks of.
    ended: Notify,
}

/// An account as the peer protocol names it.
fn account_of(user: &User) -> LinkAccount {
    LinkAccount {
        id: user.id.to_string(),
        display_name: user.display_name.chars().take(MAX_ACCOUNT_TEXT).collect(),
    }
}

/// What is kept of the account Stacks names, which is shown as text. `None`
/// when its id is none.
fn cleaned(account: LinkAccount) -> Option<StacksAccount> {
    let LinkAccount { id, display_name } = account;
    if id.is_empty() || id.chars().count() > MAX_ACCOUNT_TEXT || id.contains(char::is_control) {
        return None;
    }
    let name: String = display_name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ACCOUNT_TEXT)
        .collect();
    let name = match name.trim() {
        "" => id.clone(),
        name => name.to_owned(),
    };
    Some(StacksAccount { id, name })
}

fn hash(code: &Token) -> String {
    hex::encode_lower(&code.hash())
}

/// How long an expired pairing may still be completed by a call under way.
fn grace() -> TimeDelta {
    TimeDelta::seconds(REQUEST_TIMEOUT.as_secs() as i64 + 5)
}

impl StacksAccounts {
    pub fn new(
        own: Fingerprint,
        address: PeerAddress,
        peer: Arc<dyn StacksPeer>,
        links: Arc<dyn StacksLinkRepository>,
        users: Arc<dyn UserRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            own,
            address,
            peer,
            links,
            users,
            clock,
            confirming: StdMutex::default(),
            ended: Notify::new(),
        }
    }

    /// When a code or a pending link that starts now is worth nothing.
    fn expiry(&self) -> DateTime<Utc> {
        self.clock.now() + TimeDelta::seconds(PAIRING_LIFETIME_SECS)
    }

    /// Begin a pairing for `session`, in place of any the user began before.
    /// Returns where the browser goes to have it approved, which holds the
    /// code: a secret.
    ///
    /// # Errors
    ///
    /// When no code can be made or stored.
    pub async fn begin(&self, user_id: Uuid, session_id: Uuid) -> Result<String, BeginError> {
        let code = Token::generate()?;
        let pairing = NewStacksPairing {
            user_id,
            session_id,
            code_hash: hash(&code),
            expires_at: self.expiry(),
        };
        self.links.begin_pairing(pairing, self.clock.now()).await?;
        self.ended.notify_one();
        Ok(approval_url(&self.address, &self.own, &code).into())
    }

    /// The user of a pairing, unless they are disabled.
    async fn user(&self, pairing: &StacksPairing) -> Result<User, PairingError> {
        self.users
            .find_by_id(pairing.user_id)
            .await?
            .filter(|user| !user.disabled)
            .ok_or(PairingError::Refused)
    }

    /// Say whose `code` this is, without spending it.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] for a code that cannot be spent.
    pub async fn look_up(&self, code: &Token) -> Result<PairingRequest, PairingError> {
        let now = self.clock.now();
        let pairing = self
            .links
            .pairing_by_code(&hash(code))
            .await?
            .filter(|pairing| pairing.redeemed.is_none() && pairing.expires_at > now)
            .ok_or(PairingError::Refused)?;
        Ok(PairingRequest {
            account: account_of(&self.user(&pairing).await?),
            expires_at: timestamp(pairing.expires_at),
        })
    }

    /// Spend `code` for `link`, because the user approved it as `account` on
    /// Stacks. Asking again for the same link answers the same. Nothing is
    /// linked yet.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] for a code that cannot be spent, and for a
    /// link id or an account that cannot be kept.
    pub async fn redeem(
        &self,
        code: &Token,
        link: Uuid,
        account: LinkAccount,
    ) -> Result<LinkAccount, PairingError> {
        let code_hash = hash(code);
        let pairing = self
            .links
            .pairing_by_code(&code_hash)
            .await?
            .ok_or(PairingError::Refused)?;
        let user = self.user(&pairing).await?;
        let account = cleaned(account).ok_or(PairingError::Refused)?;
        self.links
            .redeem(
                &code_hash,
                RedeemedPairing { link, account },
                self.clock.now(),
                self.expiry(),
            )
            .await?
            .ok_or(PairingError::Refused)?;
        Ok(account_of(&user))
    }

    /// Complete the pairing `session_id` began, with the confirmation the
    /// browser brought back from Stacks.
    ///
    /// Succeeds when the link is active, and also when Stacks gave no answer:
    /// the confirmation is then repeated from the background until it does or
    /// the pending link expires. [`Self::state`] says which.
    ///
    /// # Errors
    ///
    /// Why there will be no link.
    pub async fn confirm(
        self: &Arc<Self>,
        user_id: Uuid,
        session_id: Uuid,
        confirmation: Token,
    ) -> Result<(), ConfirmError> {
        let now = self.clock.now();
        let pairing = self
            .links
            .pairing_of_user(user_id)
            .await?
            .filter(|pairing| pairing.session_id == session_id && pairing.expires_at > now)
            .ok_or(ConfirmError::Refused)?;
        let link = pairing.redeemed.ok_or(ConfirmError::Refused)?.link;
        let Some(confirming) = Confirming::of(self, link) else {
            // Sent twice: the first is still at it.
            return Ok(());
        };
        let pairing_until = pairing.expires_at;
        let (answer, answered) = oneshot::channel();
        // A task of its own, because a browser that goes away drops this
        // future, and Stacks may have accepted by then.
        tokio::spawn(async move {
            let pairing = ConfirmPairing { link, confirmation };
            confirming
                .accounts
                .hand_over(&pairing, pairing_until, answer)
                .await;
        });
        answered.await.unwrap_or(Ok(()))
    }

    /// Hand a confirmation to Stacks until it answers, or until `expires_at`.
    /// Says on `answer` how the first attempt went.
    async fn hand_over(
        &self,
        pairing: &ConfirmPairing,
        expires_at: DateTime<Utc>,
        answer: oneshot::Sender<Result<(), ConfirmError>>,
    ) {
        let link = pairing.link;
        let mut answer = Some(answer);
        let mut say = |outcome| {
            if let Some(answer) = answer.take() {
                // Nobody listens any more when the browser went away.
                let _ = answer.send(outcome);
            }
        };
        let mut wait = FIRST_RETRY;
        loop {
            match self.peer.confirm(pairing).await {
                Ok(()) => match self.links.activate(link, self.clock.now()).await {
                    Ok(true) => {
                        tracing::info!(%link, "linked an account to Stacks");
                        // It may have replaced another.
                        self.ended.notify_one();
                        return say(Ok(()));
                    }
                    Ok(false) => {
                        tracing::info!(%link, "a link was ended before it was confirmed");
                        return say(Err(ConfirmError::Refused));
                    }
                    Err(error) => {
                        tracing::error!(%link, %error, "could not store a confirmed link");
                    }
                },
                Err(error) if is_unanswered(&error) => {
                    tracing::info!(%link, %error, "Stacks did not answer a confirmation");
                }
                Err(error) => {
                    tracing::warn!(%link, %error, "Stacks refused a confirmation");
                    if let Err(error) = self.links.forget(link).await {
                        tracing::error!(%link, %error, "could not delete a refused pairing");
                    }
                    return say(Err(match error {
                        ClientError::PairingRefused
                        | ClientError::LinkEnded
                        | ClientError::LinkSuspended => ConfirmError::Refused,
                        error => ConfirmError::Stacks(error),
                    }));
                }
            }
            say(Ok(()));
            self.clock.sleep(wait).await;
            wait = (wait * 2).min(LONGEST_RETRY);
            if self.clock.now() >= expires_at {
                tracing::info!(%link, "a pending link expired");
                return;
            }
        }
    }

    /// What the user's account has to do with Stacks now.
    ///
    /// # Errors
    ///
    /// When the store fails.
    pub async fn state(&self, user_id: Uuid) -> Result<StacksLinkState, DbErr> {
        // The pairing first: one that becomes a link in between is then found
        // as the link.
        let pairing = self.links.pairing_of_user(user_id).await?;
        let link = self.links.find_by_user(user_id).await?;
        let pending = pairing
            .filter(|pairing| pairing.expires_at > self.clock.now())
            .and_then(|pairing| pairing.redeemed)
            .filter(|redeemed| link.as_ref().is_none_or(|link| link.id != redeemed.link));
        Ok(match (pending, link) {
            (Some(RedeemedPairing { link: _, account }), replaces) => {
                StacksLinkState::Pending { account, replaces }
            }
            (None, Some(link)) => StacksLinkState::Linked(link),
            (None, None) => StacksLinkState::Unlinked,
        })
    }

    /// The link a request of the Stacks server names, if it may be acted on.
    /// Every operation on a link asks this first.
    ///
    /// # Errors
    ///
    /// Why it may not.
    pub async fn usable(&self, link: Uuid) -> Result<StacksAccountLink, LinkUnusable> {
        // The pairing first: one that becomes a link in between must not read
        // as ended, which would have Stacks end its side.
        let pairing = self.links.pairing_by_link(link).await?;
        if let Some(link) = self.links.find(link).await? {
            let user = self.users.find_by_id(link.user_id).await?;
            return match user {
                None => Err(LinkUnusable::Ended),
                Some(user) if user.disabled => Err(LinkUnusable::Suspended),
                Some(_) => Ok(link),
            };
        }
        // A confirmation under way as it expires may still succeed.
        let held = pairing.is_some_and(|it| it.expires_at + grace() > self.clock.now());
        Err(if held {
            LinkUnusable::Pending
        } else {
            LinkUnusable::Ended
        })
    }

    /// End the user's link, or the pairing under way, here and now. Stacks is
    /// told from the background.
    ///
    /// # Errors
    ///
    /// When the store fails.
    pub async fn end(&self, user_id: Uuid) -> Result<(), DbErr> {
        self.links.end_for_user(user_id, self.clock.now()).await?;
        self.ended.notify_one();
        Ok(())
    }

    /// Forget a link Stacks ended.
    ///
    /// # Errors
    ///
    /// When the store fails.
    pub async fn ended_by_stacks(&self, link: Uuid) -> Result<(), DbErr> {
        if self.links.forget(link).await? {
            tracing::info!(%link, "Stacks ended a link");
        }
        Ok(())
    }

    /// Tell Stacks of the links that ended here. One it does not hear of is
    /// kept for the next time.
    async fn tell_ended(&self) -> Result<(), DbErr> {
        for link in self.links.untold().await? {
            match self.peer.end(&EndLink { link }).await {
                Ok(()) | Err(ClientError::LinkEnded) => {
                    self.links.forget(link).await?;
                }
                Err(error) => {
                    tracing::info!(%link, %error, "could not tell Stacks that a link ended");
                    if is_unanswered(&error) {
                        // Nor will it hear of the others.
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    /// Tell Stacks of the links that end, as they do and again each minute,
    /// and delete expired pairings.
    pub async fn run(&self) {
        loop {
            if let Err(error) = self.tell_ended().await {
                tracing::warn!(%error, "could not read or delete the ended links");
            }
            let expired = self.links.forget_expired(self.clock.now() - grace());
            if let Err(error) = expired.await {
                tracing::warn!(%error, "could not delete expired pairings");
            }
            tokio::select! {
                () = self.clock.sleep(SWEEP_INTERVAL) => {}
                () = self.ended.notified() => {}
            }
        }
    }
}

/// That a link's confirmation is being handed over, by one task at a time.
struct Confirming {
    accounts: Arc<StacksAccounts>,
    link: Uuid,
}

impl Confirming {
    /// `None` when another task is at it.
    fn of(accounts: &Arc<StacksAccounts>, link: Uuid) -> Option<Self> {
        let mut confirming = accounts
            .confirming
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        confirming.insert(link).then(|| Self {
            accounts: accounts.clone(),
            link,
        })
    }
}

impl Drop for Confirming {
    fn drop(&mut self) {
        self.accounts
            .confirming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.link);
    }
}
