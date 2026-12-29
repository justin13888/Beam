use sea_orm_migration::prelude::*;

/// Drops `user_list_entries`: Beam no longer keeps a watchlist or favourites
/// (issue #723).
///
/// **Every saved list entry is deleted**, and nothing keeps a copy: no Beam
/// app ever read them. `collections` and `collection_movies`, which the same
/// earlier migration created, stay.
///
/// `down()` recreates the table empty, as
/// `m20261027_000001_watchlist_favourites_collections` created it, so that
/// migration's own `down()` still finds it.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE user_list_entries")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "CREATE TABLE user_list_entries (\
                 id UUID PRIMARY KEY, \
                 user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE, \
                 list TEXT NOT NULL \
                     CONSTRAINT user_list_entries_list CHECK (list IN ('watchlist', 'favourites')), \
                 movie_id UUID REFERENCES movies (id) ON DELETE CASCADE, \
                 show_id UUID REFERENCES shows (id) ON DELETE CASCADE, \
                 added_at TIMESTAMPTZ NOT NULL, \
                 CONSTRAINT user_list_entries_one_title CHECK ((movie_id IS NULL) <> (show_id IS NULL))\
             )",
            "CREATE UNIQUE INDEX idx_user_list_entries_user_movie \
             ON user_list_entries (user_id, list, movie_id)",
            "CREATE UNIQUE INDEX idx_user_list_entries_user_show \
             ON user_list_entries (user_id, list, show_id)",
            "CREATE INDEX idx_user_list_entries_page \
             ON user_list_entries (user_id, list, added_at DESC, id DESC)",
            "CREATE INDEX idx_user_list_entries_movie_id ON user_list_entries (movie_id)",
            "CREATE INDEX idx_user_list_entries_show_id ON user_list_entries (show_id)",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
