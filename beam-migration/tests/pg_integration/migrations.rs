//! One test per migration that carries data: what it does to the rows it
//! finds, what it refuses from then on, and that `down()` reverses it so
//! `up()` applies again.

use beam_migration::up_all_or_nothing;
use beam_test_support::postgres::ScopedSchema;
use sea_orm_migration::prelude::*;

/// Issue #751's migration: a file can be queued, with no movie or episode;
/// one with any other status still cannot go without. Rolling back drops the
/// queued rows and refuses new ones, and the migration applies again.
#[tokio::test]
async fn the_queued_status_migration_allows_a_queued_file_and_reverses() {
    use sea_orm_migration::sea_orm::ConnectionTrait;

    let scoped = ScopedSchema::create("files_queued_status")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();
    up_to_just_before(db, "m20261229_000001_files_queued_status").await;
    let insert = |path: &str, status: &str| {
        format!(
            "INSERT INTO files (id, library_id, file_path, file_size, hash_xxh3, file_status, \
                                scanned_at, updated_at) \
             VALUES (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', '{path}', 1, 0, \
                     '{status}', now(), now())"
        )
    };
    db.execute_unprepared(
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) \
         VALUES ('00000000-0000-0000-0000-00000000000a', 'Films', '/videos', now(), now())",
    )
    .await
    .expect("seed a library");
    db.execute_unprepared(&insert("/videos/old.mkv", "unknown"))
        .await
        .expect("seed a file");
    let paths = "SELECT file_path AS v FROM files ORDER BY file_path";

    for _ in 0..2 {
        up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
            .await
            .expect("the migration applies over stored files");
        db.execute_unprepared(&insert("/videos/queued.mkv", "queued"))
            .await
            .expect("a queued file needs no title");
        assert!(
            db.execute_unprepared(&insert("/videos/known.mkv", "known"))
                .await
                .is_err(),
            "a known file does"
        );
        assert_eq!(
            text_rows(db, paths).await,
            ["/videos/old.mkv", "/videos/queued.mkv"]
        );

        beam_migration::Migrator::down(db, Some(1))
            .await
            .expect("the migration rolls back");
        assert_eq!(text_rows(db, paths).await, ["/videos/old.mkv"]);
        assert!(
            db.execute_unprepared(&insert("/videos/queued.mkv", "queued"))
                .await
                .is_err(),
            "nothing can be queued any more"
        );
    }

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #182's migration: duplicate default-edition movie entries -- one per
/// file, which the old `NULL`s-distinct index let through -- are merged into
/// the oldest, their files repointed; the recreated index then refuses a
/// second default-edition entry; and a multi-episode range cannot sit on a
/// file that is not an episode file.
#[tokio::test]
async fn the_classifier_migration_merges_duplicate_entries_and_constrains_what_it_adds() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("classifier_v2")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let migrations = beam_migration::Migrator::migrations();
    let this_one = migrations
        .iter()
        .position(|m| m.name() == "m20260929_000001_classifier_v2")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(this_one as u32))
        .await
        .expect("every earlier migration applies");

    // A movie with two default-edition entries (the older created first), one
    // Director's Cut entry, and a file behind each.
    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Movie', 'movie|', now(), now())",
        "INSERT INTO shows (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000c', 'Grey''s Anatomy', 'grey s anatomy|', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) VALUES \
         ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-00000000000b', NULL, now() - interval '2 days'), \
         ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-00000000000b', NULL, now() - interval '1 day'), \
         ('00000000-0000-0000-0000-000000000003', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-00000000000b', 'Director''s Cut', now())",
        "INSERT INTO files (id, movie_entry_id, library_id, file_path, file_size, hash_xxh3, \
                            scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-000000000001', \
          '00000000-0000-0000-0000-00000000000a', '/videos/a.mkv', 1, 1, now(), now()), \
         ('00000000-0000-0000-0000-0000000000f2', '00000000-0000-0000-0000-000000000002', \
          '00000000-0000-0000-0000-00000000000a', '/videos/b.mkv', 1, 2, now(), now()), \
         ('00000000-0000-0000-0000-0000000000f3', '00000000-0000-0000-0000-000000000003', \
          '00000000-0000-0000-0000-00000000000a', '/videos/c.mkv', 1, 3, now(), now())",
    ];
    for sql in seed {
        db.execute_unprepared(sql)
            .await
            .expect("seed pre-migration rows");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the classifier migration applies over duplicate entries");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT id::text AS v FROM movie_entries ORDER BY created_at").await,
        vec![
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000003"
        ],
        "the newer default-edition duplicate is merged away; the edition stays"
    );
    assert_eq!(
        text("SELECT movie_entry_id::text AS v FROM files ORDER BY file_path").await,
        vec![
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000003"
        ],
        "the duplicate's file now belongs to the surviving entry"
    );
    assert_eq!(
        text("SELECT classifier_version::text AS v FROM files GROUP BY classifier_version").await,
        vec!["0"],
        "existing rows are marked as classified before versions existed"
    );
    assert_eq!(
        text(
            "SELECT identity_key_version::text AS v FROM movies \
             UNION ALL SELECT identity_key_version::text FROM shows"
        )
        .await,
        vec!["0", "0"],
        "keys stored before versions existed are marked for re-derivation"
    );

    assert!(
        db.execute_unprepared(
            "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) \
             VALUES (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', \
                     '00000000-0000-0000-0000-00000000000b', NULL, now())",
        )
        .await
        .is_err(),
        "a second default-edition entry must be refused"
    );
    assert!(
        db.execute_unprepared(
            "UPDATE files SET last_episode_number = 2 \
              WHERE id = '00000000-0000-0000-0000-0000000000f1'",
        )
        .await
        .is_err(),
        "a movie file cannot carry an episode range"
    );

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #182's migration reverses: `down()` drops the columns it added (and the
/// `CHECK` that reads one of them) and restores the unique index's old,
/// `NULL`s-distinct semantics; `up()` then applies again over the result.
#[tokio::test]
async fn the_classifier_migration_rolls_back_and_reapplies() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("classifier_v2_down")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    // Applied up to and including this migration, so rolling back one step
    // reverts exactly it, however many migrations come after it.
    let through_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20260929_000001_classifier_v2")
        .expect("the migration is registered")
        + 1;
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(through_this_one as u32))
        .await
        .expect("every migration through this one applies");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    let added_columns = "SELECT (table_name || '.' || column_name)::text AS v \
                           FROM information_schema.columns \
                          WHERE table_schema = current_schema() \
                            AND table_name IN ('files', 'movies', 'shows') \
                            AND column_name IN ('classifier_version', 'last_episode_number', \
                                                'identity_key_version') \
                          ORDER BY 1";
    let nulls_not_distinct = "SELECT i.indnullsnotdistinct::text AS v FROM pg_index i \
                               JOIN pg_class c ON c.oid = i.indexrelid \
                               JOIN pg_namespace n ON n.oid = c.relnamespace \
                              WHERE c.relname = 'idx_movie_entries_unique' \
                                AND n.nspname = current_schema()";
    assert_eq!(
        text(added_columns).await,
        vec![
            "files.classifier_version",
            "files.last_episode_number",
            "movies.identity_key_version",
            "shows.identity_key_version"
        ]
    );
    assert_eq!(text(nulls_not_distinct).await, vec!["true"]);

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the classifier migration rolls back");

    assert!(
        text(added_columns).await.is_empty(),
        "down() drops every column it added"
    );
    assert_eq!(
        text(nulls_not_distinct).await,
        vec!["false"],
        "down() restores the NULLs-distinct unique index"
    );
    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO movies (id, title, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Movie', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) \
         VALUES (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', \
                 '00000000-0000-0000-0000-00000000000b', NULL, now()), \
                (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', \
                 '00000000-0000-0000-0000-00000000000b', NULL, now())",
    ];
    for sql in seed {
        db.execute_unprepared(sql)
            .await
            .expect("the rolled-back schema takes what it took before the migration");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");
    assert_eq!(
        text("SELECT count(*)::text AS v FROM movie_entries").await,
        vec!["1"],
        "reapplying merges the duplicates the rolled-back schema let in"
    );
    assert_eq!(text(nulls_not_distinct).await, vec!["true"]);

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #181's migration: a path stored more than once keeps one row -- the
/// present, `known` one with the most progress -- every user's newest
/// progress moves onto it, the others' streams go with them, and a second row
/// for a path is refused from then on. A path stored once is untouched.
#[tokio::test]
async fn the_unique_path_migration_merges_duplicate_rows_and_their_progress() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("files_unique_path")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let migrations = beam_migration::Migrator::migrations();
    let this_one = migrations
        .iter()
        .position(|m| m.name() == "m20261001_000001_files_unique_path")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(this_one as u32))
        .await
        .expect("every earlier migration applies");

    // Three rows at /videos/a.mkv:
    //   a1 -- missing, with progress for both users (the newest for user 1)
    //   a2 -- present and known, with progress for user 2 (their newest)
    //   a3 -- present and unknown, no progress
    // a2 is kept: present beats missing, known beats unknown. One row at
    // /videos/b.mkv, with progress, is left alone.
    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO users (id, display_name, is_admin, oidc_issuer, oidc_subject, created_at, \
                            updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000c1', 'one', false, 'iss', 'one', now(), now()), \
         ('00000000-0000-0000-0000-0000000000c2', 'two', false, 'iss', 'two', now(), now())",
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Movie', 'movie|', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) \
         VALUES ('00000000-0000-0000-0000-00000000000e', '00000000-0000-0000-0000-00000000000a', \
                 '00000000-0000-0000-0000-00000000000b', NULL, now())",
        "INSERT INTO files (id, movie_entry_id, library_id, file_path, file_size, hash_xxh3, \
                            file_status, missing_since, scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000a1', '00000000-0000-0000-0000-00000000000e', \
          '00000000-0000-0000-0000-00000000000a', '/videos/a.mkv', 1, 1, 'known', now(), now(), \
          now()), \
         ('00000000-0000-0000-0000-0000000000a2', '00000000-0000-0000-0000-00000000000e', \
          '00000000-0000-0000-0000-00000000000a', '/videos/a.mkv', 1, 2, 'known', NULL, now(), \
          now() - interval '1 day'), \
         ('00000000-0000-0000-0000-0000000000b1', '00000000-0000-0000-0000-00000000000e', \
          '00000000-0000-0000-0000-00000000000a', '/videos/b.mkv', 1, 4, 'known', NULL, now(), \
          now())",
        "INSERT INTO files (id, library_id, file_path, file_size, hash_xxh3, file_status, \
                            scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000a3', '00000000-0000-0000-0000-00000000000a', \
          '/videos/a.mkv', 1, 3, 'unknown', now(), now())",
        "INSERT INTO media_streams (id, file_id, stream_index, stream_type, codec) VALUES \
         ('00000000-0000-0000-0000-0000000000d1', '00000000-0000-0000-0000-0000000000a1', 0, \
          'video', 'h264')",
        "INSERT INTO playback_progress (id, user_id, file_id, position_secs, completed, updated_at) \
         VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000a1', 100, false, now()), \
         ('00000000-0000-0000-0000-0000000000f2', '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000a1', 200, false, now() - interval '2 days'), \
         ('00000000-0000-0000-0000-0000000000f3', '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000a2', 300, false, now() - interval '1 day'), \
         ('00000000-0000-0000-0000-0000000000f4', '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000b1', 400, false, now())",
    ];
    for sql in seed {
        db.execute_unprepared(sql)
            .await
            .expect("seed pre-migration rows");
    }

    // This migration alone: the later `watch_state` migration replaces the
    // `playback_progress` table this test reads back.
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the unique-path migration applies over duplicate rows");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT id::text AS v FROM files ORDER BY file_path").await,
        vec![
            "00000000-0000-0000-0000-0000000000a2",
            "00000000-0000-0000-0000-0000000000b1"
        ],
        "the present, known row is kept; the untouched path keeps its row"
    );
    assert_eq!(
        text(
            "SELECT (user_id::text || ' ' || file_id::text || ' ' || position_secs::text) AS v \
               FROM playback_progress ORDER BY user_id, file_id"
        )
        .await,
        vec![
            "00000000-0000-0000-0000-0000000000c1 00000000-0000-0000-0000-0000000000a2 100",
            "00000000-0000-0000-0000-0000000000c1 00000000-0000-0000-0000-0000000000b1 400",
            "00000000-0000-0000-0000-0000000000c2 00000000-0000-0000-0000-0000000000a2 300",
        ],
        "each user's newest progress on the path moves to the kept row"
    );
    assert!(
        text("SELECT id::text AS v FROM media_streams")
            .await
            .is_empty(),
        "a merged-away row's streams go with it"
    );
    assert!(
        db.execute_unprepared(
            "INSERT INTO files (id, library_id, file_path, file_size, hash_xxh3, file_status, \
                                scanned_at, updated_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', '/videos/b.mkv', 1, 9, \
              'unknown', now(), now())",
        )
        .await
        .is_err(),
        "a second row for a path must be refused, whatever its hash"
    );

    // Reversible: the old `(hash, path)` index comes back, and so does what
    // it allowed.
    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the unique-path migration rolls back");
    db.execute_unprepared(
        "INSERT INTO files (id, library_id, file_path, file_size, hash_xxh3, file_status, \
                            scanned_at, updated_at) VALUES \
         (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', '/videos/b.mkv', 1, 9, \
          'unknown', now(), now())",
    )
    .await
    .expect("the rolled-back schema takes a second row at a path under another hash");

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #184's migration: one provider id pins one title, a sidecar subtitle
/// goes with its video file and is held to the text formats, and `down()`
/// takes all of it away so `up()` can apply again.
#[tokio::test]
async fn the_nfo_sidecar_migration_constrains_what_it_adds_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("nfo_sidecars")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    // Applied up to and including this migration, so rolling back one step
    // reverts exactly it, however many migrations come after it.
    let through_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261002_000001_nfo_sidecars")
        .expect("the migration is registered")
        + 1;
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(through_this_one as u32))
        .await
        .expect("every migration through this one applies");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO movies (id, title, identity_key, pinned_ref, pin_source, created_at, \
                             updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'The Matrix', 'the matrix|1999', 'tmdb:603', \
          'nfo', now(), now()), \
         ('00000000-0000-0000-0000-00000000000c', 'Heat', 'heat|1995', NULL, NULL, now(), now()), \
         ('00000000-0000-0000-0000-00000000000d', 'Alien', 'alien|1979', NULL, NULL, now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) VALUES \
         ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-00000000000b', NULL, now())",
        "INSERT INTO files (id, movie_entry_id, library_id, file_path, file_size, hash_xxh3, \
                            scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-000000000001', \
          '00000000-0000-0000-0000-00000000000a', '/videos/m.mkv', 1, 1, now(), now())",
        "INSERT INTO sidecar_subtitles (id, file_id, library_id, path, format, language, \
                                        size_bytes, created_at, updated_at) VALUES \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000f1', \
          '00000000-0000-0000-0000-00000000000a', '/videos/m.en.srt', 'srt', 'eng', 10, now(), now())",
        "INSERT INTO applied_nfos (id, library_id, path, size_bytes, content_hash, created_at, \
                                   updated_at) VALUES \
         (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', '/videos/movie.nfo', 2, \
          'c0ffee', now(), now())",
    ];
    for sql in seed {
        db.execute_unprepared(sql).await.expect("seed rows");
    }

    for (refused, why) in [
        (
            "UPDATE movies SET pinned_ref = 'tmdb:603', pin_source = 'admin' \
              WHERE id = '00000000-0000-0000-0000-00000000000c'",
            "one provider id pins one movie",
        ),
        (
            "UPDATE movies SET pinned_ref = 'tmdb:949' \
              WHERE id = '00000000-0000-0000-0000-00000000000c'",
            "a pin says who set it",
        ),
        (
            "UPDATE movies SET pin_source = 'nfo' \
              WHERE id = '00000000-0000-0000-0000-00000000000d'",
            "no source without a pin",
        ),
        (
            "UPDATE movies SET pinned_ref = 'tmdb:949', pin_source = 'user' \
              WHERE id = '00000000-0000-0000-0000-00000000000c'",
            "a pin is set by an NFO or an administrator",
        ),
        (
            "INSERT INTO sidecar_subtitles (id, file_id, library_id, path, format, size_bytes, \
                                            created_at, updated_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000f1', \
              '00000000-0000-0000-0000-00000000000a', '/videos/m.sup', 'sup', 1, now(), now())",
            "an image-based subtitle format is refused",
        ),
        (
            "INSERT INTO sidecar_subtitles (id, file_id, library_id, path, format, size_bytes, \
                                            created_at, updated_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000f1', \
              '00000000-0000-0000-0000-00000000000a', '/videos/m.en.srt', 'srt', 1, now(), now())",
            "one row per subtitle path",
        ),
        (
            "INSERT INTO applied_nfos (id, library_id, path, size_bytes, content_hash, \
                                       created_at, updated_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-00000000000a', '/videos/movie.nfo', \
              2, 'c0ffee', now(), now())",
            "one record per NFO path",
        ),
        (
            "INSERT INTO applied_nfos (id, library_id, path, size_bytes, content_hash, \
                                       created_at, updated_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000ff', '/videos/other.nfo', \
              2, 'c0ffee', now(), now())",
            "an NFO record belongs to a library",
        ),
        (
            "UPDATE files SET container_tags = '[\"show\"]'::jsonb \
              WHERE id = '00000000-0000-0000-0000-0000000000f1'",
            "a file's container tags are a JSON object",
        ),
    ] {
        assert!(db.execute_unprepared(refused).await.is_err(), "{why}");
    }
    db.execute_unprepared(
        "UPDATE files SET container_tags = '{\"show\": \"The Office\", \"season\": 2}'::jsonb \
          WHERE id = '00000000-0000-0000-0000-0000000000f1'",
    )
    .await
    .expect("a file stores the tags its probe read");
    db.execute_unprepared(
        "UPDATE movies SET pinned_ref = NULL, pin_source = NULL \
          WHERE id = '00000000-0000-0000-0000-00000000000b'",
    )
    .await
    .expect("any number of titles may be unpinned");

    db.execute_unprepared("DELETE FROM files WHERE id = '00000000-0000-0000-0000-0000000000f1'")
        .await
        .expect("delete the video file");
    assert_eq!(
        text("SELECT count(*)::text AS v FROM sidecar_subtitles").await,
        vec!["0"],
        "a sidecar subtitle goes with its video file"
    );

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert!(
        text(
            "SELECT (table_name || '.' || column_name)::text AS v \
               FROM information_schema.columns \
              WHERE table_schema = current_schema() \
                AND (column_name IN ('pinned_ref', 'pin_source', 'container_tags') \
                     OR table_name IN ('sidecar_subtitles', 'applied_nfos'))"
        )
        .await
        .is_empty(),
        "down() drops the tables and every column it added"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #189's migration: every codec the indexer stored in one of its old
/// spellings reads back as FFmpeg names it, subtitles gain their
/// hearing-impaired flag, and the never-read `is_primary` columns go --
/// coming back under `down()` as the indexer wrote them, so `up()` applies
/// again.
#[tokio::test]
async fn the_tracks_migration_renames_codecs_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("tracks_subtitles")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261008_000001_tracks_subtitles")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(this_one as u32))
        .await
        .expect("every earlier migration applies");

    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Movie', 'movie|', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, is_primary, created_at) \
         VALUES ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-00000000000a', \
                 '00000000-0000-0000-0000-00000000000b', NULL, true, now())",
        "INSERT INTO files (id, movie_entry_id, library_id, file_path, file_size, hash_xxh3, \
                            is_primary, scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-000000000001', \
          '00000000-0000-0000-0000-00000000000a', '/videos/m.mkv', 1, 1, true, now(), now())",
    ];
    for sql in seed {
        db.execute_unprepared(sql).await.expect("seed rows");
    }
    // Each spelling the indexer wrote before, beside the FFmpeg name it
    // becomes: video and audio as FFmpeg's codec id `Debug` name, subtitles
    // as the prober's display names.
    let codecs = [
        ("video", "H264", "h264"),
        ("video", "HEVC", "hevc"),
        ("video", "MPEG2VIDEO", "mpeg2video"),
        ("audio", "EAC3", "eac3"),
        ("audio", "TRUEHD", "truehd"),
        ("audio", "PCM_S16LE", "pcm_s16le"),
        // Two whose `Debug` name lower-cased is not FFmpeg's name.
        ("video", "XM4", "4xm"),
        ("audio", "ACELP_KELVIN", "acelp.kelvin"),
        ("subtitle", "SubRip", "subrip"),
        ("subtitle", "ASS/SSA", "ass"),
        ("subtitle", "WebVTT", "webvtt"),
        (
            "subtitle",
            "Other(\"hdmv_pgs_subtitle\")",
            "hdmv_pgs_subtitle",
        ),
        ("subtitle", "Unknown", "none"),
        ("subtitle", "subrip", "subrip"),
    ];
    for (index, (kind, stored, _)) in codecs.iter().enumerate() {
        db.execute_unprepared(&format!(
            "INSERT INTO media_streams (id, file_id, stream_index, stream_type, codec, \
                                        is_default, is_forced) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000f1', {index}, '{kind}', \
              '{stored}', false, false)"
        ))
        .await
        .expect("seed a stream");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT codec AS v FROM media_streams ORDER BY stream_index").await,
        codecs
            .iter()
            .map(|(_, _, renamed)| String::from(*renamed))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        text("SELECT DISTINCT is_hearing_impaired::text AS v FROM media_streams").await,
        vec!["false"],
        "an existing stream is not hearing-impaired until it is probed again"
    );
    let primary_columns = "SELECT (table_name || '.' || column_name)::text AS v \
                             FROM information_schema.columns \
                            WHERE table_schema = current_schema() \
                              AND column_name = 'is_primary' \
                            ORDER BY 1";
    assert!(text(primary_columns).await.is_empty(), "is_primary is gone");

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert_eq!(
        text(primary_columns).await,
        vec!["files.is_primary", "movie_entries.is_primary"]
    );
    assert_eq!(
        text(
            "SELECT is_primary::text AS v FROM files \
             UNION ALL SELECT is_primary::text FROM movie_entries"
        )
        .await,
        vec!["true", "true"],
        "the rows read back as the indexer wrote them"
    );
    assert_eq!(
        text(
            "SELECT column_default::text AS v FROM information_schema.columns \
              WHERE table_schema = current_schema() AND column_name = 'is_primary'"
        )
        .await,
        vec!["false", "false"],
        "under the default they had before"
    );
    assert!(
        text(
            "SELECT column_name::text AS v FROM information_schema.columns \
              WHERE table_schema = current_schema() AND column_name = 'is_hearing_impaired'"
        )
        .await
        .is_empty()
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #228's migration: a row indexed before it reads as having no
/// identity, a row holds an inode and a ctime together or neither, and
/// `down()` takes both columns away so `up()` can apply again.
#[tokio::test]
async fn the_change_identity_migration_keeps_old_rows_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("files_change_identity")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let before_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261007_000001_files_change_identity")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(before_this_one as u32))
        .await
        .expect("every migration before this one applies");
    // A row written before the migration, as an existing install has one.
    for sql in [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO files (id, library_id, file_path, file_size, hash_xxh3, file_status, \
                            scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-00000000000a', \
          '/videos/m.mkv', 1, 1, 'unknown', now(), now())",
    ] {
        db.execute_unprepared(sql).await.expect("seed rows");
    }
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT (inode IS NULL AND ctime IS NULL)::text AS v FROM files").await,
        vec!["true"],
        "an existing row has no identity until a scan records it"
    );
    for (refused, why) in [
        (
            "UPDATE files SET inode = 42 WHERE id = '00000000-0000-0000-0000-0000000000f1'",
            "an inode without a ctime",
        ),
        (
            "UPDATE files SET ctime = now() WHERE id = '00000000-0000-0000-0000-0000000000f1'",
            "a ctime without an inode",
        ),
    ] {
        assert!(db.execute_unprepared(refused).await.is_err(), "{why}");
    }
    db.execute_unprepared(
        "UPDATE files SET inode = -1, ctime = now() \
          WHERE id = '00000000-0000-0000-0000-0000000000f1'",
    )
    .await
    .expect("an inode and a ctime are recorded together");

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert!(
        text(
            "SELECT column_name::text AS v FROM information_schema.columns \
              WHERE table_schema = current_schema() AND table_name = 'files' \
                AND column_name IN ('inode', 'ctime')"
        )
        .await
        .is_empty(),
        "down() drops both columns"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #185's migration: an existing enrichment row gains no locks, the
/// column holds only the names Beam knows, and `down()` takes the column and
/// its index away so `up()` can apply again.
#[tokio::test]
async fn the_enrichment_locks_migration_defaults_constrains_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("enrichment_locks")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let before_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261009_000001_enrichment_locks")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(before_this_one as u32))
        .await
        .expect("every migration before this one applies");
    for sql in [
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Heat', 'heat|1995', now(), now())",
        "INSERT INTO metadata_enrichment (id, movie_id, status, attempts, force_refresh, \
                                          created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000e1', '00000000-0000-0000-0000-00000000000b', \
          'enriched', 0, false, now(), now())",
    ] {
        db.execute_unprepared(sql).await.expect("seed rows");
    }
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("this migration applies over existing rows");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT array_to_string(locked_fields, ',') AS v FROM metadata_enrichment").await,
        vec![String::new()],
        "an existing row locks nothing"
    );
    assert!(
        db.execute_unprepared("UPDATE metadata_enrichment SET locked_fields = ARRAY['tmdb_id']")
            .await
            .is_err(),
        "an external id is not a lockable field"
    );
    db.execute_unprepared(
        "UPDATE metadata_enrichment SET locked_fields = \
         ARRAY['title', 'original_title', 'description', 'year', 'release_date', 'runtime', \
               'poster', 'backdrop', 'rating', 'genres']",
    )
    .await
    .expect("every known field locks");
    assert_eq!(
        text(
            "SELECT indexname::text AS v FROM pg_indexes \
              WHERE schemaname = current_schema() \
                AND indexname IN ('idx_metadata_enrichment_list', \
                                  'idx_metadata_enrichment_recent') \
              ORDER BY 1"
        )
        .await,
        vec![
            "idx_metadata_enrichment_list",
            "idx_metadata_enrichment_recent"
        ],
        "the list's order is indexed with and without a status filter"
    );

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert!(
        text(
            "SELECT column_name::text AS v FROM information_schema.columns \
              WHERE table_schema = current_schema() AND column_name = 'locked_fields' \
             UNION ALL \
             SELECT indexname::text AS v FROM pg_indexes \
              WHERE schemaname = current_schema() \
                AND indexname IN ('idx_metadata_enrichment_list', \
                                  'idx_metadata_enrichment_recent')"
        )
        .await
        .is_empty(),
        "down() drops the column and both indexes"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #188's migration: every user's per-file progress merges into one
/// row per title -- the newest row's place and file (a tie to the larger file
/// id), played if any row had finished, a play per finished row -- a finished
/// multi-episode file plays its whole run, a row with no title is dropped
/// but one on a missing file is kept, positions and durations no player
/// could produce are cleaned, and `down()` puts each row back on the file it
/// last played.
#[tokio::test]
async fn the_watch_state_migration_merges_progress_per_title_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("watch_state")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let before_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261011_000001_watch_state")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(before_this_one as u32))
        .await
        .expect("every migration before this one applies");

    // Movie b1 has two editions, each with a file (f1, f2); movie b2 has one
    // (f3), which the indexer has marked missing (#179). Season 1 of show d1
    // has episodes 1-3 (d3, d4, d5): episode 1 has a file of its own (f4)
    // and one holding episodes 1-3 (f6); episodes 2 and 3 have one each (f7,
    // f8). f5 belongs to no title.
    let seed = [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO users (id, display_name, is_admin, oidc_issuer, oidc_subject, created_at, \
                            updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000c1', 'one', false, 'iss', 'one', now(), now()), \
         ('00000000-0000-0000-0000-0000000000c2', 'two', false, 'iss', 'two', now(), now()), \
         ('00000000-0000-0000-0000-0000000000c3', 'three', false, 'iss', 'three', now(), now())",
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000b1', 'One', 'one|', now(), now()), \
         ('00000000-0000-0000-0000-0000000000b2', 'Two', 'two|', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) VALUES \
         ('00000000-0000-0000-0000-0000000000e1', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-0000000000b1', NULL, now()), \
         ('00000000-0000-0000-0000-0000000000e2', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-0000000000b1', 'Director''s Cut', now()), \
         ('00000000-0000-0000-0000-0000000000e3', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-0000000000b2', NULL, now())",
        "INSERT INTO shows (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000d1', 'Show', 'show|', now(), now())",
        "INSERT INTO seasons (id, show_id, season_number) VALUES \
         ('00000000-0000-0000-0000-0000000000d2', '00000000-0000-0000-0000-0000000000d1', 1)",
        "INSERT INTO episodes (id, season_id, episode_number, title, created_at) VALUES \
         ('00000000-0000-0000-0000-0000000000d3', '00000000-0000-0000-0000-0000000000d2', 1, \
          'Pilot', now()), \
         ('00000000-0000-0000-0000-0000000000d4', '00000000-0000-0000-0000-0000000000d2', 2, \
          'Two', now()), \
         ('00000000-0000-0000-0000-0000000000d5', '00000000-0000-0000-0000-0000000000d2', 3, \
          'Three', now())",
        "INSERT INTO files (id, movie_entry_id, episode_id, library_id, file_path, file_size, \
                            hash_xxh3, file_status, scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-0000000000e1', NULL, \
          '00000000-0000-0000-0000-00000000000a', '/videos/1.mkv', 1, 1, 'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f2', '00000000-0000-0000-0000-0000000000e2', NULL, \
          '00000000-0000-0000-0000-00000000000a', '/videos/2.mkv', 1, 2, 'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f3', '00000000-0000-0000-0000-0000000000e3', NULL, \
          '00000000-0000-0000-0000-00000000000a', '/videos/3.mkv', 1, 3, 'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f4', NULL, '00000000-0000-0000-0000-0000000000d3', \
          '00000000-0000-0000-0000-00000000000a', '/videos/4.mkv', 1, 4, 'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f5', NULL, NULL, \
          '00000000-0000-0000-0000-00000000000a', '/videos/5.mkv', 1, 5, 'unknown', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f7', NULL, '00000000-0000-0000-0000-0000000000d4', \
          '00000000-0000-0000-0000-00000000000a', '/videos/7.mkv', 1, 7, 'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f8', NULL, '00000000-0000-0000-0000-0000000000d5', \
          '00000000-0000-0000-0000-00000000000a', '/videos/8.mkv', 1, 8, 'known', now(), now())",
        "INSERT INTO files (id, episode_id, last_episode_number, library_id, file_path, \
                            file_size, hash_xxh3, file_status, scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f6', '00000000-0000-0000-0000-0000000000d3', 3, \
          '00000000-0000-0000-0000-00000000000a', '/videos/6.mkv', 1, 6, 'known', now(), now())",
        "UPDATE files SET missing_since = now() \
          WHERE id = '00000000-0000-0000-0000-0000000000f3'",
        // User 1: two sources of b1, the newer in progress; b2 with a
        // negative position and a zero duration; the episode finished; the
        // titleless file. User 2: b1 finished on one source, then started
        // on the other; b2 at NaN; episode 2 started on its own file, then
        // the episode 1-3 file finished, then episode 3 started on its own.
        // User 3: both sources of b1 at the same instant; b2 past its end.
        "INSERT INTO playback_progress (id, user_id, file_id, position_secs, duration_secs, \
                                        completed, updated_at) VALUES \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000f1', 100, 7200, false, '2026-01-01T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000f2', 300, 7200, false, '2026-01-02T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000f3', -5, 0, false, '2026-01-03T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000f4', 1150, 1200, true, '2026-01-04T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
          '00000000-0000-0000-0000-0000000000f5', 10, 100, false, '2026-01-05T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f1', 7000, 7200, true, '2026-01-01T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f2', 20, 7200, false, '2026-01-06T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f3', 'NaN', 'Infinity', false, \
          '2026-01-07T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f7', 50, 1200, false, '2026-01-02T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f6', 3590, 3600, true, '2026-01-08T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
          '00000000-0000-0000-0000-0000000000f8', 30, 1200, false, '2026-01-09T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c3', \
          '00000000-0000-0000-0000-0000000000f1', 10, 7200, false, '2026-01-03T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c3', \
          '00000000-0000-0000-0000-0000000000f2', 20, 7200, false, '2026-01-03T00:00:00Z'), \
         (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c3', \
          '00000000-0000-0000-0000-0000000000f3', 500, 100, false, '2026-01-04T00:00:00Z')",
    ];
    for sql in seed {
        db.execute_unprepared(sql).await.expect("seed legacy rows");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies over existing progress");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text(
            "SELECT concat_ws(' ', right(user_id::text, 2), \
                              right(coalesce(movie_id, episode_id)::text, 2), \
                              coalesce(right(show_id::text, 2), '-'), \
                              coalesce(right(last_file_id::text, 2), '-'), \
                              position_secs::text, \
                              coalesce(duration_secs::text, '-'), completed::text, \
                              play_count::text, \
                              to_char(last_played_at AT TIME ZONE 'UTC', 'MM-DD'), \
                              coalesce(dismissed_at::text, '-')) AS v \
               FROM watch_state ORDER BY 1"
        )
        .await,
        vec![
            // Newest source wins the place and the file.
            "c1 b1 - f2 300 7200 false 0 01-02 -",
            // A negative position is the start; a zero duration is unknown.
            "c1 b2 - f3 0 - false 0 01-03 -",
            // An episode keys by itself and carries its show; finished is
            // played, at the start, one play.
            "c1 d3 d1 f4 0 1200 true 1 01-04 -",
            // Finished on one source, restarted on another: played, and
            // resuming the restart.
            "c2 b1 - f2 20 7200 true 1 01-06 -",
            // NaN and Infinity are no position and no duration.
            "c2 b2 - f3 0 - false 0 01-07 -",
            // The run's file keys by its first episode...
            "c2 d3 d1 f6 0 3600 true 1 01-08 -",
            // ...and plays the rest of the run: an episode started before
            // goes back to the start, played...
            "c2 d4 d1 f7 0 1200 true 1 01-08 -",
            // ...and one started since keeps its place, played.
            "c2 d5 d1 f8 30 1200 true 1 01-09 -",
            // A tie goes to the larger file id.
            "c3 b1 - f2 20 7200 false 0 01-03 -",
            // A position past the duration is the duration; the file is
            // missing, and the row is kept.
            "c3 b2 - f3 100 100 false 0 01-04 -",
        ],
        "one row per user and title; the titleless file's row is dropped"
    );
    assert!(
        text(
            "SELECT table_name::text AS v FROM information_schema.tables \
              WHERE table_schema = current_schema() AND table_name = 'playback_progress'"
        )
        .await
        .is_empty(),
        "playback_progress is gone"
    );
    for (sql, why) in [
        (
            "INSERT INTO watch_state (id, user_id, movie_id, episode_id, show_id, \
                                      last_played_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
              '00000000-0000-0000-0000-0000000000b1', '00000000-0000-0000-0000-0000000000d3', \
              '00000000-0000-0000-0000-0000000000d1', now())",
            "a row names one title",
        ),
        (
            "INSERT INTO watch_state (id, user_id, episode_id, last_played_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c2', \
              '00000000-0000-0000-0000-0000000000d3', now())",
            "an episode row carries its show",
        ),
        (
            "INSERT INTO watch_state (id, user_id, movie_id, last_played_at) VALUES \
             (gen_random_uuid(), '00000000-0000-0000-0000-0000000000c1', \
              '00000000-0000-0000-0000-0000000000b1', now())",
            "one row per user and movie",
        ),
        (
            "UPDATE watch_state SET position_secs = -1",
            "a position is never before the start",
        ),
        (
            "UPDATE watch_state SET duration_secs = 'NaN'",
            "a duration is a positive number",
        ),
    ] {
        assert!(db.execute_unprepared(sql).await.is_err(), "{why}");
    }

    // Purging a file keeps the state, without the file; deleting an episode
    // takes its state with it.
    db.execute_unprepared("DELETE FROM files WHERE id = '00000000-0000-0000-0000-0000000000f3'")
        .await
        .expect("purge a file");
    assert_eq!(
        text(
            "SELECT count(*)::text AS v FROM watch_state \
              WHERE movie_id = '00000000-0000-0000-0000-0000000000b2' AND last_file_id IS NULL"
        )
        .await,
        vec!["3"]
    );
    db.execute_unprepared(
        "DELETE FROM files WHERE id IN ('00000000-0000-0000-0000-0000000000f4', \
                                        '00000000-0000-0000-0000-0000000000f6'); \
         DELETE FROM episodes WHERE id = '00000000-0000-0000-0000-0000000000d3'",
    )
    .await
    .expect("delete an episode");
    assert_eq!(
        text(
            "SELECT count(*)::text AS v FROM watch_state \
              WHERE episode_id = '00000000-0000-0000-0000-0000000000d3'"
        )
        .await,
        vec!["0"]
    );

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert_eq!(
        text(
            "SELECT concat_ws(' ', right(user_id::text, 2), right(file_id::text, 2), \
                              position_secs::text, completed::text) AS v \
               FROM playback_progress ORDER BY 1"
        )
        .await,
        vec![
            "c1 f2 300 false",
            "c2 f2 20 true",
            "c2 f7 0 true",
            "c2 f8 30 true",
            "c3 f2 20 false",
        ],
        "each row goes back to the file it last played; one whose file is gone cannot"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");
    assert_eq!(
        text("SELECT count(*)::text AS v FROM watch_state").await,
        vec!["5"]
    );

    scoped.drop_schema().await.expect("drop schema");
}

/// Issue #233's migration: an existing file gains no part, a part sits only
/// on a movie file and is never below 1, and `down()` takes the column away
/// so `up()` can apply again.
#[tokio::test]
async fn the_movie_parts_migration_constrains_and_reverses() {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

    let scoped = ScopedSchema::create("movie_parts")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();

    let before_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == "m20261012_000001_movie_parts")
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(before_this_one as u32))
        .await
        .expect("every migration before this one applies");
    for sql in [
        "INSERT INTO libraries (id, name, root_path, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000a', 'lib', '/videos', now(), now())",
        "INSERT INTO movies (id, title, identity_key, created_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-00000000000b', 'Movie - CD1', 'movie cd1|2019', now(), now())",
        "INSERT INTO movie_entries (id, library_id, movie_id, edition, created_at) VALUES \
         ('00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-00000000000a', \
          '00000000-0000-0000-0000-00000000000b', NULL, now())",
        "INSERT INTO files (id, movie_entry_id, library_id, file_path, file_size, hash_xxh3, \
                            file_status, scanned_at, updated_at) VALUES \
         ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-000000000001', \
          '00000000-0000-0000-0000-00000000000a', '/videos/Movie (2019) - CD1.avi', 1, 1, \
          'known', now(), now()), \
         ('00000000-0000-0000-0000-0000000000f2', NULL, \
          '00000000-0000-0000-0000-00000000000a', '/videos/unknown.mkv', 1, 2, \
          'unknown', now(), now())",
    ] {
        db.execute_unprepared(sql).await.expect("seed rows");
    }
    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("this migration applies over existing rows");

    let text = |sql: &'static str| async move {
        db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
            .await
            .expect("query")
            .into_iter()
            .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
            .collect::<Vec<String>>()
    };
    assert_eq!(
        text("SELECT coalesce(part_number::text, 'none') AS v FROM files ORDER BY id").await,
        vec!["none", "none"],
        "an existing file has no part until it is reclassified"
    );
    db.execute_unprepared(
        "UPDATE files SET part_number = 1 WHERE id = '00000000-0000-0000-0000-0000000000f1'",
    )
    .await
    .expect("a movie file takes a part");
    for (sql, why) in [
        (
            "UPDATE files SET part_number = 0 WHERE id = '00000000-0000-0000-0000-0000000000f1'",
            "no part zero",
        ),
        (
            "UPDATE files SET part_number = 1 WHERE id = '00000000-0000-0000-0000-0000000000f2'",
            "a file that is no movie's has no part",
        ),
    ] {
        assert!(db.execute_unprepared(sql).await.is_err(), "{why}");
    }

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert!(
        text(
            "SELECT column_name::text AS v FROM information_schema.columns \
              WHERE table_schema = current_schema() AND table_name = 'files' \
                AND column_name = 'part_number'"
        )
        .await
        .is_empty(),
        "down() drops the column"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Applies every registered migration before `name`, so the next `up` of one
/// step applies `name` itself.
async fn up_to_just_before(db: &sea_orm_migration::sea_orm::DatabaseConnection, name: &str) {
    let before_this_one = beam_migration::Migrator::migrations()
        .iter()
        .position(|m| m.name() == name)
        .expect("the migration is registered");
    up_all_or_nothing::<beam_migration::Migrator, _>(
        db,
        Some(<u32 as TryFrom<usize>>::try_from(before_this_one).expect("few migrations")),
    )
    .await
    .expect("every migration before this one applies");
}

/// The values of the text column `v` that `sql` returns.
async fn text_rows(db: &sea_orm_migration::sea_orm::DatabaseConnection, sql: &str) -> Vec<String> {
    use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};
    db.query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .expect("query")
        .into_iter()
        .map(|row| row.try_get::<String>("", "v").expect("a text column v"))
        .collect()
}

/// The ADR-0003 cutover: an account never linked to an OIDC identity is
/// deleted, a survivor without a display name takes its username, the OIDC
/// columns become required and the password columns go. `down()` brings the
/// password columns back (empty) and relaxes the constraints, and `up()`
/// applies again over that.
#[tokio::test]
async fn the_oidc_only_migration_deletes_unlinked_accounts_and_backfills_names() {
    use sea_orm_migration::sea_orm::ConnectionTrait;

    const MIGRATION: &str = "m20260706_000001_users_oidc_only";
    let scoped = ScopedSchema::create("users_oidc_only")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();
    up_to_just_before(db, MIGRATION).await;

    // (id suffix, username, issuer, subject, display name): two linked
    // accounts, one with a display name and one without, and two that were
    // only ever half linked.
    for (id, username, issuer, subject, display_name) in [
        ("01", "named", "'https://idp'", "'sub-1'", "'Named Person'"),
        ("02", "unnamed", "'https://idp'", "'sub-2'", "NULL"),
        ("03", "no_issuer", "NULL", "'sub-3'", "'No Issuer'"),
        ("04", "no_subject", "'https://idp'", "NULL", "NULL"),
    ] {
        db.execute_unprepared(&format!(
            "INSERT INTO users (id, username, email, password_hash, is_admin, created_at, \
                                updated_at, oidc_issuer, oidc_subject, display_name) VALUES \
             ('00000000-0000-0000-0000-0000000000{id}', '{username}', '{username}@example.com', \
              'hash', false, now(), now(), {issuer}, {subject}, {display_name})"
        ))
        .await
        .expect("seed a pre-cutover account");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies");

    assert_eq!(
        text_rows(
            db,
            "SELECT id::text || ' ' || display_name AS v FROM users ORDER BY id"
        )
        .await,
        vec![
            "00000000-0000-0000-0000-000000000001 Named Person",
            "00000000-0000-0000-0000-000000000002 unnamed",
        ],
        "only linked accounts survive; a missing display name is the username"
    );
    let password_columns = "SELECT column_name::text AS v FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'users' \
           AND column_name IN ('username', 'password_hash') ORDER BY column_name";
    assert!(
        text_rows(db, password_columns).await.is_empty(),
        "the password columns are gone"
    );
    let required = "SELECT column_name::text || ' ' || is_nullable::text AS v \
         FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'users' \
           AND column_name IN ('oidc_issuer', 'oidc_subject', 'display_name') \
         ORDER BY column_name";
    assert_eq!(
        text_rows(db, required).await,
        vec!["display_name NO", "oidc_issuer NO", "oidc_subject NO"],
        "the OIDC identity and display name are required"
    );

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert_eq!(
        text_rows(db, password_columns).await,
        vec!["password_hash", "username"],
        "down() restores the password columns"
    );
    assert_eq!(
        text_rows(db, required).await,
        vec!["display_name YES", "oidc_issuer YES", "oidc_subject YES"],
        "down() relaxes the OIDC columns"
    );
    assert_eq!(
        text_rows(
            db,
            "SELECT username || '|' || password_hash AS v FROM users ORDER BY id"
        )
        .await,
        vec!["|", "|"],
        "the restored columns are empty: a deleted password cannot come back"
    );
    up_all_or_nothing::<beam_migration::Migrator, _>(db, None)
        .await
        .expect("the migration reapplies over the rolled-back schema");

    scoped.drop_schema().await.expect("drop schema");
}

/// Postgres cannot drop an enum value, so this migration's `down()` is a
/// no-op on the schema: `enrichment` stays a category. What it must still do
/// is leave the ledger able to apply the migration again -- which the
/// `IF NOT EXISTS` in `up()` makes safe over the value that stayed.
#[tokio::test]
async fn the_enrichment_category_migration_has_a_no_op_down_that_reapplies() {
    const MIGRATION: &str = "m20260704_000004_add_enrichment_admin_log_category";
    let scoped = ScopedSchema::create("enrichment_category")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();
    up_to_just_before(db, MIGRATION).await;

    let categories = "SELECT e.enumlabel::text AS v FROM pg_enum e \
         JOIN pg_type t ON t.oid = e.enumtypid \
         JOIN pg_namespace n ON n.oid = t.typnamespace \
         WHERE t.typname = 'admin_log_category' AND n.nspname = current_schema() \
         ORDER BY e.enumsortorder";
    let recorded =
        format!("SELECT version AS v FROM seaql_migrations WHERE version = '{MIGRATION}'");
    assert_eq!(
        text_rows(db, categories).await,
        vec!["library_scan", "system", "auth"]
    );

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies");
    let with_enrichment = vec!["library_scan", "system", "auth", "enrichment"];
    assert_eq!(text_rows(db, categories).await, with_enrichment);

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the no-op down succeeds");
    assert_eq!(
        text_rows(db, categories).await,
        with_enrichment,
        "down() leaves the value: Postgres has no DROP VALUE"
    );
    assert!(
        text_rows(db, &recorded).await.is_empty(),
        "down() still takes the migration off the ledger"
    );

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("up() reapplies over the value that stayed");
    assert_eq!(text_rows(db, categories).await, with_enrichment);
    assert_eq!(text_rows(db, &recorded).await, vec![MIGRATION]);

    scoped.drop_schema().await.expect("drop schema");
}

/// The watchlist and favourites go, entries and all, and nothing else does
/// (issue #723): the title, the user and the collections the same earlier
/// migration created stay. `down()` brings the table back empty and as it
/// was, down to its constraints and indexes.
#[tokio::test]
async fn the_user_lists_migration_drops_entries_and_reverses_to_an_empty_table() {
    use sea_orm_migration::sea_orm::ConnectionTrait;

    const MIGRATION: &str = "m20261229_000001_drop_user_lists";
    let scoped = ScopedSchema::create("drop_user_lists")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();
    up_to_just_before(db, MIGRATION).await;
    db.execute_unprepared(
        "INSERT INTO users (id, oidc_issuer, oidc_subject, display_name, created_at, updated_at) \
         VALUES ('00000000-0000-0000-0000-000000000001', 'https://idp', 'alice', 'Alice', now(), now()); \
         INSERT INTO movies (id, title, created_at, updated_at) \
         VALUES ('00000000-0000-0000-0000-000000000002', 'Heat', now(), now()); \
         INSERT INTO collections (id, external_ref, name, created_at, updated_at) \
         VALUES ('00000000-0000-0000-0000-000000000003', 'tmdb:1', 'Heat Collection', now(), now()); \
         INSERT INTO collection_movies (movie_id, collection_id) \
         VALUES ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000003'); \
         INSERT INTO user_list_entries (id, user_id, list, movie_id, added_at) \
         VALUES ('00000000-0000-0000-0000-000000000004', '00000000-0000-0000-0000-000000000001', \
                 'watchlist', '00000000-0000-0000-0000-000000000002', now())",
    )
    .await
    .expect("seed a list entry");
    // Constraints and indexes as Postgres spells them, so the two tables are
    // compared by what they are rather than by how each was written.
    let shape = "SELECT conname::text || ' ' || pg_get_constraintdef(oid) AS v FROM pg_constraint \
          WHERE conrelid = to_regclass('user_list_entries') \
         UNION ALL SELECT replace(indexdef, current_schema() || '.', '') FROM pg_indexes \
          WHERE schemaname = current_schema() AND tablename = 'user_list_entries' ORDER BY v";
    let before = text_rows(db, shape).await;
    assert!(!before.is_empty(), "the table is there before");

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies over saved entries");
    assert!(text_rows(db, shape).await.is_empty(), "the table is gone");
    assert_eq!(
        text_rows(
            db,
            "SELECT concat_ws('|', u.display_name, m.title, c.name) AS v \
               FROM users u, movies m \
               JOIN collection_movies cm ON cm.movie_id = m.id \
               JOIN collections c ON c.id = cm.collection_id",
        )
        .await,
        ["Alice|Heat|Heat Collection"],
        "the user, the title and its collection stay"
    );

    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration rolls back");
    assert_eq!(text_rows(db, shape).await, before, "as it was");
    assert!(
        text_rows(db, "SELECT id::text AS v FROM user_list_entries")
            .await
            .is_empty(),
        "deleted entries do not come back"
    );

    scoped.drop_schema().await.expect("drop schema");
}

/// Links made before positions were synced exchange them by comparing every
/// title again, and what already waits for Stacks stays as it is. `down()`
/// keeps that too, and drops the positions the old schema has no place for.
#[tokio::test]
async fn the_stacks_positions_migration_compares_every_title_again_and_reverses() {
    use sea_orm_migration::sea_orm::ConnectionTrait;

    let scoped = ScopedSchema::create("stacks_positions")
        .await
        .expect("create schema");
    let db = scoped.db();
    let db = db.as_ref();
    up_to_just_before(db, "m20270102_000002_stacks_positions").await;

    let id = |n: u32| format!("'00000000-0000-0000-0000-{n:012}'");
    let (user, movie, link) = (id(1), id(2), id(3));
    for seed in [
        format!(
            "INSERT INTO users (id, display_name, is_admin, oidc_issuer, oidc_subject, \
                                created_at, updated_at) \
             VALUES ({user}, 'one', false, 'iss', 'one', now(), now())"
        ),
        format!(
            "INSERT INTO movies (id, title, identity_key, created_at, updated_at) \
             VALUES ({movie}, 'One', 'one|', now(), now())"
        ),
        format!(
            "INSERT INTO stacks_links (id, user_id, account_id, account_name, linked_at) \
             VALUES ({link}, {user}, 'a', 'Ada', now())"
        ),
        format!(
            "INSERT INTO stacks_outbox (link_id, movie_id, at, is_play) \
             VALUES ({link}, {movie}, now(), false)"
        ),
        format!(
            "INSERT INTO stacks_asked_titles (link_id, movie_id, named) \
             VALUES ({link}, {movie}, '1')"
        ),
    ] {
        db.execute_unprepared(&seed).await.expect("seed");
    }

    up_all_or_nothing::<beam_migration::Migrator, _>(db, Some(1))
        .await
        .expect("the migration applies");
    let asked = "SELECT named AS v FROM stacks_asked_titles";
    assert_eq!(text_rows(db, asked).await, Vec::<String>::new());
    let waiting = "SELECT concat(is_play, is_progress, not_before) AS v FROM stacks_outbox";
    assert_eq!(text_rows(db, waiting).await, ["ff"]);

    for refused in [
        // A position always has a time it waits for, and nothing else has one.
        format!(
            "INSERT INTO stacks_outbox (link_id, movie_id, at, is_play, is_progress) \
             VALUES ({link}, {movie}, now(), false, true)"
        ),
        "UPDATE stacks_outbox SET not_before = now()".to_owned(),
        "UPDATE stacks_outbox SET position_ms = 1".to_owned(),
        format!("INSERT INTO stacks_title_changes (link_id, movie_id) VALUES ({link}, {movie})"),
    ] {
        let result = db.execute_unprepared(&refused).await;
        assert!(result.is_err(), "{refused}");
    }

    for seed in [
        format!(
            "INSERT INTO stacks_outbox (link_id, movie_id, at, is_play, is_progress, \
                                        position_ms, not_before) \
             VALUES ({link}, {movie}, now(), false, true, 1, now())"
        ),
        format!(
            "INSERT INTO stacks_title_changes (link_id, movie_id, cleared_at) \
             VALUES ({link}, {movie}, now())"
        ),
    ] {
        db.execute_unprepared(&seed).await.expect("seed a position");
    }
    beam_migration::Migrator::down(db, Some(1))
        .await
        .expect("the migration reverses");
    let waiting = "SELECT is_play::text AS v FROM stacks_outbox";
    assert_eq!(text_rows(db, waiting).await, ["false"]);
    let changes = "SELECT link_id::text AS v FROM stacks_title_changes";
    assert_eq!(text_rows(db, changes).await, Vec::<String>::new());
}
