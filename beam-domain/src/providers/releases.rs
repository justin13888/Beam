//! Asking which releases of Beam exist (issue #692), behind a trait so what is
//! made of the answer is tested with no network. The reqwest-backed adapter
//! lives in beam-index.

use thiserror::Error;

/// One published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedRelease {
    /// Its git tag, such as `v1.2.0`.
    pub tag: String,
}

/// Why the releases could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ReleaseSourceError(pub String);

/// Lists Beam's published releases, in no particular order.
///
/// Implementations send nothing about this server: neither its version nor
/// anything that identifies it.
#[async_trait::async_trait]
pub trait ReleaseSource: Send + Sync + std::fmt::Debug {
    async fn published(&self) -> Result<Vec<PublishedRelease>, ReleaseSourceError>;
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use std::sync::Mutex;

    use super::*;

    /// Publishes whatever tags a test last gave it, or fails with none given.
    #[derive(Debug, Default)]
    pub struct InMemoryReleaseSource {
        tags: Mutex<Option<Vec<String>>>,
        asked: Mutex<usize>,
    }

    impl InMemoryReleaseSource {
        pub fn publish(&self, tags: &[&str]) {
            let tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
            *self.tags.lock().unwrap() = Some(tags);
        }

        /// How many times the releases were asked for.
        pub fn asked(&self) -> usize {
            *self.asked.lock().unwrap()
        }
    }

    #[async_trait::async_trait]
    impl ReleaseSource for InMemoryReleaseSource {
        async fn published(&self) -> Result<Vec<PublishedRelease>, ReleaseSourceError> {
            *self.asked.lock().unwrap() += 1;
            let tags = self.tags.lock().unwrap().clone();
            tags.map(|tags| {
                tags.into_iter()
                    .map(|tag| PublishedRelease { tag })
                    .collect()
            })
            .ok_or_else(|| ReleaseSourceError("nothing to ask".to_owned()))
        }
    }
}
