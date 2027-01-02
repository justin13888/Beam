use sea_orm_migration::prelude::*;

/// Resume positions of linked users, kept the same on Beam and on Stacks
/// (issue #727).
///
/// - `stacks_outbox` holds positions beside plays and unwatchings:
///   `is_progress`, where the title was stopped, and `not_before`, until when
///   it waits for a later one.
/// - `stacks_title_changes.cleared_at`: when a position was last cleared, so
///   that an older one arriving late stays away. A title can have one without
///   ever having been watched, so `changed_at` may be missing.
///
/// A link made before this exchanged no positions, and Beam dropped those
/// Stacks sent. So every title is asked for once more, which compares both
/// sides' positions: `stacks_asked_titles` is emptied.
///
/// `down()` drops the columns, and the rows only they give a meaning.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "ALTER TABLE stacks_outbox \
                 ADD COLUMN is_progress BOOLEAN NOT NULL DEFAULT false, \
                 ADD COLUMN position_ms BIGINT CHECK (position_ms > 0), \
                 ADD COLUMN duration_ms BIGINT CHECK (duration_ms > 0), \
                 ADD COLUMN file_id UUID REFERENCES files (id) ON DELETE SET NULL, \
                 ADD COLUMN not_before TIMESTAMPTZ, \
                 ADD CONSTRAINT stacks_outbox_one_kind CHECK (NOT (is_play AND is_progress)), \
                 ADD CONSTRAINT stacks_outbox_position_of_progress \
                     CHECK (is_progress OR num_nonnulls(position_ms, duration_ms, file_id) = 0), \
                 ADD CONSTRAINT stacks_outbox_progress_waits \
                     CHECK (is_progress = (not_before IS NOT NULL))",
            "CREATE INDEX idx_stacks_outbox_file_id ON stacks_outbox (file_id)",
            "ALTER TABLE stacks_title_changes \
                 ALTER COLUMN changed_at DROP NOT NULL, \
                 ADD COLUMN cleared_at TIMESTAMPTZ, \
                 ADD CONSTRAINT stacks_title_changes_a_change \
                     CHECK (num_nonnulls(changed_at, cleared_at) > 0)",
            "DELETE FROM stacks_asked_titles",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "DELETE FROM stacks_title_changes WHERE changed_at IS NULL",
            "ALTER TABLE stacks_title_changes \
                 DROP COLUMN cleared_at, \
                 ALTER COLUMN changed_at SET NOT NULL",
            "DELETE FROM stacks_outbox WHERE is_progress",
            "ALTER TABLE stacks_outbox \
                 DROP COLUMN is_progress, \
                 DROP COLUMN position_ms, \
                 DROP COLUMN duration_ms, \
                 DROP COLUMN file_id, \
                 DROP COLUMN not_before",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
