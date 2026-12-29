//! The upload budget: how fast files leave this server, shared between the
//! people they go to (issue #691).
//!
//! Off unless a limit is set. Then every piece of a stream or download to
//! somebody outside the networks the operator named waits here for its turn,
//! which [`scheduler`] decides. What is on its way is held to a new limit from
//! its next piece on, so a change needs no stream to restart.
//!
//! It counts the bytes of files alone: not the headers, the pages and the
//! artwork around them, nor what the network adds.
//!
//! In memory, like the streams it slows: Beam runs as one replica (ADR-0018).

mod scheduler;

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use beam_domain::repositories::UploadLimitsRepository;
use beam_domain::services::Clock;
use kynos::http::forwarded::Network;
use sea_orm::DbErr;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::config::{ConfigError, ServerConfig};
use crate::services::live::is_shared;
use crate::services::stream_registry::StreamKind;
use scheduler::Scheduler;

/// What the operator configures of the upload budget.
///
/// Nested in [`crate::config::ServerConfig`] as `upload`.
#[derive(Clone, Debug, Default, PartialEq, Eq, confique::Config)]
pub struct UploadConfig {
    /// The most every remote stream and download together may use, in kilobits
    /// per second. Unset, there is no limit. An administrator's own limits
    /// (`PUT /v1/admin/upload-limits`) replace this and the next.
    #[config(env = "BEAM_UPLOAD_LIMIT_KBPS")]
    pub limit_kbps: Option<u32>,

    /// The most one user's remote streams and downloads together may use.
    #[config(env = "BEAM_UPLOAD_LIMIT_PER_USER_KBPS")]
    pub limit_per_user_kbps: Option<u32>,

    /// Comma-separated CIDR networks that neither limit applies to: the home
    /// network. Empty, the default, exempts nobody.
    #[config(
        env = "BEAM_UPLOAD_EXEMPT_NETWORKS",
        parse_env = confique::env::parse::list_by_comma,
        default = []
    )]
    pub exempt_networks: Vec<String>,
}

impl UploadConfig {
    /// # Errors
    ///
    /// The variable that holds a rate Beam cannot keep.
    pub fn limits(&self) -> Result<UploadLimits, ConfigError> {
        let rate = |name: &str, kbps: Option<u32>| {
            kbps.map(UploadRate::from_kbps)
                .transpose()
                .map_err(|err| ConfigError::InvalidValue(name.to_owned(), err.to_string()))
        };
        Ok(UploadLimits {
            server: rate("BEAM_UPLOAD_LIMIT_KBPS", self.limit_kbps)?,
            per_user: rate("BEAM_UPLOAD_LIMIT_PER_USER_KBPS", self.limit_per_user_kbps)?,
        })
    }

    /// # Errors
    ///
    /// The first variable that does not hold what it should.
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        self.limits()?;
        self.exempt()?;
        Ok(())
    }

    /// # Errors
    ///
    /// The entry of `BEAM_UPLOAD_EXEMPT_NETWORKS` that is no network, or is one
    /// that is never exempt.
    pub fn exempt(&self) -> Result<Vec<Network>, ConfigError> {
        let refused = |reason: String| {
            ConfigError::InvalidValue("BEAM_UPLOAD_EXEMPT_NETWORKS".to_owned(), reason)
        };
        self.exempt_networks
            .iter()
            .map(|entry| entry.trim())
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                let network: Network = entry
                    .parse()
                    .map_err(|reason| refused(format!("{entry:?} is not a network: {reason}")))?;
                if is_tunnel_address(network.address()) {
                    return Err(refused(format!(
                        "{entry:?} is addresses a VPN or a provider's shared network hands out, \
                         which always count as remote"
                    )));
                }
                Ok(network)
            })
            .collect()
    }
}

/// Whether `address` is one Tailscale hands out, or a provider's shared address
/// (100.64.0.0/10, RFC 6598). Whoever has one may be anywhere.
fn is_tunnel_address(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => is_shared(v4),
        IpAddr::V6(v6) => v6.segments().starts_with(&[0xfd7a, 0x115c, 0xa1e0]),
    }
}

/// How a request says it got here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    /// Who it is from, as far as proxies are trusted.
    pub client: Option<IpAddr>,
    /// Every address its headers name, trusted or not. `None` is one that could
    /// not be read.
    pub claimed: Vec<Option<IpAddr>>,
    /// Whether a header only a tunnel service adds is on it.
    pub is_tunnelled: bool,
}

/// Which requests the limits leave alone.
#[derive(Debug, Default)]
pub struct Exemptions {
    /// The networks the operator named.
    pub networks: Vec<Network>,
    /// The proxies the operator trusts to say who a request is from.
    pub proxies: Vec<Network>,
}

impl Exemptions {
    /// Whether `origin` is certainly in a named network. Anything that makes it
    /// uncertain makes it remote: a tunnel's near end has a home address, and
    /// so has a proxy that does not say who it speaks for.
    pub fn covers(&self, origin: &Origin) -> bool {
        let Origin {
            client,
            claimed,
            is_tunnelled,
        } = origin;
        let is_home = |address: IpAddr| {
            !is_tunnel_address(address) && self.networks.iter().any(|net| net.contains(address))
        };
        let is_proxy = |address: IpAddr| self.proxies.iter().any(|net| net.contains(address));
        !is_tunnelled
            && client.is_some_and(|client| is_home(client) && !is_proxy(client))
            && claimed
                .iter()
                .all(|named| named.is_some_and(|address| is_home(address) || is_proxy(address)))
    }
}

#[derive(Debug)]
struct Waiting {
    scheduler: Scheduler,
    /// When the task that sends what waits next looks. `None` when none runs.
    next_look: Option<Instant>,
}

/// See the module documentation.
#[derive(Debug)]
pub struct UploadBudget {
    clock: Arc<dyn Clock>,
    /// The limits in force while no administrator set any.
    configured: UploadLimits,
    exemptions: Exemptions,
    /// Whether there is any limit: all an unlimited server asks, once a piece.
    is_limited: AtomicBool,
    waiting: Mutex<Waiting>,
    /// Rung when something may be sent sooner than `next_look`.
    look_sooner: Notify,
    /// Held while the stored limits change, so that the last change stored is
    /// the one in force.
    changing: tokio::sync::Mutex<()>,
}

impl UploadBudget {
    pub fn new(clock: Arc<dyn Clock>, configured: UploadLimits, exemptions: Exemptions) -> Self {
        let scheduler = Scheduler::new(configured, clock.monotonic());
        let budget = Self {
            clock,
            configured,
            exemptions,
            is_limited: AtomicBool::new(!configured.is_unlimited()),
            waiting: Mutex::new(Waiting {
                scheduler,
                next_look: None,
            }),
            look_sooner: Notify::new(),
            changing: tokio::sync::Mutex::new(()),
        };
        report_limits(configured);
        budget
    }

    /// The budget `config` asks for.
    ///
    /// # Panics
    ///
    /// Where `config` holds a value that loading it refuses.
    pub fn configured_by(config: &ServerConfig, clock: Arc<dyn Clock>) -> Self {
        const CHECKED: &str = "checked when the configuration loaded";
        let proxies = config.trusted_proxies.iter();
        Self::new(
            clock,
            config.upload.limits().expect(CHECKED),
            Exemptions {
                networks: config.upload.exempt().expect(CHECKED),
                proxies: proxies.map(|net| net.parse().expect(CHECKED)).collect(),
            },
        )
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The limits in force.
    pub fn limits(&self) -> UploadLimits {
        self.waiting().scheduler.limits()
    }

    /// Puts what `store` holds in force, or the configured limits when it holds
    /// none.
    ///
    /// # Errors
    ///
    /// The store's. The limits in force stay.
    pub async fn restore(&self, store: &dyn UploadLimitsRepository) -> Result<(), DbErr> {
        let _changing = self.changing.lock().await;
        let stored = store.find().await?;
        self.apply(stored.unwrap_or(self.configured));
        Ok(())
    }

    /// Stores `limits` and puts them in force; with `None`, forgets the stored
    /// ones and returns to the configured limits.
    ///
    /// # Errors
    ///
    /// The store's. The limits in force stay.
    pub async fn change(
        &self,
        store: &dyn UploadLimitsRepository,
        limits: Option<UploadLimits>,
    ) -> Result<(), DbErr> {
        let _changing = self.changing.lock().await;
        match limits {
            Some(limits) => store.replace(limits).await?,
            None => store.clear().await?,
        }
        self.apply(limits.unwrap_or(self.configured));
        Ok(())
    }

    fn apply(&self, limits: UploadLimits) {
        let now = self.clock.monotonic();
        let mut waiting = self.waiting();
        waiting.scheduler.set_limits(limits, now);
        self.is_limited
            .store(!limits.is_unlimited(), Ordering::Relaxed);
        waiting.scheduler.send(now);
        drop(waiting);
        self.look_sooner.notify_one();
        report_limits(limits);
    }

    /// The share of one response to `user_id`, asked for from `origin`.
    pub fn share(
        self: &Arc<Self>,
        user_id: Uuid,
        kind: StreamKind,
        origin: &Origin,
    ) -> UploadShare {
        UploadShare {
            budget: self.clone(),
            user_id,
            kind,
            is_exempt: self.exemptions.covers(origin),
        }
    }

    /// Sends what waits as the limits allow it, until nothing does.
    async fn send_waiting(self: Arc<Self>) {
        loop {
            let wait = {
                let now = self.clock.monotonic();
                let mut waiting = self.waiting();
                let wait = waiting.scheduler.send(now);
                waiting.next_look = wait.map(|wait| now + wait);
                wait
            };
            let Some(wait) = wait else {
                return;
            };
            tokio::select! {
                () = self.clock.sleep(wait) => {}
                () = self.look_sooner.notified() => {}
            }
        }
    }
}

fn report_limits(limits: UploadLimits) {
    let UploadLimits { server, per_user } = limits;
    for (scope, rate) in [("server", server), ("user", per_user)] {
        metrics::gauge!("beam_upload_limit_bytes_per_second", "scope" => scope)
            .set(rate.map_or(0.0, UploadRate::bytes_per_second));
    }
}

/// One response's claim on the budget.
#[derive(Debug)]
pub struct UploadShare {
    budget: Arc<UploadBudget>,
    user_id: Uuid,
    kind: StreamKind,
    is_exempt: bool,
}

impl UploadShare {
    /// Waits until `bytes` more may be sent. Answers how long that took, or
    /// `None` where no limit applies.
    pub async fn take(&self, bytes: u64) -> Option<Duration> {
        let budget = &self.budget;
        if self.is_exempt || !budget.is_limited.load(Ordering::Relaxed) {
            return None;
        }
        let asked = budget.clock.monotonic();
        let granted = {
            let mut waiting = budget.waiting();
            let granted = waiting
                .scheduler
                .enqueue(self.user_id, self.kind, bytes, asked);
            if let Some(wait) = waiting.scheduler.send(asked) {
                let look = asked + wait;
                match waiting.next_look {
                    None => {
                        waiting.next_look = Some(look);
                        tokio::spawn(budget.clone().send_waiting());
                    }
                    Some(next) if look < next => budget.look_sooner.notify_one(),
                    Some(_) => {}
                }
            }
            granted
        };
        // The scheduler drops a piece only once its receiver is gone, so this
        // ends by being told.
        let _ = granted.await;
        Some(budget.clock.monotonic().saturating_duration_since(asked))
    }
}

#[cfg(test)]
#[path = "bandwidth/tests.rs"]
mod tests;
