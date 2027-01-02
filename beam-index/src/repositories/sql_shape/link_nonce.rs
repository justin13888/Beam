use super::*;

use beam_domain::repositories::LinkNonceRepository;

use crate::repositories::SqlLinkNonceRepository;

/// A nonce is spent by the insert alone, which conflicts on the nonce and the
/// server together, and what the database says it wrote is the answer.
#[tokio::test]
async fn a_nonce_is_spent_by_one_insert_that_may_conflict() {
    let wrote = |rows_affected| sea_orm::MockExecResult {
        last_insert_id: 0,
        rows_affected,
    };
    let db = connection(
        MockDatabase::new(DbBackend::Postgres).append_exec_results([wrote(1), wrote(0)]),
    );
    let repo = SqlLinkNonceRepository::new(db.clone());
    let until = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
    assert!(repo.spend("sha256:ab", "nonce", until).await.unwrap());
    assert!(!repo.spend("sha256:ab", "nonce", until).await.unwrap());
    drop(repo);

    let sql = statements(db);
    assert_eq!(sql.len(), 2, "{sql:?}");
    for statement in &sql {
        assert_contains(
            statement,
            r#"ON CONFLICT ("fingerprint", "nonce") DO NOTHING"#,
        );
        assert_bound(statement, "sha256:ab");
    }
}

/// A nonce whose time is now still refuses a replay.
#[tokio::test]
async fn only_nonces_past_their_time_are_deleted() {
    let db = connection(empty_mock());
    let repo = SqlLinkNonceRepository::new(db.clone());
    let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap();
    repo.forget_expired(now).await.unwrap();
    drop(repo);

    let sql = statements(db);
    assert_filters(&sql[0], "link_nonces", "keep_until", "< $1");
}
