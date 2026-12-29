use sea_orm_migration::prelude::*;

/// Adds the `queued` value to `file_status`: a file a scan has found and not
/// yet indexed, listed so a library shows it at once (issue #751). Such a row
/// has no movie or episode, so the table's `files_check` allows both to be
/// NULL for it as for `unknown`.
///
/// The constraint compares the status as text: Postgres refuses to use an
/// enum value in the transaction that added it, and every pending migration
/// runs in one.
///
/// `down()` deletes the queued rows -- the next scan indexes their files --
/// and restores the constraint. The enum value stays: Postgres cannot drop
/// one.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "ALTER TYPE file_status ADD VALUE IF NOT EXISTS 'queued'",
            "ALTER TABLE files DROP CONSTRAINT files_check, \
             ADD CONSTRAINT files_check CHECK (\
                 (file_status::text IN ('unknown', 'queued') \
                  AND movie_entry_id IS NULL AND episode_id IS NULL) OR \
                 (movie_entry_id IS NOT NULL AND episode_id IS NULL) OR \
                 (movie_entry_id IS NULL AND episode_id IS NOT NULL))",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "DELETE FROM files WHERE file_status::text = 'queued'",
            "ALTER TABLE files DROP CONSTRAINT files_check, \
             ADD CONSTRAINT files_check CHECK (\
                 (file_status = 'unknown' AND movie_entry_id IS NULL AND episode_id IS NULL) OR \
                 (movie_entry_id IS NOT NULL AND episode_id IS NULL) OR \
                 (movie_entry_id IS NULL AND episode_id IS NOT NULL))",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
