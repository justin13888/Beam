/// Behavioural contract for [`crate::repositories::StacksLinkRepository`]
/// (issue #725).
///
/// `$setup` names an `async fn() -> impl StacksLinkFixture`.
#[macro_export]
macro_rules! stacks_link_repository_contract {
    ($setup:path) => {
        use ::chrono::{DateTime, Utc};
        use ::uuid::Uuid;
        use $crate::models::stacks_link::{
            NewStacksPairing, RedeemedPairing, StacksAccount, StacksAccountLink, StacksPairing,
        };
        use $crate::repositories::StacksLinkRepository;
        use $crate::repositories::contract::fixture::StacksLinkFixture;

        fn at(minute: i64) -> DateTime<Utc> {
            DateTime::from_timestamp(1_900_000_000 + minute * 60, 0).unwrap()
        }

        /// The link `link` to the Stacks account `account`.
        fn to(link: Uuid, account: &str) -> RedeemedPairing {
            RedeemedPairing {
                link,
                account: StacksAccount {
                    id: account.to_owned(),
                    name: format!("{account} on Stacks"),
                },
            }
        }

        /// Begin a pairing at minute 0, for ten minutes.
        async fn begun(
            repo: &dyn StacksLinkRepository,
            (user_id, session_id): (Uuid, Uuid),
            code_hash: &str,
        ) {
            let pairing = NewStacksPairing {
                user_id,
                session_id,
                code_hash: code_hash.to_owned(),
                expires_at: at(10),
            };
            repo.begin_pairing(pairing, at(0)).await.unwrap();
        }

        /// A link made at minute 2, and its id.
        async fn linked(
            repo: &dyn StacksLinkRepository,
            user: (Uuid, Uuid),
            account: &str,
        ) -> Uuid {
            let link = pending(repo, user, account).await;
            assert!(repo.activate(link, at(2)).await.unwrap());
            link
        }

        /// A pairing redeemed at minute 1, and the id of the link to be.
        async fn pending(
            repo: &dyn StacksLinkRepository,
            user: (Uuid, Uuid),
            account: &str,
        ) -> Uuid {
            let link = Uuid::new_v4();
            let code = format!("code for {link}");
            begun(repo, user, &code).await;
            let redeemed = repo.redeem(&code, to(link, account), at(1), at(11)).await;
            assert!(redeemed.unwrap().is_some());
            link
        }

        #[tokio::test]
        async fn a_pairing_is_found_until_the_user_begins_another() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_session().await;
            begun(repo, user, "first").await;
            let expected = StacksPairing {
                user_id: user.0,
                session_id: user.1,
                expires_at: at(10),
                redeemed: None,
            };
            let found = repo.pairing_by_code("first").await.unwrap();
            assert_eq!(found.as_ref(), Some(&expected));
            let found = repo.pairing_of_user(user.0).await.unwrap();
            assert_eq!(found.as_ref(), Some(&expected));

            begun(repo, user, "second").await;
            assert_eq!(repo.pairing_by_code("first").await.unwrap(), None);
            let found = repo.pairing_by_code("second").await.unwrap();
            assert_eq!(found, Some(expected));
            assert_eq!(repo.untold().await.unwrap(), [] as [Uuid; 0]);
        }

        #[tokio::test]
        async fn a_code_is_spent_for_one_link_which_may_ask_again() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_session().await;
            begun(repo, user, "code").await;
            let link = Uuid::new_v4();
            let redeemed = to(link, "ada");
            let expected = Some(StacksPairing {
                user_id: user.0,
                session_id: user.1,
                expires_at: at(19),
                redeemed: Some(redeemed.clone()),
            });
            let first = repo.redeem("code", redeemed.clone(), at(9), at(19)).await;
            assert_eq!(first.unwrap(), expected);
            // Asking again gives it no more time.
            let again = repo.redeem("code", redeemed.clone(), at(12), at(22)).await;
            assert_eq!(again.unwrap(), expected);
            assert_eq!(repo.pairing_by_link(link).await.unwrap(), expected);

            let other = repo.redeem("code", to(Uuid::new_v4(), "ada"), at(9), at(19));
            assert_eq!(other.await.unwrap(), None);
            let late = repo.redeem("code", redeemed, at(19), at(29)).await;
            assert_eq!(late.unwrap(), None);
            assert_eq!(repo.pairing_by_link(link).await.unwrap(), expected);
        }

        #[tokio::test]
        async fn an_expired_or_unknown_code_is_not_spent() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_session().await;
            begun(repo, user, "code").await;
            for (code, now) in [("code", at(10)), ("other", at(1))] {
                let link = to(Uuid::new_v4(), "ada");
                let spent = repo.redeem(code, link, now, at(20)).await.unwrap();
                assert_eq!(spent, None, "{code} at {now}");
            }
            let pairing = repo.pairing_by_code("code").await.unwrap().unwrap();
            assert_eq!(pairing.redeemed, None);
        }

        #[tokio::test]
        async fn of_two_links_at_once_one_gets_the_code() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            begun(repo, fixture.new_session().await, "code").await;
            let (first, second) = tokio::join!(
                repo.redeem("code", to(Uuid::new_v4(), "ada"), at(1), at(11)),
                repo.redeem("code", to(Uuid::new_v4(), "bob"), at(1), at(11)),
            );
            assert_ne!(first.unwrap().is_some(), second.unwrap().is_some());
        }

        #[tokio::test]
        async fn a_link_id_in_use_is_refused() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let waiting = pending(repo, fixture.new_session().await, "ada").await;
            let active = linked(repo, fixture.new_session().await, "bob").await;
            let leaving = fixture.new_session().await;
            let ended = linked(repo, leaving, "eve").await;
            repo.end_for_user(leaving.0, at(3)).await.unwrap();

            begun(repo, fixture.new_session().await, "code").await;
            for taken in [waiting, active, ended] {
                let spent = repo.redeem("code", to(taken, "mal"), at(1), at(11)).await;
                assert_eq!(spent.unwrap(), None);
            }
            let fresh = repo.redeem("code", to(Uuid::new_v4(), "mal"), at(1), at(11));
            assert!(fresh.await.unwrap().is_some());
        }

        #[tokio::test]
        async fn a_redeemed_pairing_becomes_a_link_once() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_session().await;
            let link = pending(repo, user, "ada").await;
            assert_eq!(repo.find(link).await.unwrap(), None);
            assert_eq!(repo.find_by_user(user.0).await.unwrap(), None);

            // Later than it would have expired: a call was under way.
            assert!(repo.activate(link, at(12)).await.unwrap());
            let expected = Some(StacksAccountLink {
                id: link,
                user_id: user.0,
                account: to(link, "ada").account,
                linked_at: at(12),
            });
            assert_eq!(repo.find(link).await.unwrap(), expected);
            assert_eq!(repo.find_by_user(user.0).await.unwrap(), expected);
            assert_eq!(repo.pairing_of_user(user.0).await.unwrap(), None);
            assert_eq!(repo.pairing_by_link(link).await.unwrap(), None);

            assert!(!repo.activate(link, at(13)).await.unwrap());
            assert_eq!(repo.find(link).await.unwrap(), expected);
        }

        #[tokio::test]
        async fn a_link_replaces_those_of_its_user_and_of_its_account() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let (one, two, three) = (
                fixture.new_session().await,
                fixture.new_session().await,
                fixture.new_session().await,
            );
            let users = linked(repo, one, "ada").await;
            let accounts = linked(repo, two, "bob").await;
            let others = linked(repo, three, "eve").await;

            let new = linked(repo, one, "bob").await;
            assert_eq!(repo.find_by_user(one.0).await.unwrap().unwrap().id, new);
            assert_eq!(repo.find_by_user(two.0).await.unwrap(), None);
            assert!(repo.find(others).await.unwrap().is_some());
            let mut untold = repo.untold().await.unwrap();
            untold.sort_unstable();
            let mut expected = [users, accounts];
            expected.sort_unstable();
            assert_eq!(untold, expected);
        }

        #[tokio::test]
        async fn a_user_ends_what_stacks_knows_of_and_it_waits_to_be_told() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let (one, two, three, other) = (
                fixture.new_session().await,
                fixture.new_session().await,
                fixture.new_session().await,
                fixture.new_session().await,
            );
            let active = linked(repo, one, "ada").await;
            let waiting = pending(repo, two, "bob").await;
            begun(repo, three, "unspent").await;
            let others = linked(repo, other, "eve").await;

            for (minute, user) in [(3, one), (4, two), (5, three)] {
                repo.end_for_user(user.0, at(minute)).await.unwrap();
                assert_eq!(repo.find_by_user(user.0).await.unwrap(), None);
                assert_eq!(repo.pairing_of_user(user.0).await.unwrap(), None);
            }
            assert_eq!(repo.find(active).await.unwrap(), None);
            assert!(!repo.activate(waiting, at(6)).await.unwrap());
            assert_eq!(repo.untold().await.unwrap(), [active, waiting]);
            assert!(repo.find(others).await.unwrap().is_some());

            // Ended ones are in nobody's way.
            let again = linked(repo, one, "ada").await;
            assert_eq!(repo.find_by_user(one.0).await.unwrap().unwrap().id, again);
            assert_eq!(repo.untold().await.unwrap(), [active, waiting]);
        }

        #[tokio::test]
        async fn beginning_again_ends_a_link_that_was_pending() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_session().await;
            let waiting = pending(repo, user, "ada").await;
            begun(repo, user, "another").await;
            assert_eq!(repo.untold().await.unwrap(), [waiting]);
            assert_eq!(repo.pairing_by_link(waiting).await.unwrap(), None);
            let pairing = repo.pairing_of_user(user.0).await.unwrap().unwrap();
            assert_eq!(pairing.redeemed, None);
        }

        #[tokio::test]
        async fn a_link_is_forgotten_whatever_became_of_it() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let (one, two, three) = (
                fixture.new_session().await,
                fixture.new_session().await,
                fixture.new_session().await,
            );
            let waiting = pending(repo, one, "ada").await;
            let ended = linked(repo, two, "bob").await;
            repo.end_for_user(two.0, at(3)).await.unwrap();
            let active = linked(repo, three, "eve").await;

            for link in [waiting, ended, active] {
                assert!(repo.forget(link).await.unwrap());
                assert!(!repo.forget(link).await.unwrap());
            }
            assert_eq!(repo.pairing_of_user(one.0).await.unwrap(), None);
            assert_eq!(repo.untold().await.unwrap(), [] as [Uuid; 0]);
            assert_eq!(repo.find_by_user(three.0).await.unwrap(), None);
        }

        #[tokio::test]
        async fn expired_pairings_are_deleted_and_links_are_not() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let (one, two, three) = (
                fixture.new_session().await,
                fixture.new_session().await,
                fixture.new_session().await,
            );
            begun(repo, one, "due at ten").await;
            let due_at_eleven = pending(repo, two, "ada").await;
            let active = linked(repo, three, "bob").await;

            assert_eq!(repo.forget_expired(at(9)).await.unwrap(), 0);
            assert_eq!(repo.forget_expired(at(10)).await.unwrap(), 1);
            assert_eq!(repo.pairing_by_code("due at ten").await.unwrap(), None);
            let kept = repo.pairing_by_link(due_at_eleven).await.unwrap();
            assert!(kept.is_some());
            assert_eq!(repo.forget_expired(at(60)).await.unwrap(), 1);
            assert!(repo.find(active).await.unwrap().is_some());
        }
    };
}
