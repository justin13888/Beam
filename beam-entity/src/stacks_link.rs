//! A link between a user's account and an account on the connected Stacks
//! server, active or ended (issue #725).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_links")]
pub struct Model {
    /// Chosen by Stacks. Both servers name the link by it.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub user_id: Uuid,
    /// The Stacks account, as Stacks names it.
    pub account_id: String,
    pub account_name: String,
    /// `None` for a link that was ended before it was confirmed.
    pub linked_at: Option<DateTimeWithTimeZone>,
    /// Set when it was ended here. The row goes once Stacks was told.
    pub ended_at: Option<DateTimeWithTimeZone>,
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

impl ActiveModelBehavior for ActiveModel {}
