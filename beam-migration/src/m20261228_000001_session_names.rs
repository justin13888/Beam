use sea_orm_migration::prelude::*;

/// Names sessions, and ties each to the identity provider's own (issue #692).
///
/// `sessions.name` is what the session list shows: a short description of the
/// client, or what its user renamed it to. A session stored before this has no
/// description to recover -- only a hash of its `User-Agent` was kept -- so it
/// is an unknown device.
///
/// `provider_session`, on both tables, is a hash of the issuer and the `sid`
/// its ID token named, which a back-channel logout is matched on. `app_logins`
/// carries it from the identity provider's callback to the session the app
/// collects. `NULL` where the provider named none, and on every row already
/// stored.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Sessions::Table)
                    .add_column(
                        ColumnDef::new(Sessions::Name)
                            .text()
                            .not_null()
                            .default("Unknown device"),
                    )
                    .add_column(ColumnDef::new(Sessions::ProviderSession).text())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_sessions_provider_session")
                    .table(Sessions::Table)
                    .col(Sessions::ProviderSession)
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(AppLogins::Table)
                    .add_column(ColumnDef::new(AppLogins::ProviderSession).text())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(AppLogins::Table)
                    .drop_column(AppLogins::ProviderSession)
                    .to_owned(),
            )
            .await?;
        // Dropping a column drops the index on it.
        manager
            .alter_table(
                Table::alter()
                    .table(Sessions::Table)
                    .drop_column(Sessions::ProviderSession)
                    .drop_column(Sessions::Name)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Sessions {
    Table,
    Name,
    ProviderSession,
}

#[derive(DeriveIden)]
enum AppLogins {
    Table,
    ProviderSession,
}
