//! The shared `StacksLinkRepository` contract (issue #725), run against real
//! SQL: the guarded update that spends a code, and the unique indexes that
//! hold a user and a Stacks account to one active link.
//!
//! The ended links and the expired pairings are global, so each test owns a
//! migrated schema.

use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use uuid::Uuid as FixtureUuid;

use beam_index::repositories::SqlStacksLinkRepository;
use beam_test_support::postgres::ScopedSchema;
use beam_test_support::seed;

struct PgFixture {
    // Held so the schema outlives the repository that uses it.
    schema: ScopedSchema,
    repo: SqlStacksLinkRepository,
}

#[async_trait::async_trait]
impl StacksLinkFixture for PgFixture {
    fn repo(&self) -> &dyn beam_domain::repositories::StacksLinkRepository {
        &self.repo
    }

    async fn new_session(&self) -> (FixtureUuid, FixtureUuid) {
        let db = self.schema.db();
        let user = seed::user(&db).await.expect("seed a user");
        let id = FixtureUuid::new_v4();
        let now = at(0).fixed_offset();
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
}

async fn setup() -> PgFixture {
    // Left behind on purpose: the fixture cannot await a drop, and the next
    // run's `migrate_once` sweeps every `beam_test_*` schema.
    let schema = ScopedSchema::create_migrated("stacks_link_contract")
        .await
        .expect("create a migrated schema");
    PgFixture {
        repo: SqlStacksLinkRepository::new(schema.db()),
        schema,
    }
}

beam_domain::stacks_link_repository_contract!(setup);

/// Signing out, or being signed out, leaves nobody who could complete it.
#[tokio::test]
async fn a_pairing_goes_with_its_session_and_a_link_does_not() {
    let fixture = setup().await;
    let repo = fixture.repo();
    let (one, two) = (fixture.new_session().await, fixture.new_session().await);
    begun(repo, one, "code").await;
    let link = linked(repo, two, "ada").await;
    for (_, session) in [one, two] {
        beam_entity::Session::delete_by_id(session)
            .exec(fixture.schema.db().as_ref())
            .await
            .unwrap();
    }
    assert_eq!(repo.pairing_by_code("code").await.unwrap(), None);
    assert!(repo.find(link).await.unwrap().is_some());
}
