/// Behavioural contract for [`crate::repositories::UploadLimitsRepository`]
/// (issue #691).
///
/// One test, because the store holds one record: over a shared database,
/// several would read each other's.
///
/// `$setup` names an `async fn() -> impl UploadLimitsRepository`.
#[macro_export]
macro_rules! upload_limits_repository_contract {
    ($setup:path) => {
        #[tokio::test]
        async fn limits_read_back_as_set_until_they_are_cleared() {
            use $crate::models::upload_limits::{UploadLimits, UploadRate};
            use $crate::repositories::UploadLimitsRepository as _;

            let repo = $setup().await;
            repo.clear().await.unwrap();
            assert_eq!(repo.find().await.unwrap(), None);

            let rate = |kbps| Some(UploadRate::from_kbps(kbps).unwrap());
            for limits in [
                UploadLimits {
                    server: rate(UploadRate::MAX_KBPS),
                    per_user: rate(UploadRate::MIN_KBPS),
                },
                UploadLimits {
                    server: None,
                    per_user: rate(8_000),
                },
                // Set to no limit, which is not the same as not set.
                UploadLimits::default(),
            ] {
                repo.replace(limits).await.unwrap();
                assert_eq!(repo.find().await.unwrap(), Some(limits));
            }

            repo.clear().await.unwrap();
            repo.clear().await.unwrap();
            assert_eq!(repo.find().await.unwrap(), None);
        }
    };
}
