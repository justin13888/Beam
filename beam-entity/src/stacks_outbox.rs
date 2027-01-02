//! A change of a linked user that Stacks has yet to hear of (issue #726).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "stacks_outbox")]
pub struct Model {
    /// The order changes are sent in, given by the database.
    #[sea_orm(primary_key)]
    pub seq: i64,
    /// What Stacks knows the change by.
    #[sea_orm(unique)]
    pub id: Uuid,
    pub link_id: Uuid,
    /// Exactly one of `movie_id` and `episode_id` is set, and `show_id` with
    /// the latter.
    pub movie_id: Option<Uuid>,
    pub episode_id: Option<Uuid>,
    pub show_id: Option<Uuid>,
    pub at: DateTimeWithTimeZone,
    /// The title was watched. If neither this nor `is_progress` is set, it was
    /// unwatched.
    pub is_play: bool,
    pub watched_at: Option<DateTimeWithTimeZone>,
    pub by_hand: bool,
    /// Set for a whole history told at once: how often it was watched.
    pub plays: Option<i32>,
    /// The title's resume position was set or cleared (issue #727). One of
    /// these waits per title.
    pub is_progress: bool,
    /// Where it is, in the file it was measured in; `None` when it was
    /// cleared.
    pub position_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    /// Set to NULL when that file is purged.
    pub file_id: Option<Uuid>,
    /// When a position may be sent; set for one and nothing else.
    pub not_before: Option<DateTimeWithTimeZone>,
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
