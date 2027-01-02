use sea_orm_migration::prelude::*;

/// The nonces a linked server's signed requests have spent (issue #724).
///
/// The primary key is what refuses a replay: a second insert of one nonce
/// conflicts, also after a restart. A row is deleted once `keep_until` has
/// passed, when the request it came with is refused for its age instead.
///
/// `down()` drops the table.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TABLE link_nonces (\
                 fingerprint TEXT NOT NULL, \
                 nonce TEXT NOT NULL, \
                 keep_until TIMESTAMPTZ NOT NULL, \
                 PRIMARY KEY (fingerprint, nonce)\
             )",
        )
        .await?;
        db.execute_unprepared(
            "CREATE INDEX idx_link_nonces_keep_until ON link_nonces (keep_until)",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE link_nonces")
            .await?;
        Ok(())
    }
}
