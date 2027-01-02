//! SQL implementation of [`LinkNonceRepository`] (issue #724).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set};

use beam_domain::repositories::LinkNonceRepository;
use beam_entity::link_nonce::{self, Column};

/// SQL-based implementation of the LinkNonceRepository trait.
#[derive(Debug, Clone)]
pub struct SqlLinkNonceRepository {
    db: Arc<DatabaseConnection>,
}

impl SqlLinkNonceRepository {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl LinkNonceRepository for SqlLinkNonceRepository {
    async fn spend(
        &self,
        fingerprint: &str,
        nonce: &str,
        keep_until: DateTime<Utc>,
    ) -> Result<bool, DbErr> {
        let row = link_nonce::ActiveModel {
            fingerprint: Set(fingerprint.to_owned()),
            nonce: Set(nonce.to_owned()),
            keep_until: Set(keep_until.into()),
        };
        // One statement: a lookup before the insert would let two requests at
        // once both find the nonce unspent.
        let inserted = link_nonce::Entity::insert_many([row])
            .on_conflict(
                OnConflict::columns([Column::Fingerprint, Column::Nonce])
                    .do_nothing()
                    .to_owned(),
            )
            .exec_without_returning(self.db.as_ref())
            .await?;
        Ok(inserted == 1)
    }

    async fn forget_expired(&self, now: DateTime<Utc>) -> Result<u64, DbErr> {
        let deleted = link_nonce::Entity::delete_many()
            .filter(Column::KeepUntil.lt(now))
            .exec(self.db.as_ref())
            .await?;
        Ok(deleted.rows_affected)
    }
}
