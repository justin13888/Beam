//! The upload limits an administrator set (issue #691): one row, or none when
//! the server's configuration decides.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "upload_limits")]
pub struct Model {
    /// Always [`ONLY_ROW`], which a `CHECK` holds it to.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i16,
    /// Kilobits per second for the whole server; `NULL` is no limit.
    pub server_kbps: Option<i32>,
    /// Kilobits per second for each user; `NULL` is no limit.
    pub per_user_kbps: Option<i32>,
    pub updated_at: DateTimeWithTimeZone,
}

/// The id of the one row.
pub const ONLY_ROW: i16 = 1;

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
