//! `SqlDeviceAuthStore`'s statements, and the pacing it writes into them.
//!
//! The shared `DeviceAuthStore` contract runs over the in-memory double here
//! and over the SQL store only in the opt-in `pg-integration` tier, so the
//! SQL store's own arithmetic -- the deadline a flow is created with, the
//! next poll a claim and a `slow_down` push forward, the interval a
//! `slow_down` stores -- is pinned here through the parameters it binds and
//! the values it returns (issue #527).

use super::*;
use crate::utils::device_auth_store::{
    Claim, DeviceAuthStore, NewDeviceAuth, SLOW_DOWN_STEP_SECS, SqlDeviceAuthStore,
};
use chrono::{DateTime, Utc};
use sea_orm::MockExecResult;

fn new_flow() -> NewDeviceAuth {
    NewDeviceAuth {
        handle_hash: "hash-of-handle".to_string(),
        device_code: "idp-device-code".to_string(),
        user_code: "BCDF-GHJK".to_string(),
        verification_uri: "https://idp.test/device".to_string(),
        verification_uri_complete: None,
        interval_secs: 5,
        expires_in_secs: 600,
    }
}

/// The instant `clock()` is fixed at.
fn now() -> DateTime<Utc> {
    chrono::DateTime::from_timestamp(1_700_000_000, 0).expect("valid instant")
}

fn secs(n: i64) -> chrono::Duration {
    chrono::Duration::seconds(n)
}

/// A stored flow whose next poll is due `due_in_secs` from now (negative:
/// already due) and which expires `expires_in_secs` from now.
fn row(due_in_secs: i64, expires_in_secs: i64) -> beam_entity::device_auth::Model {
    let at = |offset: i64| (now() + secs(offset)).into();
    beam_entity::device_auth::Model {
        handle_hash: "hash-of-handle".to_string(),
        device_code: "idp-device-code".to_string(),
        user_code: "BCDF-GHJK".to_string(),
        verification_uri: "https://idp.test/device".to_string(),
        verification_uri_complete: None,
        interval_secs: 5,
        next_poll_at: at(due_in_secs),
        created_at: at(-60),
        expires_at: at(expires_in_secs),
    }
}

fn store_over(
    rows: Vec<beam_entity::device_auth::Model>,
    rows_affected: u64,
) -> (SqlDeviceAuthStore, Arc<DatabaseConnection>) {
    let db = connection(
        MockDatabase::new(DbBackend::Postgres)
            .append_query_results([rows])
            .append_exec_results([MockExecResult {
                last_insert_id: 0,
                rows_affected,
            }]),
    );
    (SqlDeviceAuthStore::with_clock(db.clone(), clock()), db)
}

/// The one `UPDATE` among `sql`.
#[track_caller]
fn the_update(sql: &[Statement]) -> &Statement {
    sql.iter()
        .find(|statement| statement.sql.starts_with("UPDATE"))
        .expect("an UPDATE was issued")
}

/// A bound `integer` column value as sea-orm renders it in its debug form.
fn bound_int(n: i32) -> String {
    format!("Int(Some({n}))")
}

#[tokio::test]
async fn starting_a_flow_sweeps_expired_flows_then_stores_only_the_handle_hash() {
    let db = connection(empty_mock());
    let store = SqlDeviceAuthStore::with_clock(db.clone(), clock());
    let _ = store.create(&new_flow()).await;
    drop(store);

    let sql = statements(db);
    assert_contains(&sql[0], r#"DELETE FROM "device_auths""#);
    assert_filters(&sql[0], "device_auths", "expires_at", "<");
    assert_contains(&sql[1], r#"INSERT INTO "device_auths""#);
    for value in ["hash-of-handle", "idp-device-code", "BCDF-GHJK"] {
        assert_bound(&sql[1], value);
    }
}

#[tokio::test]
async fn starting_a_flow_stores_the_idps_interval_and_a_deadline_its_lifetime_ahead() {
    // `now - lifetime` stores a flow that is expired on its first poll; a
    // stored interval other than the IdP's paces every poll wrongly.
    let db = connection(empty_mock());
    let store = SqlDeviceAuthStore::with_clock(db.clone(), clock());
    // The mock returns no row for the INSERT's RETURNING, so the call errs
    // after the statement is recorded; only the statement is asserted.
    let _ = store.create(&new_flow()).await;
    drop(store);

    let sql = statements(db);
    assert_bound(&sql[1], &bound_int(5));
    assert_bound(&sql[1], &bound_instant(now() + secs(600)));
}

#[tokio::test]
async fn a_due_poll_is_claimed_by_an_update_conditional_on_still_being_due() {
    // The condition is what makes two concurrent polls claim a flow once:
    // an unconditional UPDATE would let both through to the IdP.
    let (store, db) = store_over(vec![row(-1, 600)], 1);
    let claim = store.claim_poll("hash-of-handle").await.unwrap();
    drop(store);

    assert!(matches!(claim, Claim::Claimed(_)), "{claim:?}");
    let sql = statements(db);
    let update = the_update(&sql);
    assert_filters(update, "device_auths", "handle_hash", "=");
    assert_filters(update, "device_auths", "next_poll_at", "<=");
    assert_bound(update, "hash-of-handle");
}

#[tokio::test]
async fn a_claim_moves_the_next_poll_one_interval_ahead_and_reports_it() {
    // The returned flow is what the poll route paces the client by, so it
    // must carry the moved window, not the one the row was read with.
    let (store, db) = store_over(vec![row(-1, 600)], 1);
    let claim = store.claim_poll("hash-of-handle").await.unwrap();
    drop(store);

    let Claim::Claimed(auth) = claim else {
        panic!("a due poll is claimed, got {claim:?}");
    };
    assert_eq!(auth.next_poll_at, now() + secs(5));
    assert_bound(the_update(&statements(db)), &bound_instant(now() + secs(5)));
}

#[tokio::test]
async fn losing_the_claim_to_a_concurrent_poll_is_too_early() {
    // The row read as due, but the conditional UPDATE matched nothing:
    // another poll claimed it in between.
    let (store, _db) = store_over(vec![row(-1, 600)], 0);
    assert_eq!(
        store.claim_poll("hash-of-handle").await.unwrap(),
        Claim::TooEarly { interval_secs: 5 }
    );
}

#[tokio::test]
async fn a_poll_before_the_window_opens_issues_no_write() {
    let (store, db) = store_over(vec![row(1, 600)], 1);
    let claim = store.claim_poll("hash-of-handle").await.unwrap();
    drop(store);

    assert_eq!(claim, Claim::TooEarly { interval_secs: 5 });
    assert!(
        statements(db)
            .iter()
            .all(|statement| !statement.sql.starts_with("UPDATE")),
        "a refused poll must not move the window"
    );
}

#[tokio::test]
async fn a_flow_at_its_deadline_is_expired() {
    let (store, _db) = store_over(vec![row(-1, 0)], 1);
    assert_eq!(
        store.claim_poll("hash-of-handle").await.unwrap(),
        Claim::Expired
    );
}

#[tokio::test]
async fn a_flow_one_second_inside_its_lifetime_is_still_pollable() {
    let (store, _db) = store_over(vec![row(0, 1)], 1);
    assert!(matches!(
        store.claim_poll("hash-of-handle").await.unwrap(),
        Claim::Claimed(_)
    ));
}

#[tokio::test]
async fn a_slow_down_grows_the_interval_by_a_step_and_pushes_the_next_poll_that_far() {
    let (store, db) = store_over(vec![row(-1, 600)], 1);
    let grown = store.bump_interval("hash-of-handle").await.unwrap();
    drop(store);

    let expected = 5 + SLOW_DOWN_STEP_SECS;
    assert_eq!(grown, Some(expected));
    let sql = statements(db);
    let update = the_update(&sql);
    assert_filters(update, "device_auths", "handle_hash", "=");
    assert_bound(update, &bound_int(i32::try_from(expected).unwrap()));
    assert_bound(update, &bound_instant(now() + secs(i64::from(expected))));
}

#[tokio::test]
async fn a_slow_down_for_a_flow_ended_in_between_reports_it_gone() {
    // The row was read, but the UPDATE matched nothing: the flow was consumed
    // between the two statements.
    let (store, _db) = store_over(vec![row(-1, 600)], 0);
    assert_eq!(store.bump_interval("hash-of-handle").await.unwrap(), None);
}

#[tokio::test]
async fn ending_a_flow_is_a_single_delete_returning_statement() {
    let db = connection(empty_mock());
    let store = SqlDeviceAuthStore::with_clock(db.clone(), clock());
    let _ = store.consume("hash-of-handle").await;
    drop(store);

    let sql = statements(db);
    assert_eq!(sql.len(), 1, "exactly one round trip: {sql:?}");
    assert_contains(&sql[0], "DELETE FROM");
    assert_contains(&sql[0], "RETURNING");
    assert_filters(&sql[0], "device_auths", "handle_hash", "=");
}
