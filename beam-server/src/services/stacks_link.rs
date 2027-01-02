//! The Stacks server the administrator connected (ADR-0030): whether a request
//! is its, and how it is doing.
//!
//! The `stacks-link` crate is the protocol, shared with Stacks: keys, request
//! signatures and the bodies of the operations. Here is this server's side of
//! it. Who the peer is comes from the configuration ([`settings`]), its key
//! from itself ([`key_source`]), held to the configured fingerprint, and the
//! nonces it has spent from the database. The links between users' accounts and
//! accounts there are [`accounts`]'s.
//!
//! A Stacks server that is down, or that answers with another key, is recorded
//! and asked again. It never stops Beam from starting or playing.

pub mod accounts;
mod key_source;
mod positions;
mod settings;
pub mod sync;
mod titles;

use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use beam_auth::utils::repository::UserRepository;
use beam_domain::repositories::{
    LinkNonceRepository, MovieRepository, ShowRepository, StacksLinkRepository,
    WatchStateRepository, WatchSyncRepository,
};
use beam_domain::services::Clock;
use chrono::{DateTime, Utc};
use jiff::Timestamp;
use kynos::http::HeaderMap;
use sea_orm::DbErr;
use stacks_link::verify::NonceStore;
use stacks_link::{
    Client, Fingerprint, KeyError, PeerAddress, PendingRequest, PublicKey, RequestHead, SecretKey,
    StacksServer, Verifier, VerifyError,
};
use tokio::sync::Mutex;

use accounts::{StacksAccounts, StacksPeer};
pub use key_source::{Answer, CheckError, HttpStacksKeySource, StacksKeySource};
use positions::Positions;
pub use settings::{StacksConfig, StacksSettings};
use sync::StacksSync;

use crate::models::time::timestamp;
use crate::services::sources::SourceCatalog;

/// How often the Stacks server is checked.
const CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// How long after a check a request may ask for another one. A stranger can
/// claim to be the Stacks server before its key is known, and must not make
/// Beam call it each time.
pub const CHECK_COOLDOWN: Duration = Duration::from_secs(10);

/// Why a request was not accepted as the Stacks server's. Safe to answer with.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error(transparent)]
    Signature(#[from] VerifyError),
    #[error("the key of the server that signed the request could not be fetched yet")]
    KeyUnavailable,
}

impl Refusal {
    /// Whether the request itself may be fine, so that Stacks should send it
    /// again later.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::KeyUnavailable | Self::Signature(VerifyError::NonceStore(_))
        )
    }

    /// Log it. Nobody is named: until both signatures verify, whoever sent the
    /// request only claims to be the Stacks server.
    fn noted(self) -> Self {
        if let Self::Signature(VerifyError::NonceStore(error)) = &self {
            tracing::error!(%error, "could not record the nonce of a server's request");
        } else {
            tracing::info!(reason = %self, "refused a server's request");
        }
        self
    }
}

/// How the Stacks server is doing, as far as this process knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StacksStatus {
    /// Whether the last check passed; `None` before the first.
    pub reachable: Option<bool>,
    pub checked_at: Option<DateTime<Utc>>,
    /// When a check last passed, or a request of its was last accepted.
    pub last_contact_at: Option<DateTime<Utc>>,
    /// How many seconds its clock is ahead of this server's.
    pub clock_difference_secs: Option<i64>,
    /// The last check that failed, kept once the server is back.
    pub last_failure: Option<(DateTime<Utc>, CheckError)>,
}

/// The stores a [`StacksLink`] is built on.
#[derive(Debug)]
pub struct StacksRepositories {
    pub nonces: Arc<dyn LinkNonceRepository>,
    pub links: Arc<dyn StacksLinkRepository>,
    pub sync: Arc<dyn WatchSyncRepository>,
    pub users: Arc<dyn UserRepository>,
    pub movies: Arc<dyn MovieRepository>,
    pub shows: Arc<dyn ShowRepository>,
    pub watch: Arc<dyn WatchStateRepository>,
    pub sources: Arc<SourceCatalog>,
}

/// What a [`StacksLink`] is built on.
#[derive(Debug)]
pub struct StacksDependencies {
    pub source: Arc<dyn StacksKeySource>,
    pub peer: Arc<dyn StacksPeer>,
    pub repositories: StacksRepositories,
    pub clock: Arc<dyn Clock>,
}

/// See the module documentation.
#[derive(Debug)]
pub struct StacksLink {
    settings: StacksSettings,
    accounts: Arc<StacksAccounts>,
    sync: Arc<StacksSync>,
    source: Arc<dyn StacksKeySource>,
    nonces: Arc<dyn LinkNonceRepository>,
    clock: Arc<dyn Clock>,
    /// Fetched from the Stacks server, and only ever the one the configured
    /// fingerprint names.
    stacks_key: OnceLock<PublicKey>,
    /// When the last check began or ended. Held while one runs, so that two
    /// never do.
    last_check: Mutex<Option<Instant>>,
    status: StdMutex<StacksStatus>,
}

/// [`NonceStore`] over the repository.
struct Nonces<'a>(&'a dyn LinkNonceRepository);

impl NonceStore for Nonces<'_> {
    type Error = DbErr;

    async fn insert(
        &self,
        peer: &Fingerprint,
        nonce: &str,
        keep_until: Timestamp,
    ) -> Result<bool, DbErr> {
        let keep_until = DateTime::from_timestamp_nanos(
            i64::try_from(keep_until.as_nanosecond())
                .map_err(|_| DbErr::Custom("a nonce's expiry is out of range".to_owned()))?,
        );
        self.0.spend(&peer.to_string(), nonce, keep_until).await
    }
}

impl StacksLink {
    /// Nothing is contacted until [`Self::run`] or a signed request.
    pub fn new(settings: StacksSettings, dependencies: StacksDependencies) -> Self {
        let StacksDependencies {
            source,
            peer,
            repositories,
            clock,
        } = dependencies;
        let StacksRepositories {
            nonces,
            links,
            sync,
            users,
            movies,
            shows,
            watch,
            sources,
        } = repositories;
        let accounts = Arc::new(StacksAccounts::new(
            settings.key.fingerprint(),
            settings.address.clone(),
            peer.clone(),
            links,
            users,
            clock.clone(),
        ));
        let sync = StacksSync::new(
            accounts.clone(),
            peer,
            sync,
            movies,
            shows,
            Positions::new(sources, watch),
            clock.clone(),
        );
        Self {
            settings,
            accounts,
            sync: Arc::new(sync),
            source,
            nonces,
            clock,
            stacks_key: OnceLock::new(),
            last_check: Mutex::new(None),
            status: StdMutex::default(),
        }
    }

    /// The link `config` describes, over HTTP, or `None` when it describes
    /// none.
    ///
    /// # Errors
    ///
    /// When the configuration cannot be used, or the HTTP client not built.
    pub fn from_config(
        config: &StacksConfig,
        repositories: StacksRepositories,
        clock: Arc<dyn Clock>,
    ) -> eyre::Result<Option<Arc<Self>>> {
        let Some(settings) = config.settings()? else {
            return Ok(None);
        };
        let client: Client<StacksServer> = Client::new(
            settings.key.clone(),
            settings.server_address.clone(),
            settings.fingerprint,
        )?;
        let dependencies = StacksDependencies {
            source: Arc::new(HttpStacksKeySource::new()?),
            peer: Arc::new(client),
            repositories,
            clock,
        };
        Ok(Some(Arc::new(Self::new(settings, dependencies))))
    }

    /// The links between users' accounts and accounts on the Stacks server.
    pub fn accounts(&self) -> &Arc<StacksAccounts> {
        &self.accounts
    }

    /// What linked users watched and where they stopped, kept the same on both servers.
    pub fn sync(&self) -> &Arc<StacksSync> {
        &self.sync
    }

    /// This server's own public key.
    pub fn public_key(&self) -> &PublicKey {
        self.settings.key.public_key()
    }

    /// The address users open Stacks at.
    pub fn address(&self) -> &PeerAddress {
        &self.settings.address
    }

    /// The address Beam calls it at.
    pub fn server_address(&self) -> &PeerAddress {
        &self.settings.server_address
    }

    /// The fingerprint its key has to have.
    pub fn stacks_fingerprint(&self) -> Fingerprint {
        self.settings.fingerprint
    }

    pub fn status(&self) -> StacksStatus {
        self.with_status(|status| status.clone())
    }

    fn with_status<T>(&self, f: impl FnOnce(&mut StacksStatus) -> T) -> T {
        f(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Check everything about a request but its body: that it is meant for
    /// this server, made just now, and signed by the Stacks server. Its key is
    /// fetched first when it is not known yet.
    ///
    /// # Errors
    ///
    /// Why the request is not accepted.
    pub async fn verify_head(
        &self,
        head: RequestHead<'_>,
        headers: &HeaderMap,
    ) -> Result<PendingRequest, Refusal> {
        self.head(head, headers).await.map_err(Refusal::noted)
    }

    async fn head(
        &self,
        head: RequestHead<'_>,
        headers: &HeaderMap,
    ) -> Result<PendingRequest, Refusal> {
        let verifier = Verifier::new(self.public_key().fingerprint());
        let mut is_stacks = false;
        let verified = verifier.verify_head(head, headers, self.now(), |fingerprint| {
            is_stacks = *fingerprint == self.settings.fingerprint;
            self.stacks_key.get().filter(|_| is_stacks)
        });
        match verified {
            Err(VerifyError::UnknownPeer) if is_stacks => {
                let key = self.fetched_key().await.ok_or(Refusal::KeyUnavailable)?;
                Ok(verifier.verify_head(head, headers, self.now(), |_| Some(key))?)
            }
            verified => Ok(verified?),
        }
    }

    /// Check the body of a request whose head passed, and spend its nonce.
    /// Only then is it the Stacks server's, and may be acted on.
    ///
    /// # Errors
    ///
    /// Why the request is not accepted.
    pub async fn accept(&self, pending: PendingRequest, body: &[u8]) -> Result<(), Refusal> {
        pending
            .verify_body(body, self.now(), &Nonces(self.nonces.as_ref()))
            .await
            .map_err(|error| Refusal::from(error).noted())?;
        let now = self.clock.now();
        self.with_status(|status| status.last_contact_at = Some(now));
        Ok(())
    }

    fn now(&self) -> Timestamp {
        timestamp(self.clock.now())
    }

    /// The Stacks server's key, asking for it unless that was just done.
    async fn fetched_key(&self) -> Option<&PublicKey> {
        let mut last = self.last_check.lock().await;
        let due = last.is_none_or(|at| {
            self.clock.monotonic().saturating_duration_since(at) >= CHECK_COOLDOWN
        });
        if self.stacks_key.get().is_none() && due {
            self.check(&mut last).await;
        }
        self.stacks_key.get()
    }

    /// Ask the Stacks server for its key, and record how that went.
    async fn check(&self, last: &mut Option<Instant>) {
        // Before asking, because a caller that disconnects drops this future
        // at the `await`; and after, because an answer can take longer than
        // the cooldown.
        *last = Some(self.clock.monotonic());
        let asked = self.clock.now();
        let Answer { date, key } = self.source.fetch(self.server_address()).await;
        let answered = self.clock.now();
        *last = Some(self.clock.monotonic());

        let accepted = key.and_then(|document| {
            document
                .accept(&self.settings.fingerprint)
                .map_err(CheckError::WrongKey)
        });
        let clock_difference = date.map(|theirs| clock_difference(theirs, asked, answered));
        let failure = match accepted {
            Ok(key) => {
                // A key that matched the fingerprint once is the same key.
                let _ = self.stacks_key.set(key);
                None
            }
            Err(error) => Some(error),
        };

        let before = self.with_status(|status| {
            let before = status.clone();
            status.reachable = Some(failure.is_none());
            status.checked_at = Some(answered);
            // An outage says nothing about the clock: what was last known of
            // it stays.
            status.clock_difference_secs = clock_difference.or(status.clock_difference_secs);
            match &failure {
                None => status.last_contact_at = Some(answered),
                Some(error) => status.last_failure = Some((answered, error.clone())),
            }
            before
        });
        // An outage is logged when it begins, changes and ends, not each
        // minute it lasts.
        let known = before.last_failure.map(|(_, error)| error);
        match failure {
            None if before.reachable == Some(false) => {
                tracing::info!("the Stacks server is back");
            }
            None => {}
            Some(error) if before.reachable == Some(false) && known.as_ref() == Some(&error) => {}
            Some(error) => tracing::warn!(reason = %error, "the Stacks server is not usable"),
        }
    }

    /// Check the Stacks server, and forget the nonces that have expired, now
    /// and every minute.
    pub async fn run(&self) {
        loop {
            self.check(&mut *self.last_check.lock().await).await;
            if let Err(error) = self.nonces.forget_expired(self.clock.now()).await {
                tracing::warn!(%error, "could not delete expired nonces");
            }
            self.clock.sleep(CHECK_INTERVAL).await;
        }
    }
}

/// What `beam-server generate-link-key` prints: a new secret link key, which
/// is kept nowhere else, and its fingerprint.
///
/// # Errors
///
/// When the system gives no randomness.
pub fn new_link_key() -> Result<String, KeyError> {
    let (key, secret) = SecretKey::generate()?;
    Ok(format!(
        "Secret, for BEAM_STACKS_LINK_KEY on this server. Keep it like a password:\n\n  {}\n\n\
         Fingerprint, for the administrator of the Stacks server:\n\n  {}\n",
        secret.expose(),
        key.fingerprint(),
    ))
}

/// How far ahead the clock that showed `theirs` is, in seconds. It was read
/// between `asked` and `answered` and shows whole seconds, so a difference
/// that either explains is none.
fn clock_difference(theirs: DateTime<Utc>, asked: DateTime<Utc>, answered: DateTime<Utc>) -> i64 {
    let (earliest, latest) = (asked.timestamp(), answered.timestamp());
    let theirs = theirs.timestamp();
    theirs - theirs.clamp(earliest, latest.max(earliest))
}

/// Test doubles. No crate depends on `beam-server`, so they are plain
/// `#[cfg(test)]`.
#[cfg(test)]
pub mod in_memory {
    use kynos::http::StatusCode;
    use stacks_link::wire::{
        ConfirmPairing, EndLink, LinkEvent, LinkEventBatch, LinkTitle, WatchState, WatchStateQuery,
        WatchStates,
    };
    use stacks_link::{ClientError, Token};
    use uuid::Uuid;

    use super::*;

    /// The calls Beam makes to a Stacks server, answered as it was last told
    /// to.
    #[derive(Debug, Default)]
    pub struct InMemoryStacksPeer(StdMutex<PeerState>);

    #[derive(Debug, Default)]
    struct PeerState {
        /// The status it answers everything with, when it is not up.
        failing: Option<StatusCode>,
        /// The link whose end it answers with a final error.
        refused: Option<Uuid>,
        /// The confirmations it gave out, by link and hash.
        confirmations: Vec<(Uuid, [u8; 32])>,
        /// The links it was told ended.
        ended: Vec<Uuid>,
        /// The events it took, in order, each with its link.
        events: Vec<(Uuid, LinkEvent)>,
        /// The event it answers with a final error, whatever comes with it.
        refused_event: Option<Uuid>,
        /// The title it refuses to be asked for, whatever comes with it.
        refused_title: Option<LinkTitle>,
        /// The link it says was ended, whatever it is asked of it.
        gone: Option<Uuid>,
        /// What it answers about titles, and the batches it was asked for.
        states: Vec<(LinkTitle, WatchState)>,
        asked: Vec<Vec<LinkTitle>>,
        calls: usize,
        /// How many more calls it answers, unless that has no end.
        calls_left: Option<usize>,
    }

    impl InMemoryStacksPeer {
        /// Answer everything with `status` from now on; `None` is to work.
        pub fn fail(&self, status: Option<StatusCode>) {
            let mut state = self.0.lock().unwrap();
            state.failing = status;
            state.calls_left = None;
        }

        /// Answer that many calls, and the later ones with `503`.
        pub fn fail_after(&self, calls: usize) {
            self.0.lock().unwrap().calls_left = Some(calls);
        }

        /// Answer the end of `link`, and of no other, with `400` from now on.
        pub fn refuse_end_of(&self, link: Option<Uuid>) {
            self.0.lock().unwrap().refused = link;
        }

        /// The confirmation a user who approved `link` leaves with.
        pub fn approved(&self, link: Uuid) -> Token {
            let confirmation = Token::generate().unwrap();
            let mut state = self.0.lock().unwrap();
            state.confirmations.push((link, confirmation.hash()));
            confirmation
        }

        /// How often it was called.
        pub fn calls(&self) -> usize {
            self.0.lock().unwrap().calls
        }

        pub fn ended(&self) -> Vec<Uuid> {
            self.0.lock().unwrap().ended.clone()
        }

        /// Answer that `link` was ended from now on.
        pub fn has_ended(&self, link: Uuid) {
            self.0.lock().unwrap().gone = Some(link);
        }

        /// Answer `400` to a batch with this event in it.
        pub fn refuse_event(&self, event: Uuid) {
            self.0.lock().unwrap().refused_event = Some(event);
        }

        /// Answer `422` when asked for titles with this one among them.
        pub fn refuse_title(&self, title: LinkTitle) {
            self.0.lock().unwrap().refused_title = Some(title);
        }

        /// Know this of `title` from now on. The index does not matter.
        pub fn holds(&self, title: LinkTitle, state: WatchState) {
            self.0.lock().unwrap().states.push((title, state));
        }

        /// The events that arrived on `link`, in order.
        pub fn events(&self, link: Uuid) -> Vec<LinkEvent> {
            let state = self.0.lock().unwrap();
            let of_link = state.events.iter().filter(|(held, _)| *held == link);
            of_link.map(|(_, event)| event.clone()).collect()
        }

        /// The batches of titles it was asked for.
        pub fn asked(&self) -> Vec<Vec<LinkTitle>> {
            self.0.lock().unwrap().asked.clone()
        }

        fn called(&self) -> Result<std::sync::MutexGuard<'_, PeerState>, ClientError> {
            let mut state = self.0.lock().unwrap();
            state.calls += 1;
            match state.calls_left.as_mut() {
                Some(0) => state.failing = Some(StatusCode::SERVICE_UNAVAILABLE),
                Some(left) => *left -= 1,
                None => {}
            }
            match state.failing {
                Some(status) => Err(ClientError::Status(status)),
                None => Ok(state),
            }
        }
    }

    #[async_trait::async_trait]
    impl StacksPeer for InMemoryStacksPeer {
        async fn confirm(&self, pairing: &ConfirmPairing) -> Result<(), ClientError> {
            let state = self.called()?;
            let given = (pairing.link, pairing.confirmation.hash());
            let known = state.confirmations.contains(&given);
            known.then_some(()).ok_or(ClientError::PairingRefused)
        }

        async fn end(&self, link: &EndLink) -> Result<(), ClientError> {
            let mut state = self.called()?;
            if state.refused == Some(link.link) {
                return Err(ClientError::Status(StatusCode::BAD_REQUEST));
            }
            state.ended.push(link.link);
            Ok(())
        }

        async fn deliver(&self, batch: &LinkEventBatch) -> Result<(), ClientError> {
            let mut state = self.called()?;
            if state.gone == Some(batch.link) {
                return Err(ClientError::LinkEnded);
            }
            let refused = state.refused_event;
            if batch.events.iter().any(|event| Some(event.id) == refused) {
                return Err(ClientError::Status(StatusCode::BAD_REQUEST));
            }
            let events = batch.events.iter().cloned();
            state.events.extend(events.map(|event| (batch.link, event)));
            Ok(())
        }

        async fn watch_states(&self, query: &WatchStateQuery) -> Result<WatchStates, ClientError> {
            let mut state = self.called()?;
            state.asked.push(query.titles.clone());
            let refused = state.refused_title.as_ref();
            if refused.is_some_and(|title| query.titles.contains(title)) {
                return Err(ClientError::Status(StatusCode::UNPROCESSABLE_ENTITY));
            }
            let held = |title: &LinkTitle| state.states.iter().find(|(held, _)| held == title);
            let known = (0..).zip(&query.titles).filter_map(|(index, title)| {
                let (_, state) = held(title)?;
                Some(WatchState {
                    index,
                    ..state.clone()
                })
            });
            Ok(WatchStates {
                states: known.collect(),
            })
        }
    }

    /// A Stacks server that answers as it was last told to.
    #[derive(Debug)]
    pub struct InMemoryStacksKeySource {
        answer: StdMutex<Answer>,
        asked: std::sync::atomic::AtomicUsize,
    }

    impl InMemoryStacksKeySource {
        pub fn new(answer: Answer) -> Self {
            Self {
                answer: StdMutex::new(answer),
                asked: Default::default(),
            }
        }

        /// One that shows `key`, without a clock.
        pub fn showing(key: &PublicKey) -> Self {
            Self::new(Answer {
                date: None,
                key: Ok(key.document()),
            })
        }

        pub fn answer(&self, answer: Answer) {
            *self.answer.lock().unwrap() = answer;
        }

        /// How often its key was asked for.
        pub fn asked(&self) -> usize {
            self.asked.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait::async_trait]
    impl StacksKeySource for InMemoryStacksKeySource {
        async fn fetch(&self, _server: &PeerAddress) -> Answer {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.answer.lock().unwrap().clone()
        }
    }
}

#[cfg(test)]
#[path = "stacks_link_tests.rs"]
mod tests;
