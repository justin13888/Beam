use sea_orm_migration::prelude::*;

/// Adds sign-in for an app through the system browser (issue #613, ADR-0024).
///
/// `pending_auths.app_challenge` marks a login an app began: the SHA-256
/// challenge of the verifier the app keeps. `NULL` is an ordinary browser
/// login, which is what every row already stored is.
///
/// `app_logins` holds what follows the identity provider's callback, one row at
/// a time per sign-in: first a ticket waiting for the user to confirm, then the
/// code the app exchanges. Keyed by the SHA-256 of whichever it is; neither is
/// ever stored itself. Rows are deleted when used, and ones past `expires_at`
/// are swept whenever another is written -- the index serves that sweep.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(PendingAuths::Table)
                    .add_column(ColumnDef::new(PendingAuths::AppChallenge).text())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(AppLogins::Table)
                    .col(
                        ColumnDef::new(AppLogins::SecretHash)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(AppLogins::Confirmed).boolean().not_null())
                    .col(ColumnDef::new(AppLogins::UserId).uuid().not_null())
                    .col(ColumnDef::new(AppLogins::AppChallenge).text().not_null())
                    .col(
                        ColumnDef::new(AppLogins::CreatedAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(AppLogins::ExpiresAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_app_logins_user_id")
                            .from(AppLogins::Table, AppLogins::UserId)
                            .to(Users::Table, Users::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("idx_app_logins_expires_at")
                    .table(AppLogins::Table)
                    .col(AppLogins::ExpiresAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(AppLogins::Table).to_owned())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(PendingAuths::Table)
                    .drop_column(PendingAuths::AppChallenge)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum PendingAuths {
    Table,
    AppChallenge,
}

#[derive(DeriveIden)]
enum AppLogins {
    Table,
    SecretHash,
    Confirmed,
    UserId,
    AppChallenge,
    CreatedAt,
    ExpiresAt,
}

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
}
