use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::*;
use uuid::Uuid;

use beam_domain::models::{AdminLog, CreateAdminLog};
use beam_domain::repositories::admin_log::{AdminLogFilter, AdminLogRepository};
use beam_domain::services::{Clock, RealClock};

#[derive(Debug)]
pub struct SqlAdminLogRepository {
    db: Arc<DatabaseConnection>,
    /// Source of `created_at`. Injected so the shared contract orders entries
    /// by advancing a `TestClock` instead of sleeping.
    clock: Arc<dyn Clock>,
}

impl SqlAdminLogRepository {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self::with_clock(db, Arc::new(RealClock))
    }

    pub fn with_clock(db: Arc<DatabaseConnection>, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }
}

#[async_trait]
impl AdminLogRepository for SqlAdminLogRepository {
    async fn create(&self, entry: CreateAdminLog) -> Result<AdminLog, DbErr> {
        use beam_entity::admin_log;
        use sea_orm::ActiveValue::Set;

        let model = admin_log::ActiveModel {
            id: Set(Uuid::new_v4()),
            level: Set(entry.level.into()),
            category: Set(entry.category.into()),
            message: Set(entry.message),
            details: Set(entry.details),
            created_at: Set(self.clock.now().into()),
        };

        let result = admin_log::Entity::insert(model)
            .exec_with_returning(self.db.as_ref())
            .await?;

        Ok(AdminLog::from(result))
    }

    async fn list_matching(
        &self,
        filter: &AdminLogFilter,
        limit: u64,
        offset: u64,
    ) -> Result<Vec<AdminLog>, DbErr> {
        use beam_entity::admin_log;

        let models = admin_log::Entity::find()
            .filter(condition(filter))
            .order_by_desc(admin_log::Column::CreatedAt)
            .limit(limit)
            .offset(offset)
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(AdminLog::from).collect())
    }

    async fn count_matching(&self, filter: &AdminLogFilter) -> Result<u64, DbErr> {
        beam_entity::admin_log::Entity::find()
            .filter(condition(filter))
            .count(self.db.as_ref())
            .await
    }
}

/// The rows `filter` selects; every row when it sets nothing.
fn condition(filter: &AdminLogFilter) -> Condition {
    use beam_entity::admin_log::{AdminLogCategory, AdminLogLevel, Column};

    let AdminLogFilter { level, category } = filter;
    Condition::all()
        .add_option(
            level
                .clone()
                .map(|level| Column::Level.eq(AdminLogLevel::from(level))),
        )
        .add_option(
            category
                .clone()
                .map(|category| Column::Category.eq(AdminLogCategory::from(category))),
        )
}
