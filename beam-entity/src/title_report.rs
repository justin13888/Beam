//! What viewers reported wrong with a title and no administrator has closed
//! (issue #753).

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "title_reports")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub user_id: Uuid,

    // Polymorphic: exactly ONE must be set (movie XOR show)
    pub movie_id: Option<Uuid>,
    pub show_id: Option<Uuid>,

    /// `"wrong_title"`, `"playback_problem"`, ... -- held to the known names
    /// by a `CHECK`.
    pub reason: String,
    pub note: Option<String>,
    pub reported_at: DateTimeWithTimeZone,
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
        belongs_to = "super::movie::Entity",
        from = "Column::MovieId",
        to = "super::movie::Column::Id"
    )]
    Movie,
    #[sea_orm(
        belongs_to = "super::show::Entity",
        from = "Column::ShowId",
        to = "super::show::Column::Id"
    )]
    Show,
}

impl ActiveModelBehavior for ActiveModel {}
