use async_trait::async_trait;
use sea_orm::DbErr;

use crate::models::admin_log::{AdminLog, AdminLogCategory, AdminLogLevel, CreateAdminLog};

/// Which log entries to read: those that match every field set. The default
/// sets none, and so selects the whole log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AdminLogFilter {
    /// Only entries of exactly this level.
    pub level: Option<AdminLogLevel>,
    /// Only entries of this category.
    pub category: Option<AdminLogCategory>,
}

/// The administrator-facing event log: append-only, read newest first.
///
/// Every method returns the store's own failure as `Err(DbErr)`.
#[async_trait]
pub trait AdminLogRepository: Send + Sync + std::fmt::Debug {
    /// Appends `entry` and returns it as stored: a fresh id, stamped from
    /// the store's clock.
    async fn create(&self, entry: CreateAdminLog) -> Result<AdminLog, DbErr>;
    /// At most `limit` of the entries `filter` selects, newest first, after
    /// skipping the `offset` newest of them; empty once `offset` passes the
    /// last.
    async fn list_matching(
        &self,
        filter: &AdminLogFilter,
        limit: u64,
        offset: u64,
    ) -> Result<Vec<AdminLog>, DbErr>;
    /// How many entries `filter` selects, across all pages.
    async fn count_matching(&self, filter: &AdminLogFilter) -> Result<u64, DbErr>;

    /// [`list_matching`](Self::list_matching) over the whole log.
    async fn list(&self, limit: u64, offset: u64) -> Result<Vec<AdminLog>, DbErr> {
        self.list_matching(&AdminLogFilter::default(), limit, offset)
            .await
    }
    /// [`list_matching`](Self::list_matching) over a single category -- e.g.
    /// `LibraryScan` for the admin status endpoint's recent scan history
    /// (issue #85).
    async fn list_by_category(
        &self,
        category: AdminLogCategory,
        limit: u64,
        offset: u64,
    ) -> Result<Vec<AdminLog>, DbErr> {
        let filter = AdminLogFilter {
            level: None,
            category: Some(category),
        };
        self.list_matching(&filter, limit, offset).await
    }
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use super::*;
    use crate::services::{Clock, RealClock};
    use parking_lot::RwLock;
    use std::sync::Arc;
    use uuid::Uuid;

    #[derive(Debug)]
    pub struct InMemoryAdminLogRepository {
        logs: Arc<RwLock<Vec<AdminLog>>>,
        /// Source of `created_at`, as the SQL implementation's is.
        clock: Arc<dyn Clock>,
    }

    impl Default for InMemoryAdminLogRepository {
        fn default() -> Self {
            Self::with_clock(Arc::new(RealClock))
        }
    }

    impl InMemoryAdminLogRepository {
        /// A repository stamping `created_at` from `clock`.
        #[must_use]
        pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
            Self {
                logs: Arc::default(),
                clock,
            }
        }
    }

    fn selects(filter: &AdminLogFilter, log: &AdminLog) -> bool {
        let AdminLogFilter { level, category } = filter;
        level.as_ref().is_none_or(|level| *level == log.level)
            && category
                .as_ref()
                .is_none_or(|category| *category == log.category)
    }

    #[async_trait]
    impl AdminLogRepository for InMemoryAdminLogRepository {
        async fn create(&self, entry: CreateAdminLog) -> Result<AdminLog, DbErr> {
            let log = AdminLog {
                id: Uuid::new_v4(),
                level: entry.level,
                category: entry.category,
                message: entry.message,
                details: entry.details,
                created_at: self.clock.now(),
            };
            self.logs.write().push(log.clone());
            Ok(log)
        }

        async fn list_matching(
            &self,
            filter: &AdminLogFilter,
            limit: u64,
            offset: u64,
        ) -> Result<Vec<AdminLog>, DbErr> {
            let logs = self.logs.read();
            let mut matching: Vec<AdminLog> = logs
                .iter()
                .filter(|log| selects(filter, log))
                .cloned()
                .collect();
            matching.sort_by_key(|entry| std::cmp::Reverse(entry.created_at));
            Ok(matching
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .collect())
        }

        async fn count_matching(&self, filter: &AdminLogFilter) -> Result<u64, DbErr> {
            let logs = self.logs.read();
            Ok(logs.iter().filter(|log| selects(filter, log)).count() as u64)
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    use std::sync::Arc;

    use super::AdminLogRepository;
    use super::in_memory::InMemoryAdminLogRepository;
    use crate::services::TestClock;

    struct InMemoryFixture {
        repo: InMemoryAdminLogRepository,
        clock: Arc<TestClock>,
    }

    impl AdminLogFixture for InMemoryFixture {
        fn repo(&self) -> &dyn AdminLogRepository {
            &self.repo
        }

        fn clock(&self) -> &TestClock {
            &self.clock
        }
    }

    async fn setup() -> InMemoryFixture {
        let clock = Arc::new(TestClock::starting_at(
            chrono::DateTime::from_timestamp(1_900_000_000, 0).unwrap(),
        ));
        InMemoryFixture {
            repo: InMemoryAdminLogRepository::with_clock(clock.clone()),
            clock,
        }
    }

    crate::admin_log_repository_contract!(setup);
}
