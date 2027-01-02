//! A user's attempt to link a Stacks account, until it is confirmed or
//! expires (issue #725).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_pairings")]
pub struct Model {
    /// A user has one at most.
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: Uuid,
    /// The session that began, the only one that may complete it.
    pub session_id: Uuid,
    /// The SHA-256 of the code, in lower-case hex.
    #[sea_orm(unique)]
    pub code_hash: String,
    pub expires_at: DateTimeWithTimeZone,

    // All three are set once Stacks spent the code, or none is.
    /// The id Stacks chose for the link to be.
    #[sea_orm(unique)]
    pub link_id: Option<Uuid>,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
    #[sea_orm(
        belongs_to = "super::session::Entity",
        from = "Column::SessionId",
        to = "super::session::Column::Id"
    )]
    Session,
}

impl ActiveModelBehavior for ActiveModel {}
