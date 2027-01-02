use super::*;

use beam_domain::models::stacks_link::{RedeemedPairing, StacksAccount};
use beam_domain::repositories::StacksLinkRepository;

use crate::repositories::SqlStacksLinkRepository;

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap()
}

/// A code is spent by one update that finds it unspent and unexpired: a read
/// before it would let two links both find it so.
#[tokio::test]
async fn a_code_is_spent_by_one_guarded_update() {
    let db = connection(empty_mock());
    let repo = SqlStacksLinkRepository::new(db.clone());
    let redeemed = RedeemedPairing {
        link: Uuid::from_u128(7),
        account: StacksAccount {
            id: "ada".to_owned(),
            name: "Ada".to_owned(),
        },
    };
    let later = now() + chrono::Duration::minutes(10);
    repo.redeem("the hash", redeemed, now(), later)
        .await
        .unwrap();
    drop(repo);

    let sql = statements(db);
    let updates: Vec<_> = sql
        .iter()
        .filter(|statement| statement.sql.starts_with("UPDATE"))
        .collect();
    assert_eq!(updates.len(), 1, "{sql:?}");
    assert_filters(updates[0], "stacks_pairings", "code_hash", "= ");
    assert_filters(updates[0], "stacks_pairings", "expires_at", "> ");
    assert_filters(updates[0], "stacks_pairings", "link_id", "IS NULL");
    assert_bound(updates[0], "the hash");
}

/// An ended link is nobody's, whichever way it is looked for.
#[tokio::test]
async fn a_link_is_looked_for_among_those_not_ended() {
    let db = connection(empty_mock());
    let repo = SqlStacksLinkRepository::new(db.clone());
    repo.find(Uuid::from_u128(7)).await.unwrap();
    repo.find_by_user(Uuid::from_u128(8)).await.unwrap();
    repo.untold().await.unwrap();
    drop(repo);

    let sql = statements(db);
    for (statement, column) in sql.iter().zip(["id", "user_id"]) {
        assert_filters(statement, "stacks_links", "ended_at", "IS NULL");
        assert_filters(statement, "stacks_links", column, "= ");
    }
    assert_filters(&sql[2], "stacks_links", "ended_at", "IS NOT NULL");
    assert_contains(&sql[2], r#"ORDER BY "stacks_links"."ended_at" ASC"#);
}
