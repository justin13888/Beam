use sea_orm_migration::prelude::*;

/// What the audio and subtitle language filters read (issue #752).
///
/// Each index is ordered by language within what the filter looks through, so
/// the distinct tags can be stepped through without reading every track, and
/// the files of a rare language are found without walking every title:
///
/// * `idx_media_streams_type_language` -- `(stream_type, language, file_id)`,
///   for audio and embedded subtitle tracks.
/// * `idx_sidecar_subtitles_language` -- `(language, file_id)`, for subtitle
///   files beside a video.
///
/// `down()` drops both.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared(
            "CREATE INDEX idx_media_streams_type_language \
             ON media_streams (stream_type, language, file_id)",
        )
        .await?;
        db.execute_unprepared(
            "CREATE INDEX idx_sidecar_subtitles_language \
             ON sidecar_subtitles (language, file_id)",
        )
        .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();

        db.execute_unprepared("DROP INDEX idx_sidecar_subtitles_language")
            .await?;
        db.execute_unprepared("DROP INDEX idx_media_streams_type_language")
            .await?;

        Ok(())
    }
}
