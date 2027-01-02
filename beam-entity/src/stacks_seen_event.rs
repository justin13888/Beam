//! An event of Stacks that was dealt with, so that it counts once (issue
//! #726).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_seen_events")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub link_id: Uuid,
    /// Chosen by Stacks, and unique within the link only.
    #[sea_orm(primary_key, auto_increment = false)]
    pub event_id: Uuid,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::stacks_link::Entity",
        from = "Column::LinkId",
        to = "super::stacks_link::Column::Id"
    )]
    Link,
}

impl ActiveModelBehavior for ActiveModel {}
