use super::*;

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use beam_domain::repositories::UploadLimitsRepository;
use beam_domain::services::RealClock;

use crate::repositories::SqlUploadLimitsRepository;

fn repository(db: &Arc<DatabaseConnection>) -> SqlUploadLimitsRepository {
    SqlUploadLimitsRepository::with_clock(db.clone(), Arc::new(RealClock))
}

/// A `NULL` is no limit; a number the table's checks should have refused is an
/// error, because reading it as no limit would lift one.
#[tokio::test]
async fn a_stored_row_reads_back_and_a_corrupt_one_is_an_error() {
    let stored = |server: Option<i32>, per_user: Option<i32>| {
        row([
            ("id", Value::from(1_i16)),
            ("server_kbps", Value::from(server)),
            ("per_user_kbps", Value::from(per_user)),
            (
                "updated_at",
                Value::from(chrono::DateTime::parse_from_rfc3339("2026-12-28T00:00:00Z").unwrap()),
            ),
        ])
    };
    let db = connection(
        MockDatabase::new(DbBackend::Postgres).append_query_results([
            vec![stored(Some(20_000), None)],
            vec![stored(Some(-1), None)],
            vec![stored(None, Some(0))],
        ]),
    );
    let repo = repository(&db);

    assert_eq!(
        repo.find().await.unwrap(),
        Some(UploadLimits {
            server: Some(UploadRate::from_kbps(20_000).unwrap()),
            per_user: None,
        })
    );
    assert!(repo.find().await.is_err(), "a negative server limit");
    assert!(repo.find().await.is_err(), "a zero user limit");
}

/// Every write names the one row, and a second save replaces the first whole.
#[tokio::test]
async fn a_replacement_upserts_every_column_of_the_one_row() {
    let db = connection(empty_mock());
    let repo = repository(&db);
    let _ = repo
        .replace(UploadLimits {
            server: None,
            per_user: Some(UploadRate::from_kbps(8_000).unwrap()),
        })
        .await;
    drop(repo);

    let sql = statements(db);
    assert_eq!(sql.len(), 1, "{sql:?}");
    assert_contains(&sql[0], r#"ON CONFLICT ("id") DO UPDATE SET"#);
    for column in ["server_kbps", "per_user_kbps", "updated_at"] {
        assert_contains(&sql[0], &format!(r#""{column}" = "excluded"."{column}""#));
    }
    assert_bound(&sql[0], "8000");
}
