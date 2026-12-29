use sea_orm_migration::prelude::*;

/// What viewers report wrong with a title, until an administrator closes it
/// (issue #753).
///
/// A row is one open report: closing deletes it. Exactly one of `movie_id` /
/// `show_id` is set (`title_reports_one_title`). A user has one report of a
/// title for a reason, which the two unique indexes hold -- a `NULL` never
/// conflicts, so each constrains only its own kind. `idx_title_reports_page`
/// serves the administrator's pages, last filed first; the per-title indexes
/// serve the cascades. Every foreign key cascades: a report goes with its user
/// and with its title.
///
/// The reasons are `beam_domain::models::title_report::TitleReportReason`'s,
/// and the note's length `REPORT_NOTE_MAX_CHARS`.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "CREATE TABLE title_reports (\
                 id UUID PRIMARY KEY, \
                 user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE, \
                 movie_id UUID REFERENCES movies (id) ON DELETE CASCADE, \
                 show_id UUID REFERENCES shows (id) ON DELETE CASCADE, \
                 reason TEXT NOT NULL \
                     CONSTRAINT title_reports_reason CHECK (reason IN (\
                         'wrong_title', 'wrong_details', 'playback_problem', \
                         'audio_or_subtitles', 'other')), \
                 note TEXT \
                     CONSTRAINT title_reports_note CHECK (char_length(note) <= 1000), \
                 reported_at TIMESTAMPTZ NOT NULL, \
                 CONSTRAINT title_reports_one_title CHECK ((movie_id IS NULL) <> (show_id IS NULL))\
             )",
            "CREATE UNIQUE INDEX idx_title_reports_user_movie \
             ON title_reports (user_id, movie_id, reason)",
            "CREATE UNIQUE INDEX idx_title_reports_user_show \
             ON title_reports (user_id, show_id, reason)",
            "CREATE INDEX idx_title_reports_page ON title_reports (reported_at DESC, id DESC)",
            "CREATE INDEX idx_title_reports_movie_id ON title_reports (movie_id)",
            "CREATE INDEX idx_title_reports_show_id ON title_reports (show_id)",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE title_reports")
            .await?;
        Ok(())
    }
}
