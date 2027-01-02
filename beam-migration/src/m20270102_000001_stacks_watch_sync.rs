use sea_orm_migration::prelude::*;

/// What keeps a linked user's watched titles the same on Beam and on Stacks
/// (issue #726). All of it belongs to a link, and goes with it; what names a
/// title goes with the title.
///
/// - `stacks_outbox`: the changes Stacks has yet to hear of, sent in the order
///   of `seq`. Each is written with the change itself.
/// - `stacks_title_changes`: when a title was last watched or unwatched. It
///   outlives the `watch_state` row, so that an older play arriving late does
///   not undo an unwatching.
/// - `stacks_seen_events`: the events of Stacks that were dealt with.
/// - `stacks_asked_titles`: the titles whose state both servers know, with the
///   external ids they had then. One that is absent, or has other ids now, is
///   asked for.
///
/// `down()` drops the four tables.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "CREATE TABLE stacks_outbox (\
                 seq BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
                 id UUID NOT NULL UNIQUE DEFAULT gen_random_uuid(), \
                 link_id UUID NOT NULL REFERENCES stacks_links (id) ON DELETE CASCADE, \
                 movie_id UUID REFERENCES movies (id) ON DELETE CASCADE, \
                 episode_id UUID REFERENCES episodes (id) ON DELETE CASCADE, \
                 show_id UUID REFERENCES shows (id) ON DELETE CASCADE, \
                 at TIMESTAMPTZ NOT NULL, \
                 is_play BOOLEAN NOT NULL, \
                 watched_at TIMESTAMPTZ, \
                 by_hand BOOLEAN NOT NULL DEFAULT false, \
                 plays INTEGER CHECK (plays > 0), \
                 CONSTRAINT stacks_outbox_one_title CHECK (num_nonnulls(movie_id, episode_id) = 1), \
                 CONSTRAINT stacks_outbox_show_of_episode \
                     CHECK ((episode_id IS NULL) = (show_id IS NULL))\
             )",
            "CREATE INDEX idx_stacks_outbox_link_id ON stacks_outbox (link_id, seq)",
            "CREATE INDEX idx_stacks_outbox_movie_id ON stacks_outbox (movie_id)",
            "CREATE INDEX idx_stacks_outbox_episode_id ON stacks_outbox (episode_id)",
            "CREATE INDEX idx_stacks_outbox_show_id ON stacks_outbox (show_id)",
            "CREATE TABLE stacks_title_changes (\
                 id UUID PRIMARY KEY DEFAULT gen_random_uuid(), \
                 link_id UUID NOT NULL REFERENCES stacks_links (id) ON DELETE CASCADE, \
                 movie_id UUID REFERENCES movies (id) ON DELETE CASCADE, \
                 episode_id UUID REFERENCES episodes (id) ON DELETE CASCADE, \
                 changed_at TIMESTAMPTZ NOT NULL, \
                 CONSTRAINT stacks_title_changes_one_title \
                     CHECK (num_nonnulls(movie_id, episode_id) = 1), \
                 UNIQUE (link_id, movie_id), \
                 UNIQUE (link_id, episode_id)\
             )",
            "CREATE INDEX idx_stacks_title_changes_movie_id ON stacks_title_changes (movie_id)",
            "CREATE INDEX idx_stacks_title_changes_episode_id ON stacks_title_changes (episode_id)",
            "CREATE TABLE stacks_seen_events (\
                 link_id UUID NOT NULL REFERENCES stacks_links (id) ON DELETE CASCADE, \
                 event_id UUID NOT NULL, \
                 PRIMARY KEY (link_id, event_id)\
             )",
            "CREATE TABLE stacks_asked_titles (\
                 id UUID PRIMARY KEY DEFAULT gen_random_uuid(), \
                 link_id UUID NOT NULL REFERENCES stacks_links (id) ON DELETE CASCADE, \
                 movie_id UUID REFERENCES movies (id) ON DELETE CASCADE, \
                 episode_id UUID REFERENCES episodes (id) ON DELETE CASCADE, \
                 named TEXT NOT NULL, \
                 CONSTRAINT stacks_asked_titles_one_title \
                     CHECK (num_nonnulls(movie_id, episode_id) = 1), \
                 UNIQUE (link_id, movie_id), \
                 UNIQUE (link_id, episode_id)\
             )",
            "CREATE INDEX idx_stacks_asked_titles_movie_id ON stacks_asked_titles (movie_id)",
            "CREATE INDEX idx_stacks_asked_titles_episode_id ON stacks_asked_titles (episode_id)",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [
            "stacks_asked_titles",
            "stacks_seen_events",
            "stacks_title_changes",
            "stacks_outbox",
        ] {
            db.execute_unprepared(&format!("DROP TABLE {table}"))
                .await?;
        }
        Ok(())
    }
}
