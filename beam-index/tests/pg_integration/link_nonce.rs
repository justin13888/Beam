//! The shared `LinkNonceRepository` contract, run against real SQL: the
//! conflict on the primary key is what refuses a replay (issue #724).

use beam_index::repositories::SqlLinkNonceRepository;
use beam_test_support::postgres;

async fn setup() -> SqlLinkNonceRepository {
    SqlLinkNonceRepository::new(postgres::connection().await)
}

beam_domain::link_nonce_repository_contract!(setup);
