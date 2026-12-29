use async_trait::async_trait;
use sea_orm::DbErr;

use crate::models::upload_limits::UploadLimits;

/// The upload limits an administrator set, which replace the ones the server
/// was configured with (issue #691).
#[async_trait]
pub trait UploadLimitsRepository: Send + Sync + std::fmt::Debug {
    /// `None` when no administrator set any. Limits set to none at all are
    /// still set.
    async fn find(&self) -> Result<Option<UploadLimits>, DbErr>;

    async fn replace(&self, limits: UploadLimits) -> Result<(), DbErr>;

    /// Forgets what was set. Does nothing when nothing was.
    async fn clear(&self) -> Result<(), DbErr>;
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use super::*;
    use parking_lot::RwLock;

    #[derive(Debug, Default)]
    pub struct InMemoryUploadLimitsRepository(RwLock<Option<UploadLimits>>);

    #[async_trait]
    impl UploadLimitsRepository for InMemoryUploadLimitsRepository {
        async fn find(&self) -> Result<Option<UploadLimits>, DbErr> {
            Ok(*self.0.read())
        }

        async fn replace(&self, limits: UploadLimits) -> Result<(), DbErr> {
            *self.0.write() = Some(limits);
            Ok(())
        }

        async fn clear(&self) -> Result<(), DbErr> {
            *self.0.write() = None;
            Ok(())
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    async fn setup() -> super::in_memory::InMemoryUploadLimitsRepository {
        super::in_memory::InMemoryUploadLimitsRepository::default()
    }

    crate::upload_limits_repository_contract!(setup);
}
