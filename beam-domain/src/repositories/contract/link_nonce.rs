/// Behavioural contract for [`crate::repositories::LinkNonceRepository`]
/// (issue #724).
///
/// Each test signs as servers of its own, and expires nonces in a decade of
/// its own, so that several share one database.
///
/// `$setup` names an `async fn() -> impl LinkNonceRepository`.
#[macro_export]
macro_rules! link_nonce_repository_contract {
    ($setup:path) => {
        #[tokio::test]
        async fn a_nonce_is_spent_once_per_server() {
            use $crate::repositories::LinkNonceRepository as _;

            let repo = $setup().await;
            let later = chrono::DateTime::from_timestamp(4_000_000_000, 0).unwrap();
            let [one, other] = [(); 2].map(|()| uuid::Uuid::new_v4().to_string());
            assert!(repo.spend(&one, "nonce", later).await.unwrap());
            assert!(!repo.spend(&one, "nonce", later).await.unwrap());
            // Another lifetime does not make it another nonce.
            let much_later = later + chrono::Duration::days(1);
            assert!(!repo.spend(&one, "nonce", much_later).await.unwrap());
            assert!(repo.spend(&one, "another", later).await.unwrap());
            assert!(repo.spend(&other, "nonce", later).await.unwrap());
        }

        #[tokio::test]
        async fn of_two_requests_at_once_one_spends_the_nonce() {
            use $crate::repositories::LinkNonceRepository as _;

            let repo = $setup().await;
            let later = chrono::DateTime::from_timestamp(4_000_000_000, 0).unwrap();
            let server = uuid::Uuid::new_v4().to_string();
            let (first, second) = tokio::join!(
                repo.spend(&server, "nonce", later),
                repo.spend(&server, "nonce", later),
            );
            assert_ne!(first.unwrap(), second.unwrap());
        }

        #[tokio::test]
        async fn a_nonce_is_forgotten_only_after_its_time() {
            use $crate::repositories::LinkNonceRepository as _;

            let repo = $setup().await;
            let now = chrono::DateTime::from_timestamp(1_000_000_000, 0).unwrap();
            let server = uuid::Uuid::new_v4().to_string();
            let second = chrono::Duration::seconds(1);
            assert!(repo.spend(&server, "past", now - second).await.unwrap());
            assert!(repo.spend(&server, "due", now).await.unwrap());

            assert_eq!(repo.forget_expired(now).await.unwrap(), 1);
            assert!(!repo.spend(&server, "due", now).await.unwrap());
            assert!(repo.spend(&server, "past", now).await.unwrap());
            assert_eq!(repo.forget_expired(now + second).await.unwrap(), 2);
        }
    };
}
