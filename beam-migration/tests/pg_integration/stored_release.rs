//! The upgrade from a stored release: the schema and ledger `v0.2.0-rc.1` left
//! behind (`tests/fixtures/`), holding data, brought up to date the way
//! `beam-server` does it at startup.
//!
//! [`upgrade_path`](super::upgrade_path) proves how a batch applies; this
//! proves that the migrations written since the release apply to what the
//! release really left, and end at the schema a fresh database gets.

use beam_migration::{Migrator, apply_pending};
use beam_test_support::postgres::ScopedSchema;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};

const STORED_RELEASE: &str = include_str!("../fixtures/v0.2.0-rc.1.sql");

/// What a user would miss: an account, a movie and an episode with their files,
/// and how far each was watched. The movie is also on the watchlist and in the
/// favourites, which a later release drops (issue #723): the upgrade must not
/// trip over the entries, nor take their title with them.
const STORED_DATA: &str = "
INSERT INTO users (id, oidc_issuer, oidc_subject, display_name, created_at, updated_at) VALUES
  ('00000000-0000-0000-0000-000000000001', 'https://idp.example.test', 'alice', 'Alice', now(), now());
INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES
  ('00000000-0000-0000-0000-000000000002', 'Library', '/videos/library', now(), now());
INSERT INTO movies (id, title, created_at, updated_at) VALUES
  ('00000000-0000-0000-0000-000000000003', 'Movie', now(), now());
INSERT INTO library_movies (library_id, movie_id) VALUES
  ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000003');
INSERT INTO movie_entries (id, library_id, movie_id, created_at) VALUES
  ('00000000-0000-0000-0000-000000000004', '00000000-0000-0000-0000-000000000002',
   '00000000-0000-0000-0000-000000000003', now());
INSERT INTO shows (id, title, created_at, updated_at) VALUES
  ('00000000-0000-0000-0000-000000000005', 'Show', now(), now());
INSERT INTO library_shows (library_id, show_id) VALUES
  ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000005');
INSERT INTO seasons (id, show_id, season_number) VALUES
  ('00000000-0000-0000-0000-000000000006', '00000000-0000-0000-0000-000000000005', 1);
INSERT INTO episodes (id, season_id, episode_number, title, created_at) VALUES
  ('00000000-0000-0000-0000-000000000007', '00000000-0000-0000-0000-000000000006', 1, 'Pilot', now());
INSERT INTO files (id, library_id, movie_entry_id, episode_id, file_path, file_size, hash_xxh3,
                   file_status, scanned_at, updated_at) VALUES
  ('00000000-0000-0000-0000-000000000008', '00000000-0000-0000-0000-000000000002',
   '00000000-0000-0000-0000-000000000004', NULL, '/videos/library/movie.mkv', 1, 1, 'known', now(), now()),
  ('00000000-0000-0000-0000-000000000009', '00000000-0000-0000-0000-000000000002',
   NULL, '00000000-0000-0000-0000-000000000007', '/videos/library/pilot.mkv', 1, 2, 'known', now(), now());
INSERT INTO watch_state (id, user_id, movie_id, episode_id, show_id, last_file_id, position_secs,
                         last_played_at) VALUES
  ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001',
   '00000000-0000-0000-0000-000000000003', NULL, NULL,
   '00000000-0000-0000-0000-000000000008', 61, now()),
  ('00000000-0000-0000-0000-00000000000b', '00000000-0000-0000-0000-000000000001', NULL,
   '00000000-0000-0000-0000-000000000007', '00000000-0000-0000-0000-000000000005',
   '00000000-0000-0000-0000-000000000009', 62, now());
INSERT INTO user_list_entries (id, user_id, list, movie_id, added_at) VALUES
  ('00000000-0000-0000-0000-00000000000c', '00000000-0000-0000-0000-000000000001', 'watchlist',
   '00000000-0000-0000-0000-000000000003', now()),
  ('00000000-0000-0000-0000-00000000000d', '00000000-0000-0000-0000-000000000001', 'favourites',
   '00000000-0000-0000-0000-000000000003', now());
";

/// The first column of every row `sql` returns.
async fn texts(db: &DatabaseConnection, sql: &str) -> Vec<String> {
    db.query_all_raw(Statement::from_string(
        db.get_database_backend(),
        sql.to_owned(),
    ))
    .await
    .expect("query")
    .iter()
    .map(|row| row.try_get_by_index::<String>(0).expect("a text column"))
    .collect()
}

/// Every column, constraint, index and enum label of the scoped schema, one
/// line each, sorted, with the schema's own name taken out. Column order is
/// left out: a column an upgrade adds comes last, and nothing reads by position.
async fn schema(scoped: &ScopedSchema) -> Vec<String> {
    let name = scoped.name();
    texts(
        scoped.db().as_ref(),
        &format!(
            "SELECT replace(line, '{name}.', '') FROM (
               SELECT concat_ws(' ', 'column', c.relname || '.' || a.attname,
                                format_type(a.atttypid, a.atttypmod),
                                CASE WHEN a.attnotnull THEN 'NOT NULL' END,
                                'DEFAULT ' || pg_get_expr(d.adbin, d.adrelid)) AS line
                 FROM pg_attribute a
                 JOIN pg_class c ON c.oid = a.attrelid AND c.relkind = 'r'
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
                WHERE c.relnamespace = '{name}'::regnamespace AND a.attnum > 0 AND NOT a.attisdropped
               UNION ALL
               SELECT concat_ws(' ', 'constraint', conrelid::regclass, conname, pg_get_constraintdef(oid))
                 FROM pg_constraint WHERE connamespace = '{name}'::regnamespace
               UNION ALL
               SELECT concat_ws(' ', 'index', indexdef) FROM pg_indexes WHERE schemaname = '{name}'
               UNION ALL
               SELECT concat_ws(' ', 'enum', t.typname, e.enumsortorder, e.enumlabel)
                 FROM pg_enum e JOIN pg_type t ON t.oid = e.enumtypid
                WHERE t.typnamespace = '{name}'::regnamespace
             ) AS described ORDER BY 1"
        ),
    )
    .await
}

#[tokio::test]
async fn a_stored_release_upgrades_to_the_schema_of_a_fresh_database_and_keeps_its_data() {
    let stored = ScopedSchema::create("stored_release")
        .await
        .expect("create schema");
    let db = stored.db();
    for script in [STORED_RELEASE, STORED_DATA] {
        db.execute_unprepared(script)
            .await
            .expect("load the release");
    }
    let shipped = texts(db.as_ref(), "SELECT version FROM seaql_migrations").await;

    let applied = apply_pending::<Migrator>(db.as_ref())
        .await
        .expect("a database the release left behind must upgrade");

    assert_eq!(
        applied + shipped.len(),
        Migrator::migrations().len(),
        "exactly the migrations written since the release were pending"
    );

    let fresh = ScopedSchema::create("stored_release_fresh")
        .await
        .expect("create schema");
    apply_pending::<Migrator>(fresh.db().as_ref())
        .await
        .expect("migrate a fresh database");
    let (upgraded_schema, fresh_schema) = (schema(&stored).await, schema(&fresh).await);
    let missing_from = |these: &[String], those: &[String]| -> Vec<String> {
        these
            .iter()
            .filter(|line| !those.contains(line))
            .cloned()
            .collect()
    };
    assert!(
        upgraded_schema == fresh_schema && !fresh_schema.is_empty(),
        "an upgraded database and a fresh one differ, so a migration the release shipped was \
         edited (beam-migration/README.md)\nonly upgraded: {:#?}\nonly fresh: {:#?}",
        missing_from(&upgraded_schema, &fresh_schema),
        missing_from(&fresh_schema, &upgraded_schema),
    );

    let progress = texts(
        db.as_ref(),
        "SELECT concat_ws(' ', u.display_name, coalesce(m.title, e.title), f.file_path, w.position_secs)
           FROM watch_state w
           JOIN users u ON u.id = w.user_id
           JOIN files f ON f.id = w.last_file_id
           LEFT JOIN movies m ON m.id = w.movie_id
           LEFT JOIN episodes e ON e.id = w.episode_id
          ORDER BY w.position_secs",
    )
    .await;
    assert_eq!(
        progress,
        [
            "Alice Movie /videos/library/movie.mkv 61",
            "Alice Pilot /videos/library/pilot.mkv 62",
        ]
    );
    assert!(
        texts(
            db.as_ref(),
            "SELECT table_name::text FROM information_schema.tables
              WHERE table_schema = current_schema() AND table_name = 'user_list_entries'",
        )
        .await
        .is_empty(),
        "the watchlist and favourites are gone"
    );

    drop(db);
    stored.drop_schema().await.expect("drop schema");
    fresh.drop_schema().await.expect("drop schema");
}
