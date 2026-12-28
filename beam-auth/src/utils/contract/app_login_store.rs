/// Behavioural contract for [`crate::utils::app_login_store::AppLoginStore`].
///
/// `$setup` names an `async fn() -> impl AppLoginStoreFixture`.
///
/// The store is what makes a sign-in code good for one session, for a minute,
/// and what keeps an unconfirmed ticket from being used as a code: all three
/// must hold in every implementation.
#[macro_export]
macro_rules! app_login_store_contract {
    ($setup:path) => {
        use ::std::time::Duration;
        use $crate::utils::app_login_store::{AppChallenge, AppLogin, Stage};
        use $crate::utils::contract::fixture::AppLoginStoreFixture as _;

        const TTL: u64 = 60;

        fn secret() -> String {
            $crate::utils::opaque_token::generate()
        }

        fn login(user_id: ::uuid::Uuid) -> AppLogin {
            AppLogin {
                user_id,
                challenge: AppChallenge::of("an-apps-verifier"),
                provider_session: Some("a-provider-session".to_owned()),
            }
        }

        #[tokio::test]
        async fn a_secret_returns_its_sign_in_once() {
            let fixture = $setup().await;
            let login = login(fixture.new_user().await);
            for stage in [Stage::Ticket, Stage::Code] {
                let secret = secret();
                let store = fixture.store();
                store.create(stage, &secret, &login, TTL).await.unwrap();

                assert_eq!(
                    store.consume(stage, &secret).await.unwrap(),
                    Some(login.clone()),
                    "{stage:?}"
                );
                assert_eq!(
                    store.consume(stage, &secret).await.unwrap(),
                    None,
                    "a used {stage:?} must never be accepted again"
                );
            }
        }

        #[tokio::test]
        async fn a_ticket_is_never_a_code_nor_a_code_a_ticket() {
            // A ticket accepted as a code would skip the user's confirmation.
            let fixture = $setup().await;
            let login = login(fixture.new_user().await);
            for (stage, other) in [(Stage::Ticket, Stage::Code), (Stage::Code, Stage::Ticket)] {
                let secret = secret();
                let store = fixture.store();
                store.create(stage, &secret, &login, TTL).await.unwrap();

                assert_eq!(store.consume(other, &secret).await.unwrap(), None);
                assert_eq!(
                    store.consume(stage, &secret).await.unwrap(),
                    Some(login.clone()),
                    "the refused attempt must not have used it up"
                );
            }
        }

        #[tokio::test]
        async fn a_secret_is_good_until_its_deadline_and_not_at_it() {
            let fixture = $setup().await;
            let login = login(fixture.new_user().await);
            let store = fixture.store();

            let in_time = secret();
            store
                .create(Stage::Code, &in_time, &login, TTL)
                .await
                .unwrap();
            fixture.clock().advance(Duration::from_secs(TTL - 1));
            assert!(
                store
                    .consume(Stage::Code, &in_time)
                    .await
                    .unwrap()
                    .is_some()
            );

            let late = secret();
            store.create(Stage::Code, &late, &login, TTL).await.unwrap();
            fixture.clock().advance(Duration::from_secs(TTL));
            assert_eq!(store.consume(Stage::Code, &late).await.unwrap(), None);
        }

        #[tokio::test]
        async fn an_unknown_secret_names_nothing() {
            let fixture = $setup().await;
            assert_eq!(
                fixture
                    .store()
                    .consume(Stage::Code, &secret())
                    .await
                    .unwrap(),
                None
            );
        }

        #[tokio::test]
        async fn storing_a_sign_in_leaves_the_live_ones() {
            let fixture = $setup().await;
            let login = login(fixture.new_user().await);
            let store = fixture.store();
            let (abandoned, live, newer) = (secret(), secret(), secret());
            store
                .create(Stage::Ticket, &abandoned, &login, TTL)
                .await
                .unwrap();
            store
                .create(Stage::Ticket, &live, &login, 2 * TTL)
                .await
                .unwrap();

            fixture.clock().advance(Duration::from_secs(TTL));
            store
                .create(Stage::Ticket, &newer, &login, TTL)
                .await
                .unwrap();

            for (secret, kept) in [(&abandoned, false), (&live, true), (&newer, true)] {
                assert_eq!(
                    store
                        .consume(Stage::Ticket, secret)
                        .await
                        .unwrap()
                        .is_some(),
                    kept
                );
            }
        }
    };
}
