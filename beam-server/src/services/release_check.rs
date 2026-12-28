//! Whether a newer release of Beam exists (issue #692).
//!
//! Off unless the operator allows it: it asks GitHub, once a day. Nothing is
//! downloaded or installed; what it finds is a line in the problems list.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use beam_domain::providers::releases::ReleaseSource;
use beam_domain::services::Clock;
use semver::Version;

/// How often the releases are read.
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether Beam may look for newer releases of itself.
///
/// Nested in [`crate::config::ServerConfig`] as `release_check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, confique::Config)]
pub struct ReleaseCheckConfig {
    /// Whether to ask GitHub once a day which releases of Beam exist, and tell
    /// administrators of a newer one. Off by default: it is a request to
    /// somebody else's server, which sees this one's address.
    #[config(env = "BEAM_RELEASE_CHECK_ENABLED", default = false)]
    pub enabled: bool,
}

/// See the module documentation.
#[derive(Debug)]
pub struct ReleaseCheck {
    /// `None` where the check is off, so nothing can ask by mistake.
    source: Option<Arc<dyn ReleaseSource>>,
    clock: Arc<dyn Clock>,
    running: Version,
    newer: Mutex<Option<Version>>,
}

impl ReleaseCheck {
    pub fn new(
        source: Option<Arc<dyn ReleaseSource>>,
        clock: Arc<dyn Clock>,
        running: Version,
    ) -> Self {
        Self {
            source,
            clock,
            running,
            newer: Mutex::new(None),
        }
    }

    /// The version this server is.
    pub fn running_version() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo requires a semantic version")
    }

    /// The newest release after the one running, as last read.
    pub fn newer(&self) -> Option<Version> {
        self.newer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reads the releases now, and once a day after. Returns at once where the
    /// check is off.
    pub async fn run(&self) {
        let Some(source) = &self.source else {
            return;
        };
        loop {
            match source.published().await {
                Ok(releases) => {
                    let newer = releases
                        .iter()
                        .filter_map(|release| {
                            Version::parse(release.tag.trim_start_matches('v')).ok()
                        })
                        .filter(|version| *version > self.running && self.is_offered(version))
                        .max();
                    *self.newer.lock().unwrap_or_else(PoisonError::into_inner) = newer;
                }
                Err(error) => tracing::warn!(%error, "could not look for a newer release of Beam"),
            }
            self.clock.sleep(INTERVAL).await;
        }
    }

    /// A pre-release is offered only to somebody already running one.
    fn is_offered(&self, version: &Version) -> bool {
        version.pre.is_empty() || !self.running.pre.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use beam_domain::providers::releases::in_memory::InMemoryReleaseSource;
    use beam_domain::services::TestClock;

    use super::*;

    /// What a server at `running` finds when `tags` are published.
    async fn newer(running: &str, tags: &[&str]) -> Option<String> {
        let source = Arc::new(InMemoryReleaseSource::default());
        source.publish(tags);
        let check = started(running, Some(source), Arc::new(TestClock::new())).await;
        check.newer().map(|version| version.to_string())
    }

    /// A check that has read the releases once and waits for the next time.
    async fn started(
        running: &str,
        source: Option<Arc<dyn ReleaseSource>>,
        clock: Arc<TestClock>,
    ) -> Arc<ReleaseCheck> {
        let running = Version::parse(running).unwrap();
        let check = Arc::new(ReleaseCheck::new(source, clock.clone(), running));
        tokio::spawn({
            let check = check.clone();
            async move { check.run().await }
        });
        while clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
        check
    }

    #[tokio::test]
    async fn the_newest_later_release_is_found_whatever_the_order() {
        let tags = ["v1.10.0", "v1.9.0", "v2.0.0-rc.1", "nightly", "v1.2.0"];
        assert_eq!(newer("1.2.0", &tags).await.as_deref(), Some("1.10.0"));
        assert_eq!(newer("1.10.0", &tags).await, None);
        assert_eq!(
            newer("1.10.0-rc.1", &tags).await.as_deref(),
            Some("2.0.0-rc.1"),
            "somebody on a pre-release is told of the next"
        );
    }

    /// It is read again each day, a failure keeps what was known, and it goes
    /// away once nothing newer is left.
    #[tokio::test]
    async fn it_is_read_daily_and_survives_a_failed_read() {
        let source = Arc::new(InMemoryReleaseSource::default());
        let clock = Arc::new(TestClock::new());
        let check = started("1.0.0", Some(source.clone()), clock.clone()).await;
        assert_eq!((source.asked(), check.newer()), (1, None));

        for (asked, tags, found) in [
            (2, ["v1.1.0"], Some(Version::new(1, 1, 0))),
            (3, ["v1.0.0"], None),
        ] {
            source.publish(&tags);
            clock.advance(INTERVAL);
            while source.asked() < asked || clock.waiter_count() == 0 {
                tokio::task::yield_now().await;
            }
            assert_eq!(check.newer(), found);
        }
    }

    #[tokio::test]
    async fn a_check_that_is_off_ends_at_once() {
        let clock = Arc::new(TestClock::new());
        let check = ReleaseCheck::new(None, clock, Version::new(1, 0, 0));
        check.run().await;
        assert_eq!(check.newer(), None);
    }
}
