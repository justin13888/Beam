use super::*;
use beam_domain::models::watch_state::{RecordProgress, WatchTarget};
use beam_domain::models::watch_sync::{ReceivedChange, WatchChange, WatchPosition};
use beam_domain::repositories::{WatchStateRepository, WatchSyncRepository};

use crate::repositories::{SqlWatchStateRepository, SqlWatchSyncRepository};

const LINK: Uuid = Uuid::from_u128(5);
const USER: Uuid = Uuid::from_u128(7);
const MOVIE: WatchTarget = WatchTarget::Movie {
    movie_id: Uuid::from_u128(1),
};

fn is_outbox(statement: &&Statement) -> bool {
    statement.sql.starts_with("INSERT INTO stacks_outbox")
}

/// What a linked user finishes is stored for Stacks by the transaction that
/// stores it here, which has the user's row first.
#[tokio::test]
async fn a_finished_title_reaches_the_outbox_in_its_own_transaction() {
    let mock = MockDatabase::new(DbBackend::Postgres)
        .append_query_results([vec![row([("id", LINK.into())])]])
        .append_query_results([Vec::<Row>::new(), Vec::new()])
        .append_exec_results((0..3).map(|_| sea_orm::MockExecResult {
            last_insert_id: 0,
            rows_affected: 1,
        }));
    let db = connection(mock);
    let repo = SqlWatchStateRepository::new(db.clone());
    let report = RecordProgress {
        user_id: USER,
        target: MOVIE,
        file_id: Uuid::from_u128(8),
        position_secs: 97.0,
        duration_secs: Some(100.0),
        finishes_title: true,
    };
    let _ = repo.record_progress(report).await;
    drop(repo);

    let log = Arc::try_unwrap(db).unwrap().into_transaction_log();
    assert_eq!(log.len(), 1, "one transaction: {log:?}");
    let sql = log[0].statements();
    assert_contains(&sql[1], "FROM users WHERE id = $1 FOR NO KEY UPDATE");
    assert_bound(&sql[1], &USER.to_string());
    assert_contains(&sql[2], "ended_at IS NULL");
    let outbox = sql.iter().find(is_outbox).expect("an outbox row");
    let values = &outbox.values.as_ref().expect("bound values").0;
    assert_eq!(values[0], LINK.into(), "$1 (link_id)");
    assert_eq!(values[2], true.into(), "$3 (is_play)");
    assert_eq!(values[4], false.into(), "$5 (by_hand)");
}

/// A merge locks as a play does: the users first, and a title's watched state
/// before what is kept of it for Stacks.
#[tokio::test]
async fn a_merge_takes_its_locks_in_the_order_of_a_play() {
    let db = connection(empty_mock());
    let repo = SqlWatchStateRepository::new(db.clone());
    let to = WatchTarget::Movie {
        movie_id: Uuid::from_u128(2),
    };
    repo.carry(MOVIE, to).await.unwrap();
    drop(repo);

    let sql = statements(db);
    assert_contains(&sql[1], "FROM users");
    assert_contains(&sql[1], "ORDER BY id FOR NO KEY UPDATE");
    let first = |start: &str| sql.iter().position(|it| it.sql.starts_with(start));
    let state = first("UPDATE watch_state").expect("the watched state is merged");
    let outbox = first("UPDATE stacks_outbox").expect("the outbox is carried");
    assert!(state < outbox);
}

/// An event that Stacks sends again is known by its id, which the insert
/// decides and not a read before it, and it then reads no title.
#[tokio::test]
async fn a_repeated_event_stops_at_its_id() {
    let linked_at = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let owned = row([
        ("id", LINK.into()),
        ("user_id", USER.into()),
        ("linked_at", linked_at.fixed_offset().into()),
    ]);
    let mock = MockDatabase::new(DbBackend::Postgres)
        .append_query_results([vec![owned]])
        .append_exec_results([sea_orm::MockExecResult {
            last_insert_id: 0,
            rows_affected: 0,
        }]);
    let db = connection(mock);
    let repo = SqlWatchSyncRepository::new(db.clone());
    let event = ReceivedChange {
        event_id: Uuid::from_u128(9),
        target: Some(MOVIE),
        at: linked_at,
        change: WatchChange::Unwatched,
    };
    assert!(repo.receive(LINK, vec![event]).await.unwrap());
    drop(repo);

    let sql = statements(db);
    assert_contains(&sql[1], "l.ended_at IS NULL FOR NO KEY UPDATE OF u");
    assert_contains(&sql[2], "INSERT INTO stacks_seen_events");
    assert_contains(&sql[2], "ON CONFLICT DO NOTHING");
    assert!(sql.iter().all(|it| !it.sql.contains("watch_state")));
}

/// A position takes the place of the one that waits, and until when that one
/// would have: a title being played must not be put off for ever.
#[tokio::test]
async fn a_position_replaces_the_one_that_waits_and_keeps_its_turn() {
    let at = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let written = beam_entity::watch_state::Model {
        id: Uuid::from_u128(3),
        user_id: USER,
        movie_id: Some(Uuid::from_u128(1)),
        episode_id: None,
        show_id: None,
        last_file_id: Some(Uuid::from_u128(8)),
        position_secs: 12.5,
        duration_secs: Some(100.0),
        completed: false,
        play_count: 0,
        last_played_at: at.fixed_offset(),
        dismissed_at: None,
    };
    let done = sea_orm::MockExecResult {
        last_insert_id: 0,
        rows_affected: 1,
    };
    let mock = MockDatabase::new(DbBackend::Postgres)
        .append_query_results([vec![row([("id", LINK.into())])]])
        .append_query_results([vec![written]])
        .append_exec_results([done.clone(), done]);
    let db = connection(mock);
    let clock = Arc::new(beam_domain::services::TestClock::starting_at(at));
    let repo = SqlWatchStateRepository::with_clock(db.clone(), clock);
    let report = RecordProgress {
        user_id: USER,
        target: MOVIE,
        file_id: Uuid::from_u128(8),
        position_secs: 12.5,
        duration_secs: Some(100.0),
        finishes_title: true,
    };
    repo.record_progress(report).await.unwrap();
    drop(repo);

    let log = Arc::try_unwrap(db).unwrap().into_transaction_log();
    assert_eq!(log.len(), 1, "one transaction: {log:?}");
    let sql = log[0].statements();
    let outbox = sql
        .iter()
        .find(|it| it.sql.contains("INSERT INTO stacks_outbox"))
        .expect("an outbox row");
    assert_contains(
        outbox,
        "WHERE link_id = $1 AND movie_id = $2 AND is_progress",
    );
    assert_contains(
        outbox,
        "coalesce((SELECT max(not_before) FROM replaced), $10)",
    );
    let values = &outbox.values.as_ref().expect("bound values").0;
    assert_eq!(values[6], 12_500_i64.into(), "$7 (position_ms)");
    assert_eq!(values[7], 100_000_i64.into(), "$8 (duration_ms)");
    assert_eq!(values[8], Uuid::from_u128(8).into(), "$9 (file_id)");
    let until = at + chrono::TimeDelta::seconds(30);
    assert_eq!(values[9], until.into(), "$10 (not_before)");
}

fn waiting_position(id: u128) -> beam_entity::stacks_outbox::Model {
    let at = chrono::DateTime::UNIX_EPOCH.fixed_offset();
    beam_entity::stacks_outbox::Model {
        seq: i64::try_from(id).unwrap(),
        id: Uuid::from_u128(id),
        link_id: LINK,
        movie_id: Some(Uuid::from_u128(1)),
        episode_id: None,
        show_id: None,
        at,
        is_play: false,
        watched_at: None,
        by_hand: false,
        plays: None,
        is_progress: true,
        position_ms: Some(12_500),
        duration_ms: None,
        file_id: None,
        not_before: Some(at),
    }
}

/// A report can take a position's place between the read and the write that
/// puts off the next one. What was read is out of date then.
#[tokio::test]
async fn a_position_replaced_as_it_is_read_is_not_handed_out() {
    let now = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let owned = row([
        ("id", LINK.into()),
        ("user_id", USER.into()),
        ("linked_at", now.fixed_offset().into()),
    ]);
    let mock = MockDatabase::new(DbBackend::Postgres)
        .append_query_results([vec![waiting_position(20), waiting_position(21)]])
        .append_query_results([vec![owned], vec![row([("id", Uuid::from_u128(21).into())])]]);
    let db = connection(mock);
    let repo = SqlWatchSyncRepository::new(db.clone());
    let waiting = repo.waiting(LINK, now, 25).await.unwrap();
    drop(repo);

    let [only] = &waiting[..] else {
        panic!("one position: {waiting:?}");
    };
    assert_eq!(only.id, Uuid::from_u128(21));
    let position = WatchPosition {
        file_id: None,
        position_ms: 12_500,
        duration_ms: None,
    };
    assert_eq!(only.change, WatchChange::Progress(Some(position)));
    let sql = statements(db);
    let hold = sql
        .iter()
        .find(|it| {
            it.sql
                .starts_with("UPDATE stacks_outbox SET not_before = $1")
        })
        .expect("the positions are put off");
    let values = &hold.values.as_ref().expect("bound values").0;
    let until = now + chrono::TimeDelta::seconds(30);
    assert_eq!(values[0], until.into(), "$1 (not_before)");
}

#[tokio::test]
async fn what_waits_is_read_in_the_order_it_was_written() {
    let db = connection(empty_mock());
    let repo = SqlWatchSyncRepository::new(db.clone());
    let now = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    repo.waiting(LINK, now, 25).await.unwrap();
    drop(repo);

    let sql = statements(db);
    assert_eq!(sql.len(), 1, "nothing is locked for an empty outbox");
    assert_filters(&sql[0], "stacks_outbox", "link_id", "= ");
    assert_contains(&sql[0], r#""stacks_outbox"."not_before" IS NULL"#);
    assert_contains(&sql[0], r#""stacks_outbox"."not_before" <= "#);
    assert_contains(&sql[0], r#"ORDER BY "stacks_outbox"."seq" ASC"#);
    assert_bound(&sql[0], "25");
}
