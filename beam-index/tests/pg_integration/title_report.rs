//! The shared `TitleReportRepository` contract (issue #753), run against real
//! SQL: the upsert on each kind's unique index, the `CHECK`s taking every
//! reason the domain has, and keyset pages.
//!
//! Listing and counting are global, so each test owns a migrated schema.

use std::sync::Arc;

use sea_orm::{ConnectionTrait, EntityTrait};
use uuid::Uuid as FixtureUuid;

use beam_domain::services::TestClock;
use beam_index::repositories::SqlTitleReportRepository;
use beam_test_support::postgres::ScopedSchema;
use beam_test_support::seed;

struct PgFixture {
    // Held so the schema outlives the repository that uses it.
    schema: ScopedSchema,
    repo: SqlTitleReportRepository,
    clock: Arc<TestClock>,
}

#[async_trait::async_trait]
impl beam_domain::repositories::contract::fixture::TitleReportFixture for PgFixture {
    fn repo(&self) -> &dyn beam_domain::repositories::TitleReportRepository {
        &self.repo
    }

    fn clock(&self) -> &TestClock {
        &self.clock
    }

    async fn new_user(&self) -> FixtureUuid {
        seed::user(&self.schema.db()).await.expect("seed a user")
    }

    async fn new_movie(&self) -> FixtureUuid {
        seed::movie(&self.schema.db()).await.expect("seed a movie")
    }

    async fn new_show(&self) -> FixtureUuid {
        seed::show(&self.schema.db()).await.expect("seed a show")
    }
}

async fn setup() -> PgFixture {
    // Left behind on purpose: the fixture cannot await a drop, and the next
    // run's `migrate_once` sweeps every `beam_test_*` schema.
    let schema = ScopedSchema::create_migrated("title_report_contract")
        .await
        .expect("create a migrated schema");
    let clock = Arc::new(TestClock::starting_at(
        chrono::DateTime::from_timestamp(1_900_000_000, 0).unwrap(),
    ));
    PgFixture {
        repo: SqlTitleReportRepository::with_clock(schema.db(), clock.clone()),
        clock,
        schema,
    }
}

beam_domain::title_report_repository_contract!(setup);

#[tokio::test]
async fn a_report_goes_with_its_user_and_with_its_title() {
    let fixture = setup().await;
    let db = fixture.schema.db();
    let (staying, leaving) = (fixture.new_user().await, fixture.new_user().await);
    let (movie, show, kept) = (
        fixture.new_movie().await,
        fixture.new_show().await,
        fixture.new_movie().await,
    );
    for (user, title) in [
        (staying, TitleRef::Movie(movie)),
        (staying, TitleRef::Show(show)),
        (staying, TitleRef::Movie(kept)),
        (leaving, TitleRef::Movie(kept)),
    ] {
        fixture
            .repo
            .file(report(user, title, TitleReportReason::Other))
            .await
            .unwrap();
    }

    beam_entity::Movie::delete_by_id(movie)
        .exec(db.as_ref())
        .await
        .unwrap();
    beam_entity::Show::delete_by_id(show)
        .exec(db.as_ref())
        .await
        .unwrap();
    beam_entity::User::delete_by_id(leaving)
        .exec(db.as_ref())
        .await
        .unwrap();

    let left = all(&fixture.repo).await;
    assert_eq!(left.len(), 1);
    assert_eq!(
        (left[0].user_id, left[0].title),
        (staying, TitleRef::Movie(kept))
    );
}

/// The table refuses what the domain never stores.
#[tokio::test]
async fn the_table_refuses_what_no_report_holds() {
    let fixture = setup().await;
    let db = fixture.schema.db();
    let user = fixture.new_user().await;
    let movie = format!("'{}'", fixture.new_movie().await);
    let show = format!("'{}'", fixture.new_show().await);
    for (values, constraint) in [
        (
            format!("{movie}, {show}, 'other', NULL"),
            "title_reports_one_title",
        ),
        (
            "NULL, NULL, 'other', NULL".to_string(),
            "title_reports_one_title",
        ),
        (
            format!("{movie}, NULL, 'dull', NULL"),
            "title_reports_reason",
        ),
        (
            format!("{movie}, NULL, 'other', repeat('x', 1001)"),
            "title_reports_note",
        ),
    ] {
        let insert = format!(
            "INSERT INTO title_reports (id, user_id, movie_id, show_id, reason, note, reported_at) \
             VALUES (gen_random_uuid(), '{user}', {values}, now())"
        );
        let refused = db.execute_unprepared(&insert).await.unwrap_err();
        assert!(refused.to_string().contains(constraint), "{refused}");
    }
}
