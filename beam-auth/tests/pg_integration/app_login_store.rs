//! The shared `AppLoginStore` contract, run against real SQL, and the one thing
//! only a real Postgres can show: concurrent exchanges of one code.

use std::sync::Arc;

use beam_auth::utils::app_login_store::{AppLoginStore, SqlAppLoginStore};
use beam_auth::utils::contract::fixture::AppLoginStoreFixture;
use beam_domain::services::TestClock;
use beam_test_support::{postgres::ScopedSchema, seed};

/// Each instantiation gets its own migrated schema, for the reason the
/// `DeviceAuthStore` fixture gives: storing a sign-in sweeps the expired ones.
struct PgFixture {
    store: SqlAppLoginStore,
    clock: Arc<TestClock>,
    db: Arc<sea_orm::DatabaseConnection>,
    // Kept alive for the fixture's lifetime; the schema is swept at the start
    // of the next run (see `drop_stale_scoped_schemas`).
    _schema: ScopedSchema,
}

#[async_trait::async_trait]
impl AppLoginStoreFixture for PgFixture {
    fn store(&self) -> &dyn AppLoginStore {
        &self.store
    }

    fn clock(&self) -> &TestClock {
        &self.clock
    }

    async fn new_user(&self) -> uuid::Uuid {
        seed::user(&self.db).await.expect("seed a user row")
    }
}

async fn setup() -> PgFixture {
    let schema = ScopedSchema::create_migrated("app_logins")
        .await
        .expect("a private migrated schema");
    let db = schema.db();
    let clock = Arc::new(TestClock::starting_at(
        chrono::DateTime::from_timestamp(1_700_000_000, 0).expect("valid instant"),
    ));
    PgFixture {
        store: SqlAppLoginStore::with_clock(db.clone(), clock.clone()),
        clock,
        db,
        _schema: schema,
    }
}

// The contract brings `Stage` and its own builders into scope for the test
// below as well.
beam_auth::app_login_store_contract!(setup);

#[tokio::test]
async fn concurrent_exchanges_of_one_code_have_exactly_one_winner() {
    let fixture = setup().await;
    let login = login(fixture.new_user().await);
    let code = secret();
    fixture
        .store
        .create(Stage::Code, &code, &login, TTL)
        .await
        .unwrap();

    let store = Arc::new(fixture.store);
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let store = store.clone();
        let code = code.clone();
        tasks.push(tokio::spawn(async move {
            store.consume(Stage::Code, &code).await
        }));
    }

    let mut winners = 0;
    for task in tasks {
        if task.await.unwrap().unwrap().is_some() {
            winners += 1;
        }
    }
    assert_eq!(winners, 1, "one code, one session");
}
