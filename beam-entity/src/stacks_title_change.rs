//! When a title of a linked user was last watched or unwatched (issue #726),
//! and when its resume position was last cleared (issue #727).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_title_changes")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub link_id: Uuid,
    /// Exactly one of `movie_id` and `episode_id` is set.
    pub movie_id: Option<Uuid>,
    pub episode_id: Option<Uuid>,
    /// At least one of `changed_at` and `cleared_at` is set.
    pub changed_at: Option<DateTimeWithTimeZone>,
    pub cleared_at: Option<DateTimeWithTimeZone>,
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
