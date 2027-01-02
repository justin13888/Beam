use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::DbErr;

/// The nonces linked servers' signed requests have spent (issue #724).
///
/// Durable, because a request could otherwise be replayed across a restart.
#[async_trait]
pub trait LinkNonceRepository: Send + Sync + std::fmt::Debug {
    /// Records that the server with key `fingerprint` used `nonce`, and says
    /// whether that was the first time. Atomic: of two calls at once with the
    /// same pair, one is told `true`.
    async fn spend(
        &self,
        fingerprint: &str,
        nonce: &str,
        keep_until: DateTime<Utc>,
    ) -> Result<bool, DbErr>;

    /// Deletes every nonce whose `keep_until` is before `now`, and returns how
    /// many there were.
    async fn forget_expired(&self, now: DateTime<Utc>) -> Result<u64, DbErr>;
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use std::collections::HashMap;

    use super::*;
    use parking_lot::Mutex;

    #[derive(Debug, Default)]
    pub struct InMemoryLinkNonceRepository(Mutex<HashMap<(String, String), DateTime<Utc>>>);

    #[async_trait]
    impl LinkNonceRepository for InMemoryLinkNonceRepository {
        async fn spend(
            &self,
            fingerprint: &str,
            nonce: &str,
            keep_until: DateTime<Utc>,
        ) -> Result<bool, DbErr> {
            use std::collections::hash_map::Entry;

            let key = (fingerprint.to_owned(), nonce.to_owned());
            Ok(match self.0.lock().entry(key) {
                Entry::Occupied(_) => false,
                Entry::Vacant(free) => {
                    free.insert(keep_until);
                    true
                }
            })
        }

        async fn forget_expired(&self, now: DateTime<Utc>) -> Result<u64, DbErr> {
            let mut spent = self.0.lock();
            let before = spent.len();
            spent.retain(|_, keep_until| *keep_until >= now);
            Ok((before - spent.len()) as u64)
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    async fn setup() -> super::in_memory::InMemoryLinkNonceRepository {
        super::in_memory::InMemoryLinkNonceRepository::default()
    }

    crate::link_nonce_repository_contract!(setup);
}
