//! The shared `UploadLimitsRepository` contract, run against real SQL: the
//! upsert on the one row, and the `CHECK`s taking every rate the domain does
//! (issue #691).

use std::sync::Arc;

use beam_domain::services::RealClock;
use beam_index::repositories::SqlUploadLimitsRepository;
use beam_test_support::postgres;

async fn setup() -> SqlUploadLimitsRepository {
    SqlUploadLimitsRepository::with_clock(postgres::connection().await, Arc::new(RealClock))
}

beam_domain::upload_limits_repository_contract!(setup);

/// The table refuses what the domain never stores: a rate out of bounds, and a
/// second row.
#[tokio::test]
async fn the_table_refuses_what_no_limit_holds() {
    use sea_orm::ConnectionTrait;

    let db = postgres::connection().await;
    for (values, constraint) in [
        ("1, 499, NULL", "upload_limits_server_kbps"),
        ("1, NULL, 100000001", "upload_limits_per_user_kbps"),
        ("2, NULL, NULL", "upload_limits_one_row"),
    ] {
        let insert = format!(
            "INSERT INTO upload_limits (id, server_kbps, per_user_kbps, updated_at) \
             VALUES ({values}, now())"
        );
        let refused = db.execute_unprepared(&insert).await.unwrap_err();
        assert!(refused.to_string().contains(constraint), "{refused}");
    }
}
