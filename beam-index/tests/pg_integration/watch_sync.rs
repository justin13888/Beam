//! The shared `WatchSyncRepository` contract (issues #726 and #727), run against real
//! SQL: the outbox written in the transactions of the repositories that feed
//! it, and the locks that keep a play and a new link from missing each other.
//!
//! The titles to ask for are any that exist, so each test owns a migrated
//! schema.

use std::sync::Arc;

use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DbBackend, EntityTrait, Set, Statement, TransactionTrait,
};
use uuid::Uuid as FixtureUuid;

use beam_domain::models::watch_state::WatchTarget as FixtureTarget;
use beam_domain::repositories::{
    MovieRepository, ShowRepository, StacksLinkRepository, WatchStateRepository,
    WatchSyncRepository,
};
use beam_domain::services::TestClock;
use beam_index::repositories::{
    SqlMovieRepository, SqlShowRepository, SqlStacksLinkRepository, SqlWatchStateRepository,
    SqlWatchSyncRepository,
};
use beam_test_support::postgres::ScopedSchema;
use beam_test_support::seed;

struct PgFixture {
    // Held so the schema outlives the repositories that use it.
    schema: ScopedSchema,
    sync: SqlWatchSyncRepository,
    watch: Arc<SqlWatchStateRepository>,
    links: Arc<SqlStacksLinkRepository>,
    movies: SqlMovieRepository,
    shows: SqlShowRepository,
    clock: Arc<TestClock>,
}

#[async_trait::async_trait]
impl WatchSyncFixture for PgFixture {
    fn sync(&self) -> &dyn WatchSyncRepository {
        &self.sync
    }

    fn watch(&self) -> &dyn WatchStateRepository {
        self.watch.as_ref()
    }

    fn links(&self) -> &dyn StacksLinkRepository {
        self.links.as_ref()
    }

    fn movies(&self) -> &dyn MovieRepository {
        &self.movies
    }

    fn shows(&self) -> &dyn ShowRepository {
        &self.shows
    }

    fn clock(&self) -> &TestClock {
        &self.clock
    }

    async fn new_session(&self) -> (FixtureUuid, FixtureUuid) {
        let db = self.schema.db();
        let user = seed::user(&db).await.expect("seed a user");
        let id = FixtureUuid::new_v4();
        let now = self.clock.now().fixed_offset();
        beam_entity::session::ActiveModel {
            id: Set(id),
            user_id: Set(user),
            token_hash: Set(id.to_string()),
            device_hash: Set(String::new()),
            name: Set("a browser".to_owned()),
            provider_session: Set(None),
            ip: Set("127.0.0.1".to_owned()),
            created_at: Set(now),
            last_active: Set(now),
            idle_expires_at: Set(now),
            absolute_expires_at: Set(now),
        }
        .insert(db.as_ref())
        .await
        .expect("seed a session");
        (user, id)
    }

    async fn new_file(&self) -> FixtureUuid {
        seed::file(&self.schema.db()).await.expect("seed a file")
    }
}

async fn setup() -> PgFixture {
    // Left behind on purpose: the fixture cannot await a drop, and the next
    // run's `migrate_once` sweeps every `beam_test_*` schema.
    let schema = ScopedSchema::create_migrated("watch_sync_contract")
        .await
        .expect("create a migrated schema");
    let db = schema.db();
    let clock = Arc::new(TestClock::starting_at(
        chrono::DateTime::from_timestamp(1_700_000_000, 0).expect("valid instant"),
    ));
    PgFixture {
        sync: SqlWatchSyncRepository::new(db.clone()),
        watch: Arc::new(SqlWatchStateRepository::with_clock(
            db.clone(),
            clock.clone(),
        )),
        links: Arc::new(SqlStacksLinkRepository::new(db.clone())),
        movies: SqlMovieRepository::new(db.clone()),
        shows: SqlShowRepository::new(db),
        schema,
        clock,
    }
}

beam_domain::watch_sync_repository_contract!(setup);

/// A title that is gone has no history here, and nothing is left to send of
/// it.
#[tokio::test]
async fn what_waits_goes_with_its_title() {
    let fixture = setup().await;
    let ada = fixture.new_session().await;
    let link = linked(&fixture, ada).await;
    let movie = new_movie(&fixture, None).await;
    fixture.watch().mark_played(ada.0, &[movie]).await.unwrap();
    assert_eq!(waiting(&fixture, link).await.len(), 1);

    let FixtureTarget::Movie { movie_id } = movie else {
        panic!("a movie");
    };
    beam_entity::Movie::delete_by_id(movie_id)
        .exec(fixture.schema.db().as_ref())
        .await
        .unwrap();
    assert_eq!(waiting(&fixture, link).await, []);
}

/// A file can be purged while a position in it waits. The position stays, and
/// is told without it.
#[tokio::test]
async fn a_position_outlives_its_file() {
    let fixture = setup().await;
    let ada = fixture.new_session().await;
    let link = linked(&fixture, ada).await;
    let movie = new_movie(&fixture, None).await;
    let at = fixture.clock.now();
    let file = report(&fixture, ada.0, movie, 40.0).await;
    beam_entity::Files::delete_by_id(file)
        .exec(fixture.schema.db().as_ref())
        .await
        .unwrap();
    later(&fixture);
    let position = WatchPosition {
        file_id: None,
        position_ms: 40_000,
        duration_ms: Some(100_000),
    };
    let expected = [(movie, at, WatchChange::Progress(Some(position)))];
    assert_eq!(waiting(&fixture, link).await, expected);
}

/// Two episodes the indexer finds to be one: the one that goes takes nothing
/// that waits with it.
#[tokio::test]
async fn what_waits_survives_an_episode_rehomed_onto_another() {
    let fixture = setup().await;
    let ada = fixture.new_session().await;
    let link = linked(&fixture, ada).await;
    let (_, episodes) = new_episodes(&fixture, 2).await;
    let [
        FixtureTarget::Episode { episode_id, .. },
        FixtureTarget::Episode { .. },
    ] = episodes[..]
    else {
        panic!("two episodes");
    };
    fixture
        .watch()
        .mark_played(ada.0, &episodes[..1])
        .await
        .unwrap();

    let home = fixture.shows().rehome_episode(episode_id, 1, 2).await;
    assert!(home.unwrap().is_some());
    let titles: Vec<_> = waiting(&fixture, link)
        .await
        .into_iter()
        .map(|(title, _, _)| title)
        .collect();
    assert_eq!(titles, episodes[1..]);
}

/// Why both take the user's row first. Of a play and a link made at once, the
/// play is either in the history the link starts with or an event of its own:
/// never neither, and never both.
#[tokio::test]
async fn a_play_made_while_a_link_is_made_is_sent_once() {
    let fixture = setup().await;
    for _ in 0..8 {
        let ada = fixture.new_session().await;
        let movie = new_movie(&fixture, None).await;
        let link = FixtureUuid::new_v4();
        let now = fixture.clock.now();
        let until = now + TimeDelta::minutes(10);
        let pairing = NewStacksPairing {
            user_id: ada.0,
            session_id: ada.1,
            code_hash: link.to_string(),
            expires_at: until,
        };
        let account = StacksAccount {
            id: link.to_string(),
            name: "Ada".to_owned(),
        };
        let redeemed = RedeemedPairing { link, account };
        let links = fixture.links.clone();
        links.begin_pairing(pairing, now).await.unwrap();
        let code = link.to_string();
        links.redeem(&code, redeemed, now, until).await.unwrap();

        let watch = fixture.watch.clone();
        let marking = tokio::spawn(async move { watch.mark_played(ada.0, &[movie]).await });
        let linking = tokio::spawn(async move { links.activate(link, now).await });
        marking.await.unwrap().unwrap();
        assert!(linking.await.unwrap().unwrap());
        assert_eq!(waiting(&fixture, link).await.len(), 1);
    }
}

/// Plays and merges of one title wait for each other and never deadlock,
/// because a merge, like a play, has nothing locked before it has the user.
#[tokio::test]
async fn a_merge_waits_for_a_play_with_nothing_the_play_needs() {
    let fixture = setup().await;
    let ada = fixture.new_session().await;
    linked(&fixture, ada).await;
    for rehomed in [false, true] {
        let (_, episodes) = new_episodes(&fixture, 2).await;
        let (from, to) = (episodes[0], episodes[1]);
        let FixtureTarget::Episode { episode_id, .. } = from else {
            panic!("an episode");
        };
        fixture.watch().mark_played(ada.0, &[from]).await.unwrap();

        let db = fixture.schema.db();
        let play = db.begin().await.unwrap();
        let run = async |sql: &str, id: FixtureUuid| {
            let statement = Statement::from_sql_and_values(DbBackend::Postgres, sql, [id.into()]);
            play.query_all_raw(statement).await.unwrap().len()
        };
        run("SELECT FROM users WHERE id = $1 FOR NO KEY UPDATE", ada.0).await;

        let (watch, shows) = (fixture.watch.clone(), SqlShowRepository::new(db.clone()));
        let merge = tokio::spawn(async move {
            if rehomed {
                let home = shows.rehome_episode(episode_id, 1, 2).await;
                home.map(|home| assert!(home.is_some()))
            } else {
                watch.carry(from, to).await
            }
        });
        let blocked = "SELECT FROM pg_stat_activity \
                        WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid)) AND $1::uuid IS NOT NULL";
        while run(blocked, ada.0).await == 0 {
            assert!(!merge.is_finished(), "the merge did not wait for the user");
        }

        // `NOWAIT` fails where the merge already has the row.
        let state = "SELECT FROM watch_state WHERE episode_id = $1 FOR UPDATE NOWAIT";
        assert_eq!(run(state, episode_id).await, 1);
        let changed = "SELECT FROM stacks_title_changes WHERE episode_id = $1 FOR UPDATE NOWAIT";
        assert_eq!(run(changed, episode_id).await, 1);
        let title = "SELECT FROM episodes WHERE id = $1 FOR KEY SHARE NOWAIT";
        assert_eq!(run(title, episode_id).await, 1);
        play.commit().await.unwrap();
        merge.await.unwrap().unwrap();
        assert_eq!(plays(&fixture, ada.0, to).await, 1);
    }
}
