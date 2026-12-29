//! SQL implementation of [`TitleReportRepository`] (issue #753).

use std::num::NonZeroU32;
use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, Order, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set,
};
use uuid::Uuid;

use beam_domain::models::title_report::{
    NewTitleReport, TitleReport, TitleReportPosition, TitleReportReason,
};
use beam_domain::models::watch_state::TitleRef;
use beam_domain::repositories::TitleReportRepository;
use beam_domain::services::Clock;
use beam_entity::title_report::{self, Column};

/// SQL-based implementation of the TitleReportRepository trait.
#[derive(Debug, Clone)]
pub struct SqlTitleReportRepository {
    db: Arc<DatabaseConnection>,
    /// Source of `reported_at`.
    clock: Arc<dyn Clock>,
}

impl SqlTitleReportRepository {
    pub fn with_clock(db: Arc<DatabaseConnection>, clock: Arc<dyn Clock>) -> Self {
        Self { db, clock }
    }
}

/// The report a row holds. One the table's `CHECK`s should have refused is an
/// error.
fn report_of(row: title_report::Model) -> Result<TitleReport, DbErr> {
    let title_report::Model {
        id,
        user_id,
        movie_id,
        show_id,
        reason,
        note,
        reported_at,
    } = row;
    let title = match (movie_id, show_id) {
        (Some(movie_id), None) => TitleRef::Movie(movie_id),
        (None, Some(show_id)) => TitleRef::Show(show_id),
        _ => {
            return Err(DbErr::Custom(format!(
                "title_reports {id} is of no one title"
            )));
        }
    };
    let reason = TitleReportReason::ALL
        .into_iter()
        .find(|known| known.as_str() == reason)
        .ok_or_else(|| DbErr::Custom(format!("title_reports {id} gives reason {reason:?}")))?;
    Ok(TitleReport {
        id,
        user_id,
        title,
        reason,
        note,
        reported_at: reported_at.into(),
    })
}

#[async_trait]
impl TitleReportRepository for SqlTitleReportRepository {
    async fn file(&self, report: NewTitleReport) -> Result<(), DbErr> {
        let NewTitleReport {
            user_id,
            title,
            reason,
            note,
        } = report;
        let (movie_id, show_id, title_column) = match title {
            TitleRef::Movie(id) => (Some(id), None, Column::MovieId),
            TitleRef::Show(id) => (None, Some(id), Column::ShowId),
        };
        let row = title_report::ActiveModel {
            id: Set(Uuid::new_v4()),
            user_id: Set(user_id),
            movie_id: Set(movie_id),
            show_id: Set(show_id),
            reason: Set(reason.as_str().to_owned()),
            note: Set(note),
            reported_at: Set(self.clock.now().into()),
        };
        title_report::Entity::insert(row)
            .on_conflict(
                OnConflict::columns([Column::UserId, title_column, Column::Reason])
                    .update_columns([Column::Note, Column::ReportedAt])
                    .to_owned(),
            )
            .exec_without_returning(self.db.as_ref())
            .await?;
        Ok(())
    }

    async fn list(
        &self,
        after: Option<TitleReportPosition>,
        limit: NonZeroU32,
    ) -> Result<Vec<TitleReport>, DbErr> {
        let mut select = title_report::Entity::find();
        if let Some(TitleReportPosition { reported_at, id }) = after {
            let at: chrono::DateTime<chrono::FixedOffset> = reported_at.into();
            select = select.filter(
                Condition::any().add(Column::ReportedAt.lt(at)).add(
                    Condition::all()
                        .add(Column::ReportedAt.eq(at))
                        .add(Column::Id.lt(id)),
                ),
            );
        }
        select
            .order_by(Column::ReportedAt, Order::Desc)
            .order_by(Column::Id, Order::Desc)
            .limit(u64::from(limit.get()))
            .all(self.db.as_ref())
            .await?
            .into_iter()
            .map(report_of)
            .collect()
    }

    async fn count(&self) -> Result<u64, DbErr> {
        title_report::Entity::find().count(self.db.as_ref()).await
    }

    async fn close(&self, id: Uuid) -> Result<Option<TitleReport>, DbErr> {
        title_report::Entity::delete_by_id(id)
            .exec_with_returning(self.db.as_ref())
            .await?
            .map(report_of)
            .transpose()
    }
}
