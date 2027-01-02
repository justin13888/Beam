//! SQL implementation of [`StacksLinkRepository`] (issue #725).
//!
//! What ends or replaces a link is one transaction, which takes the user's
//! pairing before the user and their links, so that two of them never wait for
//! each other.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    QueryOrder, Set, TransactionTrait,
};
use uuid::Uuid;

use beam_domain::models::stacks_link::{
    NewStacksPairing, RedeemedPairing, StacksAccount, StacksAccountLink, StacksPairing,
};
use beam_domain::repositories::StacksLinkRepository;
use beam_entity::{stacks_link, stacks_pairing};

use super::is_unique_violation;
use super::watch_sync::{begin_link, lock_user};

/// SQL-based implementation of the StacksLinkRepository trait.
#[derive(Debug, Clone)]
pub struct SqlStacksLinkRepository {
    db: Arc<DatabaseConnection>,
}

impl SqlStacksLinkRepository {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }

    async fn pairing(&self, which: impl Into<Condition>) -> Result<Option<StacksPairing>, DbErr> {
        let row = stacks_pairing::Entity::find()
            .filter(which.into())
            .one(self.db.as_ref())
            .await?;
        Ok(row.map(pairing_of))
    }

    /// The link `which` names, unless it was ended.
    async fn active(
        &self,
        which: impl Into<Condition>,
    ) -> Result<Option<StacksAccountLink>, DbErr> {
        let row = stacks_link::Entity::find()
            .filter(stacks_link::Column::EndedAt.is_null())
            .filter(which.into())
            .one(self.db.as_ref())
            .await?;
        row.map(link_of).transpose()
    }
}

/// The pairing a row holds. Its `CHECK` has the link columns set together.
fn pairing_of(row: stacks_pairing::Model) -> StacksPairing {
    let stacks_pairing::Model {
        user_id,
        session_id,
        code_hash: _,
        expires_at,
        link_id,
        account_id,
        account_name,
    } = row;
    let redeemed = link_id
        .zip(account_id)
        .zip(account_name)
        .map(|((link, id), name)| RedeemedPairing {
            link,
            account: StacksAccount { id, name },
        });
    StacksPairing {
        user_id,
        session_id,
        expires_at: expires_at.into(),
        redeemed,
    }
}

/// The link an active row holds. One the table's `CHECK` should have refused
/// is an error.
fn link_of(row: stacks_link::Model) -> Result<StacksAccountLink, DbErr> {
    let stacks_link::Model {
        id,
        user_id,
        account_id,
        account_name,
        linked_at,
        ended_at: _,
    } = row;
    let linked_at =
        linked_at.ok_or_else(|| DbErr::Custom(format!("stacks_links {id} was never linked")))?;
    Ok(StacksAccountLink {
        id,
        user_id,
        account: StacksAccount {
            id: account_id,
            name: account_name,
        },
        linked_at: linked_at.into(),
    })
}

/// Deletes the user's pairing. The link it was redeemed for, if any, is kept
/// as ended.
async fn end_pairing<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    ended_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    let deleted = stacks_pairing::Entity::delete_by_id(user_id)
        .exec_with_returning(db)
        .await?;
    let Some(RedeemedPairing { link, account }) = deleted.and_then(|row| pairing_of(row).redeemed)
    else {
        return Ok(());
    };
    let ended = stacks_link::ActiveModel {
        id: Set(link),
        user_id: Set(user_id),
        account_id: Set(account.id),
        account_name: Set(account.name),
        linked_at: Set(None),
        ended_at: Set(Some(ended_at.into())),
    };
    stacks_link::Entity::insert(ended)
        .exec_without_returning(db)
        .await?;
    Ok(())
}

/// Ends the active links `which` names.
async fn end_links<C: ConnectionTrait>(
    db: &C,
    which: impl Into<Condition>,
    ended_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    let ended_at: DateTime<chrono::FixedOffset> = ended_at.into();
    stacks_link::Entity::update_many()
        .col_expr(stacks_link::Column::EndedAt, Expr::value(ended_at))
        .filter(stacks_link::Column::EndedAt.is_null())
        .filter(which.into())
        .exec(db)
        .await?;
    Ok(())
}

fn only(which: sea_orm::sea_query::SimpleExpr) -> Condition {
    Condition::all().add(which)
}

#[async_trait]
impl StacksLinkRepository for SqlStacksLinkRepository {
    async fn begin_pairing(
        &self,
        pairing: NewStacksPairing,
        now: DateTime<Utc>,
    ) -> Result<(), DbErr> {
        use stacks_pairing::Column;

        let NewStacksPairing {
            user_id,
            session_id,
            code_hash,
            expires_at,
        } = pairing;
        let txn = self.db.begin().await?;
        end_pairing(&txn, user_id, now).await?;
        let row = stacks_pairing::ActiveModel {
            user_id: Set(user_id),
            session_id: Set(session_id),
            code_hash: Set(code_hash),
            expires_at: Set(expires_at.into()),
            link_id: Set(None),
            account_id: Set(None),
            account_name: Set(None),
        };
        // Another of the user's sessions may have begun since the delete.
        stacks_pairing::Entity::insert(row)
            .on_conflict(
                OnConflict::column(Column::UserId)
                    .update_columns([
                        Column::SessionId,
                        Column::CodeHash,
                        Column::ExpiresAt,
                        Column::LinkId,
                        Column::AccountId,
                        Column::AccountName,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
        txn.commit().await
    }

    async fn pairing_by_code(&self, code_hash: &str) -> Result<Option<StacksPairing>, DbErr> {
        self.pairing(only(stacks_pairing::Column::CodeHash.eq(code_hash)))
            .await
    }

    async fn pairing_of_user(&self, user_id: Uuid) -> Result<Option<StacksPairing>, DbErr> {
        self.pairing(only(stacks_pairing::Column::UserId.eq(user_id)))
            .await
    }

    async fn pairing_by_link(&self, link: Uuid) -> Result<Option<StacksPairing>, DbErr> {
        self.pairing(only(stacks_pairing::Column::LinkId.eq(link)))
            .await
    }

    async fn redeem(
        &self,
        code_hash: &str,
        redeemed: RedeemedPairing,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Option<StacksPairing>, DbErr> {
        use stacks_pairing::Column;

        let RedeemedPairing { link, account } = redeemed;
        let now: DateTime<chrono::FixedOffset> = now.into();
        let taken = stacks_link::Entity::find_by_id(link)
            .one(self.db.as_ref())
            .await?;
        if taken.is_some() {
            return Ok(None);
        }
        let spendable = Condition::all()
            .add(Column::CodeHash.eq(code_hash))
            .add(Column::ExpiresAt.gt(now));
        // One statement, so that of two links at once one finds it unspent.
        let spent = stacks_pairing::Entity::update_many()
            .set(stacks_pairing::ActiveModel {
                expires_at: Set(expires_at.into()),
                link_id: Set(Some(link)),
                account_id: Set(Some(account.id)),
                account_name: Set(Some(account.name)),
                ..Default::default()
            })
            .filter(spendable.clone())
            .filter(Column::LinkId.is_null())
            .exec(self.db.as_ref())
            .await;
        match spent {
            Ok(_) => {}
            // Another pairing was redeemed for this link id.
            Err(error) if is_unique_violation(&error) => return Ok(None),
            Err(error) => return Err(error),
        }
        self.pairing(spendable.add(Column::LinkId.eq(link))).await
    }

    async fn activate(&self, link: Uuid, linked_at: DateTime<Utc>) -> Result<bool, DbErr> {
        use stacks_link::Column;

        let txn = self.db.begin().await?;
        let deleted = stacks_pairing::Entity::delete_many()
            .filter(stacks_pairing::Column::LinkId.eq(link))
            .exec_with_returning(&txn)
            .await?;
        let Some(pairing) = deleted.into_iter().next().map(pairing_of) else {
            return Ok(false);
        };
        let Some(RedeemedPairing { link, account }) = pairing.redeemed else {
            return Ok(false);
        };
        lock_user(&txn, pairing.user_id).await?;
        let replaced = Condition::any()
            .add(Column::UserId.eq(pairing.user_id))
            .add(Column::AccountId.eq(account.id.as_str()));
        end_links(&txn, replaced, linked_at).await?;
        let row = stacks_link::ActiveModel {
            id: Set(link),
            user_id: Set(pairing.user_id),
            account_id: Set(account.id),
            account_name: Set(account.name),
            linked_at: Set(Some(linked_at.into())),
            ended_at: Set(None),
        };
        stacks_link::Entity::insert(row)
            .exec_without_returning(&txn)
            .await?;
        begin_link(&txn, link, pairing.user_id).await?;
        txn.commit().await?;
        Ok(true)
    }

    async fn find(&self, link: Uuid) -> Result<Option<StacksAccountLink>, DbErr> {
        self.active(only(stacks_link::Column::Id.eq(link))).await
    }

    async fn find_by_user(&self, user_id: Uuid) -> Result<Option<StacksAccountLink>, DbErr> {
        self.active(only(stacks_link::Column::UserId.eq(user_id)))
            .await
    }

    async fn end_for_user(&self, user_id: Uuid, ended_at: DateTime<Utc>) -> Result<(), DbErr> {
        let txn = self.db.begin().await?;
        end_pairing(&txn, user_id, ended_at).await?;
        let links = only(stacks_link::Column::UserId.eq(user_id));
        end_links(&txn, links, ended_at).await?;
        txn.commit().await
    }

    async fn untold(&self) -> Result<Vec<Uuid>, DbErr> {
        use stacks_link::Column;

        let ended = stacks_link::Entity::find()
            .filter(Column::EndedAt.is_not_null())
            .order_by_asc(Column::EndedAt)
            .order_by_asc(Column::Id)
            .all(self.db.as_ref())
            .await?;
        Ok(ended.into_iter().map(|row| row.id).collect())
    }

    async fn forget(&self, link: Uuid) -> Result<bool, DbErr> {
        let txn = self.db.begin().await?;
        let pairings = stacks_pairing::Entity::delete_many()
            .filter(stacks_pairing::Column::LinkId.eq(link))
            .exec(&txn)
            .await?;
        let links = stacks_link::Entity::delete_by_id(link).exec(&txn).await?;
        txn.commit().await?;
        Ok(pairings.rows_affected + links.rows_affected > 0)
    }

    async fn forget_expired(&self, before: DateTime<Utc>) -> Result<u64, DbErr> {
        let before: DateTime<chrono::FixedOffset> = before.into();
        let deleted = stacks_pairing::Entity::delete_many()
            .filter(stacks_pairing::Column::ExpiresAt.lte(before))
            .exec(self.db.as_ref())
            .await?;
        Ok(deleted.rows_affected)
    }
}
