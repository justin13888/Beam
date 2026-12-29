use sea_orm_migration::prelude::*;

/// The upload limits an administrator set (issue #691).
///
/// One row at most, which `id`'s `CHECK` holds it to. No row means the
/// server's configuration decides; a `NULL` limit in the row means no limit.
/// The bounds are `beam_domain::models::upload_limits::UploadRate`'s.
///
/// `down()` drops the table.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE upload_limits (\
                     id SMALLINT PRIMARY KEY \
                         CONSTRAINT upload_limits_one_row CHECK (id = 1), \
                     server_kbps INTEGER \
                         CONSTRAINT upload_limits_server_kbps \
                         CHECK (server_kbps BETWEEN 500 AND 100000000), \
                     per_user_kbps INTEGER \
                         CONSTRAINT upload_limits_per_user_kbps \
                         CHECK (per_user_kbps BETWEEN 500 AND 100000000), \
                     updated_at TIMESTAMPTZ NOT NULL\
                 )",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE upload_limits")
            .await?;
        Ok(())
    }
}
