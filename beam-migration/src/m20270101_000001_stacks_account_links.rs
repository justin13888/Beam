use sea_orm_migration::prelude::*;

/// Links between users' accounts and accounts on the connected Stacks server,
/// and the pairings that make them (issue #725).
///
/// `stacks_pairings` is one attempt per user. It goes with the session that
/// began it, which is the only one that may complete it. Its three link columns
/// are set together, when Stacks spends the code.
///
/// `stacks_links` holds a link from its confirmation on. Ending one sets
/// `ended_at` and keeps the row until Stacks was told, so the two partial
/// unique indexes -- one active link per user and per Stacks account -- leave
/// ended rows out.
///
/// `down()` drops both tables.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in [
            "CREATE TABLE stacks_pairings (\
                 user_id UUID PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE, \
                 session_id UUID NOT NULL REFERENCES sessions (id) ON DELETE CASCADE, \
                 code_hash TEXT NOT NULL UNIQUE, \
                 expires_at TIMESTAMPTZ NOT NULL, \
                 link_id UUID UNIQUE, \
                 account_id TEXT, \
                 account_name TEXT, \
                 CONSTRAINT stacks_pairings_redeemed_whole \
                     CHECK (num_nonnulls(link_id, account_id, account_name) IN (0, 3))\
             )",
            "CREATE INDEX idx_stacks_pairings_session_id ON stacks_pairings (session_id)",
            "CREATE TABLE stacks_links (\
                 id UUID PRIMARY KEY, \
                 user_id UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE, \
                 account_id TEXT NOT NULL, \
                 account_name TEXT NOT NULL, \
                 linked_at TIMESTAMPTZ, \
                 ended_at TIMESTAMPTZ, \
                 CONSTRAINT stacks_links_linked_or_ended \
                     CHECK (linked_at IS NOT NULL OR ended_at IS NOT NULL)\
             )",
            "CREATE INDEX idx_stacks_links_user_id ON stacks_links (user_id)",
            "CREATE UNIQUE INDEX idx_stacks_links_active_user \
             ON stacks_links (user_id) WHERE ended_at IS NULL",
            "CREATE UNIQUE INDEX idx_stacks_links_active_account \
             ON stacks_links (account_id) WHERE ended_at IS NULL",
        ] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for statement in ["DROP TABLE stacks_links", "DROP TABLE stacks_pairings"] {
            db.execute_unprepared(statement).await?;
        }
        Ok(())
    }
}
