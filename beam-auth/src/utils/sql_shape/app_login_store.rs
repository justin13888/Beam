//! `SqlAppLoginStore`'s statements: what is written, what is never written,
//! and that a secret is used in one round trip.

use super::*;
use crate::utils::app_login_store::{
    AppChallenge, AppLogin, AppLoginStore, SqlAppLoginStore, Stage,
};
use crate::utils::opaque_token::hash;

const SECRET: &str = "the-secret-itself";

fn login() -> AppLogin {
    AppLogin {
        user_id: Uuid::from_u128(7),
        challenge: AppChallenge::of("a-verifier"),
        provider_session: Some("a-provider-session".to_owned()),
    }
}

/// The instant `clock()` is fixed at.
fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(1_700_000_000, 0).expect("valid instant")
}

#[tokio::test]
async fn storing_a_sign_in_sweeps_then_writes_the_hash_and_the_deadline() {
    let db = connection(empty_mock());
    let store = SqlAppLoginStore::with_clock(db.clone(), clock());
    let _ = store.create(Stage::Code, SECRET, &login(), 60).await;
    drop(store);

    let sql = statements(db);
    assert_contains(&sql[0], r#"DELETE FROM "app_logins""#);
    assert_filters(&sql[0], "app_logins", "expires_at", "<=");
    // Bound as UTC here, and with an offset where a row is written.
    assert_bound(&sql[0], &now().format("%Y-%m-%dT%H:%M:%S").to_string());
    assert_contains(&sql[1], r#"INSERT INTO "app_logins""#);
    assert_bound(&sql[1], &hash(SECRET));
    assert_not_bound(&sql[1], SECRET);
    assert_bound(
        &sql[1],
        &bound_instant(now() + chrono::Duration::seconds(60)),
    );
}

#[tokio::test]
async fn using_a_secret_is_one_delete_of_its_own_stage() {
    for (stage, confirmed) in [
        (Stage::Ticket, "Bool(Some(false))"),
        (Stage::Code, "Bool(Some(true))"),
    ] {
        let db = connection(empty_mock());
        let store = SqlAppLoginStore::with_clock(db.clone(), clock());
        let _ = store.consume(stage, SECRET).await;
        drop(store);

        let sql = statements(db);
        assert_eq!(sql.len(), 1, "exactly one round trip: {sql:?}");
        assert_contains(&sql[0], "DELETE FROM");
        assert_contains(&sql[0], "RETURNING");
        assert_filters(&sql[0], "app_logins", "secret_hash", "=");
        assert_filters(&sql[0], "app_logins", "confirmed", "=");
        assert_bound(&sql[0], &hash(SECRET));
        assert_bound(&sql[0], confirmed);
    }
}

#[tokio::test]
async fn a_row_at_its_deadline_is_refused_and_one_a_second_inside_it_is_not() {
    for (ahead, accepted) in [(0, false), (1, true)] {
        let AppLogin {
            user_id,
            challenge,
            provider_session,
        } = login();
        let row = beam_entity::app_login::Model {
            secret_hash: hash(SECRET),
            confirmed: true,
            user_id,
            app_challenge: challenge.as_str().to_owned(),
            provider_session,
            created_at: now().into(),
            expires_at: (now() + chrono::Duration::seconds(ahead)).into(),
        };
        let db =
            connection(MockDatabase::new(DbBackend::Postgres).append_query_results([vec![row]]));
        let store = SqlAppLoginStore::with_clock(db, clock());

        assert_eq!(
            store.consume(Stage::Code, SECRET).await.unwrap(),
            accepted.then(login),
            "{ahead}s before its deadline"
        );
    }
}
