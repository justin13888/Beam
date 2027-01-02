//! A title whose state both servers know, for one link (issue #726).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_asked_titles")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub link_id: Uuid,
    /// Exactly one of `movie_id` and `episode_id` is set.
    pub movie_id: Option<Uuid>,
    pub episode_id: Option<Uuid>,
    /// The external ids the title had. One with others is asked for again.
    pub named: String,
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
