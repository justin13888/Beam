use sea_orm::entity::prelude::*;

/// A sign-in for an app that the identity provider has vouched for and the app
/// has not collected yet (ADR-0024).
///
/// Two rows in turn per sign-in: a ticket held by the confirmation page
/// (`confirmed = false`), and once the user confirms, the code sent to the app
/// (`confirmed = true`). Keyed by the SHA-256 of the ticket or the code, so a
/// read of this table yields neither.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "app_logins")]
pub struct Model {
    /// Lower-case hex SHA-256 of the ticket or the code.
    #[sea_orm(primary_key, auto_increment = false)]
    pub secret_hash: String,
    /// Whether the user has confirmed: a code rather than a ticket. The two are
    /// never interchangeable.
    pub confirmed: bool,
    /// Whom the identity provider vouched for.
    pub user_id: Uuid,
    /// The challenge of the verifier the app must present with the code.
    pub app_challenge: String,
    /// The provider's own session, as `sessions.provider_session` keeps it.
    pub provider_session: Option<String>,
    pub created_at: DateTimeWithTimeZone,
    pub expires_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::User.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
