//! SQL implementation of [`UploadLimitsRepository`] (issue #691).

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::sea_query::OnConflict;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait, Set};

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use beam_domain::repositories::UploadLimitsRepository;
use beam_domain::services::Clock;
use beam_entity::upload_limits::{self, ONLY_ROW};

/// SQL-based implementation of the UploadLimitsRepository trait.
#[derive(Debug, Clone)]
pub struct SqlUploadLimitsRepository {
    db: Arc<DatabaseConnection>,
    /// Source of `updated_at`.
    clock: Arc<dyn Clock>,
}

impl SqlUploadLimitsRepository {
    pub fn with_clock(db: Arc<DatabaseConnection>, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }
}

/// A stored limit. One the table's `CHECK` should have refused is an error,
/// never read as no limit.
fn rate_of(column: &str, stored: Option<i32>) -> Result<Option<UploadRate>, DbErr> {
    stored
        .map(|kbps| {
            u32::try_from(kbps)
                .ok()
                .and_then(|kbps| UploadRate::from_kbps(kbps).ok())
                .ok_or_else(|| DbErr::Custom(format!("upload_limits.{column} holds {kbps}")))
        })
        .transpose()
}

fn stored(rate: Option<UploadRate>) -> Result<Option<i32>, DbErr> {
    rate.map(|rate| i32::try_from(rate.kbps()))
        .transpose()
        .map_err(|err| DbErr::Custom(err.to_string()))
}

#[async_trait]
impl UploadLimitsRepository for SqlUploadLimitsRepository {
    async fn find(&self) -> Result<Option<UploadLimits>, DbErr> {
        let row = upload_limits::Entity::find_by_id(ONLY_ROW)
            .one(self.db.as_ref())
            .await?;
        let Some(upload_limits::Model {
            id: _,
            server_kbps,
            per_user_kbps,
            updated_at: _,
        }) = row
        else {
            return Ok(None);
        };
        Ok(Some(UploadLimits {
            server: rate_of("server_kbps", server_kbps)?,
            per_user: rate_of("per_user_kbps", per_user_kbps)?,
        }))
    }

    async fn replace(&self, limits: UploadLimits) -> Result<(), DbErr> {
        use upload_limits::Column;

        let UploadLimits { server, per_user } = limits;
        let row = upload_limits::ActiveModel {
            id: Set(ONLY_ROW),
            server_kbps: Set(stored(server)?),
            per_user_kbps: Set(stored(per_user)?),
            updated_at: Set(self.clock.now().into()),
        };
        upload_limits::Entity::insert(row)
            .on_conflict(
                OnConflict::column(Column::Id)
                    .update_columns([Column::ServerKbps, Column::PerUserKbps, Column::UpdatedAt])
                    .to_owned(),
            )
            .exec_without_returning(self.db.as_ref())
            .await?;
        Ok(())
    }

    async fn clear(&self) -> Result<(), DbErr> {
        upload_limits::Entity::delete_by_id(ONLY_ROW)
            .exec(self.db.as_ref())
            .await?;
        Ok(())
    }
}
