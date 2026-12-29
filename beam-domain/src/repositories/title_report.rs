use std::num::NonZeroU32;

use async_trait::async_trait;
use sea_orm::DbErr;
use uuid::Uuid;

use crate::models::title_report::{NewTitleReport, TitleReport, TitleReportPosition};

/// The reports viewers filed of titles and no administrator has closed yet
/// (issue #753). A report goes with its user and with its title.
#[async_trait]
pub trait TitleReportRepository: Send + Sync + std::fmt::Debug {
    /// Files `report`. A user has one open report of a title for a reason:
    /// filing it again replaces its note and the time it was filed.
    async fn file(&self, report: NewTitleReport) -> Result<(), DbErr>;

    /// The open reports past `after`, last filed first.
    async fn list(
        &self,
        after: Option<TitleReportPosition>,
        limit: NonZeroU32,
    ) -> Result<Vec<TitleReport>, DbErr>;

    async fn count(&self) -> Result<u64, DbErr>;

    /// Closes the report, and answers what it said; `None` when there is no
    /// such open report.
    async fn close(&self, id: Uuid) -> Result<Option<TitleReport>, DbErr>;
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use std::cmp::Reverse;
    use std::sync::Arc;

    use parking_lot::RwLock;

    use super::*;
    use crate::services::Clock;

    #[derive(Debug)]
    pub struct InMemoryTitleReportRepository {
        reports: RwLock<Vec<TitleReport>>,
        clock: Arc<dyn Clock>,
    }

    impl InMemoryTitleReportRepository {
        pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
            Self {
                reports: RwLock::default(),
                clock,
            }
        }
    }

    #[async_trait]
    impl TitleReportRepository for InMemoryTitleReportRepository {
        async fn file(&self, report: NewTitleReport) -> Result<(), DbErr> {
            let NewTitleReport {
                user_id,
                title,
                reason,
                note,
            } = report;
            let reported_at = self.clock.now();
            let mut reports = self.reports.write();
            match reports
                .iter_mut()
                .find(|held| (held.user_id, held.title, held.reason) == (user_id, title, reason))
            {
                Some(held) => {
                    held.note = note;
                    held.reported_at = reported_at;
                }
                None => reports.push(TitleReport {
                    id: Uuid::new_v4(),
                    user_id,
                    title,
                    reason,
                    note,
                    reported_at,
                }),
            }
            Ok(())
        }

        async fn list(
            &self,
            after: Option<TitleReportPosition>,
            limit: NonZeroU32,
        ) -> Result<Vec<TitleReport>, DbErr> {
            let mut reports = self.reports.read().clone();
            reports.sort_by_key(|report| Reverse((report.reported_at, report.id)));
            Ok(reports
                .into_iter()
                .filter(|report| {
                    after.is_none_or(|after| {
                        (report.reported_at, report.id) < (after.reported_at, after.id)
                    })
                })
                .take(limit.get() as usize)
                .collect())
        }

        async fn count(&self) -> Result<u64, DbErr> {
            Ok(self.reports.read().len() as u64)
        }

        async fn close(&self, id: Uuid) -> Result<Option<TitleReport>, DbErr> {
            let mut reports = self.reports.write();
            let held = reports.iter().position(|report| report.id == id);
            Ok(held.map(|index| reports.remove(index)))
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    use std::sync::Arc;

    use uuid::Uuid as FixtureUuid;

    use super::in_memory::InMemoryTitleReportRepository;
    use crate::services::TestClock;

    struct Fixture {
        repo: InMemoryTitleReportRepository,
        clock: Arc<TestClock>,
    }

    #[async_trait::async_trait]
    impl crate::repositories::contract::fixture::TitleReportFixture for Fixture {
        fn repo(&self) -> &dyn TitleReportRepository {
            &self.repo
        }

        fn clock(&self) -> &TestClock {
            &self.clock
        }

        async fn new_user(&self) -> FixtureUuid {
            FixtureUuid::new_v4()
        }

        async fn new_movie(&self) -> FixtureUuid {
            FixtureUuid::new_v4()
        }

        async fn new_show(&self) -> FixtureUuid {
            FixtureUuid::new_v4()
        }
    }

    async fn setup() -> Fixture {
        let clock = Arc::new(TestClock::new());
        Fixture {
            repo: InMemoryTitleReportRepository::with_clock(clock.clone()),
            clock,
        }
    }

    crate::title_report_repository_contract!(setup);
}
