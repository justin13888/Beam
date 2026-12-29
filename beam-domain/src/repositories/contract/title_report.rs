/// Behavioural contract for [`crate::repositories::TitleReportRepository`]
/// (issue #753).
///
/// `$setup` names an `async fn() -> impl TitleReportFixture`.
#[macro_export]
macro_rules! title_report_repository_contract {
    ($setup:path) => {
        use ::std::num::NonZeroU32;
        use ::std::time::Duration;
        use ::uuid::Uuid;
        use $crate::models::title_report::{
            NewTitleReport, REPORT_NOTE_MAX_CHARS, TitleReport, TitleReportPosition,
            TitleReportReason,
        };
        use $crate::models::watch_state::TitleRef;
        use $crate::repositories::TitleReportRepository;
        use $crate::repositories::contract::fixture::TitleReportFixture as _;
        use $crate::services::Clock as _;

        fn report(user_id: Uuid, title: TitleRef, reason: TitleReportReason) -> NewTitleReport {
            NewTitleReport {
                user_id,
                title,
                reason,
                note: None,
            }
        }

        async fn all(repo: &dyn TitleReportRepository) -> Vec<TitleReport> {
            repo.list(None, NonZeroU32::new(100).unwrap())
                .await
                .unwrap()
        }

        #[tokio::test]
        async fn a_report_of_each_reason_reads_back_as_filed_last_first() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_user().await;
            let titles = [
                TitleRef::Movie(fixture.new_movie().await),
                TitleRef::Show(fixture.new_show().await),
            ];

            let mut filed = Vec::new();
            for (index, reason) in TitleReportReason::ALL.into_iter().enumerate() {
                fixture.clock().advance(Duration::from_secs(1));
                let new = NewTitleReport {
                    user_id: user,
                    title: titles[index % 2],
                    reason,
                    // The longest note there is, of characters longer than a byte.
                    note: (index == 0).then(|| "é".repeat(REPORT_NOTE_MAX_CHARS)),
                };
                repo.file(new.clone()).await.unwrap();
                filed.push((new, fixture.clock().now()));
            }

            filed.reverse();
            let read: Vec<_> = all(repo)
                .await
                .into_iter()
                .map(
                    |TitleReport {
                         id: _,
                         user_id,
                         title,
                         reason,
                         note,
                         reported_at,
                     }| {
                        let new = NewTitleReport {
                            user_id,
                            title,
                            reason,
                            note,
                        };
                        (new, reported_at)
                    },
                )
                .collect();
            assert_eq!(read, filed);
            assert_eq!(repo.count().await.unwrap(), 5);
        }

        #[tokio::test]
        async fn filing_again_replaces_only_that_users_report_of_that_title_and_reason() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let (user, other) = (fixture.new_user().await, fixture.new_user().await);
            for title in [
                TitleRef::Movie(fixture.new_movie().await),
                TitleRef::Show(fixture.new_show().await),
            ] {
                let first = report(user, title, TitleReportReason::WrongTitle);
                let before = repo.count().await.unwrap();
                repo.file(first.clone()).await.unwrap();
                repo.file(report(user, title, TitleReportReason::Other))
                    .await
                    .unwrap();
                repo.file(report(other, title, TitleReportReason::WrongTitle))
                    .await
                    .unwrap();
                assert_eq!(repo.count().await.unwrap(), before + 3);

                fixture.clock().advance(Duration::from_secs(60));
                repo.file(NewTitleReport {
                    note: Some("It is the 2024 film".to_string()),
                    ..first
                })
                .await
                .unwrap();

                assert_eq!(repo.count().await.unwrap(), before + 3);
                let newest = all(repo).await.remove(0);
                assert_eq!(
                    (newest.user_id, newest.title, newest.reason),
                    (user, title, TitleReportReason::WrongTitle)
                );
                assert_eq!(newest.note.as_deref(), Some("It is the 2024 film"));
                assert_eq!(newest.reported_at, fixture.clock().now());
            }
        }

        #[tokio::test]
        async fn pages_give_every_report_once_even_those_filed_at_one_instant() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_user().await;
            for index in 0..5 {
                if index == 3 {
                    fixture.clock().advance(Duration::from_secs(1));
                }
                let title = TitleRef::Movie(fixture.new_movie().await);
                repo.file(report(user, title, TitleReportReason::Other))
                    .await
                    .unwrap();
            }

            let whole = all(repo).await;
            let (mut paged, mut after) = (Vec::new(), None);
            loop {
                let page = repo.list(after, NonZeroU32::new(2).unwrap()).await.unwrap();
                assert!(page.len() <= 2);
                let Some(last) = page.last() else { break };
                after = Some(TitleReportPosition {
                    reported_at: last.reported_at,
                    id: last.id,
                });
                paged.extend(page);
            }
            assert_eq!(paged.len(), 5);
            assert_eq!(paged, whole);
        }

        #[tokio::test]
        async fn a_closed_report_is_gone_and_may_be_filed_again() {
            let fixture = $setup().await;
            let repo = fixture.repo();
            let user = fixture.new_user().await;
            let title = TitleRef::Movie(fixture.new_movie().await);
            let new = report(user, title, TitleReportReason::PlaybackProblem);
            repo.file(new.clone()).await.unwrap();
            repo.file(report(user, title, TitleReportReason::Other))
                .await
                .unwrap();
            let held = all(repo)
                .await
                .into_iter()
                .find(|held| held.reason == TitleReportReason::PlaybackProblem)
                .unwrap();

            assert_eq!(repo.close(held.id).await.unwrap(), Some(held.clone()));
            assert_eq!(repo.close(held.id).await.unwrap(), None);
            assert_eq!(repo.count().await.unwrap(), 1);

            repo.file(new).await.unwrap();
            assert_eq!(repo.count().await.unwrap(), 2);
        }
    };
}
