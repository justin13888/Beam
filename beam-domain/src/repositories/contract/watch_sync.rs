/// Behavioural contract for [`crate::repositories::WatchSyncRepository`], and
/// for what the repositories it is fed by keep for it (issues #726 and #727).
///
/// `$setup` names an `async fn() -> impl WatchSyncFixture`, whose clock shows
/// a whole second.
#[macro_export]
macro_rules! watch_sync_repository_contract {
    ($setup:path) => {
        use ::std::time::Duration;

        use ::chrono::{DateTime, TimeDelta, Utc};
        use ::uuid::Uuid;
        use $crate::models::enrichment::FieldLocks;
        use $crate::models::movie::CreateMovie;
        use $crate::models::show::{CreateEpisode, CreateShow};
        use $crate::models::stacks_link::{NewStacksPairing, RedeemedPairing, StacksAccount};
        use $crate::models::watch_state::{RecordProgress, TitleRef, WatchState, WatchTarget};
        use $crate::models::watch_sync::{
            BEFORE_POSITION, ReceivedChange, StacksWatchState, TitleAnswer, TitleToAsk,
            WaitingChange, WatchChange, WatchPosition,
        };
        use $crate::providers::enrichment::MovieEnrichment;
        use $crate::repositories::contract::fixture::WatchSyncFixture;
        use $crate::services::Clock as _;
        use $crate::utils::media_path::EpisodeNumbering;

        const BY_HAND: WatchChange = WatchChange::Play {
            watched_at: None,
            by_hand: true,
            plays: None,
        };

        fn watched(at: DateTime<Utc>) -> WatchChange {
            WatchChange::Play {
                watched_at: Some(at),
                by_hand: false,
                plays: None,
            }
        }

        fn history(plays: u32, last: DateTime<Utc>) -> WatchChange {
            WatchChange::Play {
                watched_at: Some(last),
                by_hand: false,
                plays: Some(plays),
            }
        }

        const CLEARED: WatchChange = WatchChange::Progress(None);

        /// Stopped at `secs` of 100, in `file`.
        fn stopped(file: Uuid, secs: u64) -> WatchChange {
            WatchChange::Progress(Some(WatchPosition {
                file_id: Some(file),
                position_ms: secs * 1000,
                duration_ms: Some(100_000),
            }))
        }

        fn event(target: WatchTarget, at: DateTime<Utc>, change: WatchChange) -> ReceivedChange {
            ReceivedChange {
                event_id: Uuid::new_v4(),
                target: Some(target),
                at,
                change,
            }
        }

        /// A minute passes, and it is then this time.
        fn later(fixture: &impl WatchSyncFixture) -> DateTime<Utc> {
            fixture.clock().advance(Duration::from_secs(60));
            fixture.clock().now()
        }

        /// A link of `user`, made now.
        async fn linked(fixture: &impl WatchSyncFixture, user: (Uuid, Uuid)) -> Uuid {
            let (user_id, session_id) = user;
            let now = fixture.clock().now();
            let link = Uuid::new_v4();
            let pairing = NewStacksPairing {
                user_id,
                session_id,
                code_hash: link.to_string(),
                expires_at: now + TimeDelta::minutes(10),
            };
            let redeemed = RedeemedPairing {
                link,
                account: StacksAccount {
                    id: user_id.to_string(),
                    name: "Ada".to_owned(),
                },
            };
            let links = fixture.links();
            links.begin_pairing(pairing, now).await.unwrap();
            let until = now + TimeDelta::minutes(10);
            let code = link.to_string();
            let pending = links.redeem(&code, redeemed, now, until).await.unwrap();
            assert!(pending.is_some());
            assert!(links.activate(link, now).await.unwrap());
            assert!(fixture.sync().links().await.unwrap().contains(&link));
            link
        }

        async fn new_movie(fixture: &impl WatchSyncFixture, tmdb_id: Option<u32>) -> WatchTarget {
            let title = Uuid::new_v4().to_string();
            let create = CreateMovie::new(title, None, None);
            let movie = fixture.movies().find_or_create_by_identity(create).await;
            let movie = movie.unwrap().id;
            if tmdb_id.is_some() {
                identify(fixture, movie, tmdb_id).await;
            }
            WatchTarget::Movie { movie_id: movie }
        }

        async fn identify(fixture: &impl WatchSyncFixture, movie: Uuid, tmdb_id: Option<u32>) {
            let found = MovieEnrichment {
                title: "A title".to_owned(),
                tmdb_id,
                ..Default::default()
            };
            let movies = fixture.movies();
            let none = FieldLocks::none();
            let applied = movies.apply_enrichment(movie, &found, &none).await;
            applied.unwrap();
        }

        /// The first `count` episodes of a new show that no provider knows.
        async fn new_episodes(
            fixture: &impl WatchSyncFixture,
            count: u32,
        ) -> (Uuid, Vec<WatchTarget>) {
            let shows = fixture.shows();
            let create = CreateShow::new(Uuid::new_v4().to_string(), None);
            let show = shows.find_or_create_by_identity(create).await.unwrap().id;
            let season = shows.find_or_create_season(show, 1).await.unwrap().id;
            let mut targets = Vec::new();
            for number in 1..=count {
                let create = CreateEpisode {
                    season_id: season,
                    episode_number: number,
                    title: format!("Episode {number}"),
                    runtime: None,
                    air_date: None,
                    numbering: EpisodeNumbering::Standard,
                };
                let episode = shows.find_or_create_episode(create).await.unwrap();
                targets.push(WatchTarget::Episode {
                    episode_id: episode.id,
                    show_id: show,
                });
            }
            (show, targets)
        }

        async fn report(
            fixture: &impl WatchSyncFixture,
            user_id: Uuid,
            target: WatchTarget,
            position_secs: f64,
        ) -> Uuid {
            let file_id = fixture.new_file().await;
            let report = RecordProgress {
                user_id,
                target,
                file_id,
                position_secs,
                duration_secs: Some(100.0),
                finishes_title: true,
            };
            fixture.watch().record_progress(report).await.unwrap();
            file_id
        }

        /// What may be sent now, which leaves it there.
        async fn due(fixture: &impl WatchSyncFixture, link: Uuid) -> Vec<WaitingChange> {
            let now = fixture.clock().now();
            fixture.sync().waiting(link, now, 100).await.unwrap()
        }

        async fn sent(fixture: &impl WatchSyncFixture, changes: &[WaitingChange]) {
            let ids: Vec<Uuid> = changes.iter().map(|change| change.id).collect();
            fixture.sync().forget_waiting(&ids).await.unwrap();
        }

        async fn waiting(
            fixture: &impl WatchSyncFixture,
            link: Uuid,
        ) -> Vec<(WatchTarget, DateTime<Utc>, WatchChange)> {
            due(fixture, link)
                .await
                .into_iter()
                .map(
                    |WaitingChange {
                         id: _,
                         target,
                         at,
                         change,
                     }| (target, at, change),
                )
                .collect()
        }

        async fn state(
            fixture: &impl WatchSyncFixture,
            user_id: Uuid,
            target: WatchTarget,
        ) -> Option<WatchState> {
            fixture.watch().find(user_id, target).await.unwrap()
        }

        async fn plays(fixture: &impl WatchSyncFixture, user_id: Uuid, target: WatchTarget) -> u32 {
            let state = state(fixture, user_id, target).await;
            state.map_or(0, |state| state.play_count)
        }

        async fn asked(fixture: &impl WatchSyncFixture, link: Uuid) -> Vec<WatchTarget> {
            let titles = fixture.sync().titles_to_ask(link, 100).await.unwrap();
            titles.into_iter().map(|title| title.target).collect()
        }

        async fn settled(
            fixture: &impl WatchSyncFixture,
            link: Uuid,
            state: Option<StacksWatchState>,
        ) {
            answered(fixture, link, state, None).await;
        }

        async fn answered(
            fixture: &impl WatchSyncFixture,
            link: Uuid,
            state: Option<StacksWatchState>,
            position: Option<(DateTime<Utc>, Option<WatchPosition>)>,
        ) {
            let titles = fixture.sync().titles_to_ask(link, 100).await.unwrap();
            let answers = titles
                .into_iter()
                .map(|asked| TitleAnswer {
                    asked,
                    state,
                    position,
                })
                .collect();
            let now = fixture.clock().now();
            fixture.sync().settle(link, now, answers).await.unwrap();
        }

        #[tokio::test]
        async fn what_a_linked_user_finishes_and_marks_waits_in_order() {
            let fixture = $setup().await;
            let (ada, bob) = (fixture.new_session().await, fixture.new_session().await);
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;

            let finished = later(&fixture);
            let file = report(&fixture, ada.0, movie, 40.0).await;
            report(&fixture, ada.0, movie, 96.0).await;
            report(&fixture, bob.0, movie, 96.0).await;
            // Neither of these is another play.
            report(&fixture, ada.0, movie, 97.0).await;
            let marked = [movie];
            fixture.watch().mark_played(ada.0, &marked).await.unwrap();

            let (_, episodes) = new_episodes(&fixture, 2).await;
            let by_hand = later(&fixture);
            fixture.watch().mark_played(ada.0, &episodes).await.unwrap();
            let all = [&episodes[..], &[movie]].concat();
            let unmarked = later(&fixture);
            fixture.watch().mark_unplayed(ada.0, &all).await.unwrap();
            fixture.watch().mark_unplayed(ada.0, &all).await.unwrap();

            let mut changes = waiting(&fixture, link).await;
            assert_eq!(changes.len(), 7, "{changes:?}");
            assert_eq!(changes.remove(0), (movie, finished, stopped(file, 40)));
            assert_eq!(changes[0], (movie, finished, watched(finished)));
            for episode in &episodes {
                assert!(changes[1..3].contains(&(*episode, by_hand, BY_HAND)));
            }
            for title in all {
                let unwatched = (title, unmarked, WatchChange::Unwatched);
                assert!(changes[3..].contains(&unwatched), "{changes:?}");
            }
        }

        #[tokio::test]
        async fn a_change_waits_until_it_is_forgotten() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            for _ in 0..3 {
                let movie = new_movie(&fixture, None).await;
                fixture.watch().mark_played(ada.0, &[movie]).await.unwrap();
                later(&fixture);
            }
            let sync = fixture.sync();
            let now = fixture.clock().now();
            let all = sync.waiting(link, now, 100).await.unwrap();
            assert_eq!(all.len(), 3);
            let first = sync.waiting(link, now, 2).await.unwrap();
            assert_eq!(first, all[..2]);
            let ids: Vec<Uuid> = first.iter().map(|change| change.id).collect();
            sync.forget_waiting(&ids).await.unwrap();
            assert_eq!(sync.waiting(link, now, 2).await.unwrap(), all[2..]);
        }

        #[tokio::test]
        async fn linking_sends_everything_that_was_watched_once() {
            let fixture = $setup().await;
            let (ada, bob) = (fixture.new_session().await, fixture.new_session().await);
            let (_, episodes) = new_episodes(&fixture, 1).await;
            let movie = new_movie(&fixture, None).await;
            let started = new_movie(&fixture, None).await;
            let begun = fixture.clock().now();
            let file = report(&fixture, ada.0, started, 40.0).await;
            let first = later(&fixture);
            report(&fixture, ada.0, movie, 96.0).await;
            report(&fixture, bob.0, started, 96.0).await;
            later(&fixture);
            fixture.watch().mark_played(ada.0, &episodes).await.unwrap();
            report(&fixture, ada.0, episodes[0], 5.0).await;
            let last = later(&fixture);
            report(&fixture, ada.0, episodes[0], 96.0).await;
            let again = later(&fixture);
            let second = report(&fixture, ada.0, movie, 20.0).await;

            later(&fixture);
            let link = linked(&fixture, ada).await;
            // When it was finished is not known, only that it was before.
            let finished = again - BEFORE_POSITION;
            assert!(first < finished);
            let expected = [
                (episodes[0], last, history(2, last)),
                (movie, finished, history(1, finished)),
                (started, begun, stopped(file, 40)),
                (movie, again, stopped(second, 20)),
            ];
            assert_eq!(waiting(&fixture, link).await, expected);

            // A new link has told Stacks nothing yet.
            let again = linked(&fixture, ada).await;
            assert_eq!(waiting(&fixture, again).await, expected);
        }

        /// Reported every ten seconds, and then no more.
        #[tokio::test]
        async fn a_position_waits_thirty_seconds_for_the_ones_after_it() {
            let fixture = $setup().await;
            let (ada, bob) = (fixture.new_session().await, fixture.new_session().await);
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            let begun = fixture.clock().now();
            let mut told = Vec::new();
            for tick in 1..=7 {
                fixture.clock().advance(Duration::from_secs(10));
                report(&fixture, ada.0, movie, f64::from(tick)).await;
                report(&fixture, bob.0, movie, 50.0).await;
                for change in due(&fixture, link).await {
                    let WatchChange::Progress(Some(position)) = change.change else {
                        panic!("a position: {change:?}");
                    };
                    told.push(((change.at - begun).num_seconds(), position.position_ms));
                    sent(&fixture, &[change]).await;
                }
            }
            assert_eq!(told, [(40, 4000)], "the last of thirty seconds");
            fixture.clock().advance(Duration::from_secs(9));
            assert_eq!(due(&fixture, link).await, []);
            fixture.clock().advance(Duration::from_secs(1));
            let last = due(&fixture, link).await;
            assert_eq!(last.len(), 1);
            assert_eq!((last[0].at - begun).num_seconds(), 70, "where it stopped");
        }

        #[tokio::test]
        async fn a_position_on_its_way_is_not_taken_for_the_one_after_it() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            report(&fixture, ada.0, movie, 10.0).await;
            later(&fixture);
            let first = due(&fixture, link).await;
            assert_eq!(first.len(), 1);
            let at = fixture.clock().now();
            let file = report(&fixture, ada.0, movie, 20.0).await;
            sent(&fixture, &first).await;
            assert_eq!(due(&fixture, link).await, [], "another was just sent");

            fixture.clock().advance(Duration::from_secs(30));
            let second = due(&fixture, link).await;
            assert_ne!(
                second[0].id, first[0].id,
                "Stacks ignores an id it has seen"
            );
            let expected = (movie, at, stopped(file, 20));
            assert_eq!((second[0].target, second[0].at, second[0].change), expected);

            // It was not delivered, and is due again after as long.
            assert_eq!(due(&fixture, link).await, []);
            fixture.clock().advance(Duration::from_secs(30));
            assert_eq!(due(&fixture, link).await, second);
        }

        #[tokio::test]
        async fn clearing_a_position_is_told_once_and_holds_against_an_older_one() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let started = new_movie(&fixture, None).await;
            let finished = new_movie(&fixture, None).await;
            let untouched = new_movie(&fixture, None).await;
            let titles = [started, finished, untouched];
            report(&fixture, ada.0, finished, 96.0).await;
            sent(&fixture, &due(&fixture, link).await).await;
            report(&fixture, ada.0, started, 40.0).await;
            report(&fixture, ada.0, finished, 40.0).await;
            let between = later(&fixture);
            let cleared = later(&fixture);
            for title in titles.into_iter().chain([finished]) {
                let watch = fixture.watch();
                watch.clear_progress(ada.0, title).await.unwrap();
            }
            let expected = [(started, cleared, CLEARED), (finished, cleared, CLEARED)];
            assert_eq!(waiting(&fixture, link).await, expected);

            let file = fixture.new_file().await;
            let older = titles.map(|title| event(title, between, stopped(file, 70)));
            let sync = fixture.sync();
            assert!(sync.receive(link, older.to_vec()).await.unwrap());
            assert_eq!(state(&fixture, ada.0, started).await, None);
            let row = state(&fixture, ada.0, finished).await.unwrap();
            assert!(row.is_finished());
            let row = state(&fixture, ada.0, untouched).await.unwrap();
            assert_eq!(row.position_secs, 70.0);
        }

        #[tokio::test]
        async fn a_position_from_stacks_is_where_the_title_resumes() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            let file = fixture.new_file().await;
            let (first, second) = (later(&fixture), later(&fixture));
            let sync = fixture.sync();
            for (at, secs, expected) in [(second, 50, 50.0), (first, 20, 50.0)] {
                let theirs = event(movie, at, stopped(file, secs));
                assert!(sync.receive(link, vec![theirs]).await.unwrap());
                let row = state(&fixture, ada.0, movie).await.unwrap();
                assert_eq!((row.position_secs, row.completed), (expected, false));
                assert_eq!((row.last_played_at, row.last_file_id), (second, Some(file)));
                assert_eq!(row.duration_secs, Some(100.0));
            }

            // Of a file that is not known, the one played last stays.
            let at = later(&fixture);
            let elsewhere = WatchChange::Progress(Some(WatchPosition {
                file_id: None,
                position_ms: 60_500,
                duration_ms: None,
            }));
            let theirs = event(movie, at, elsewhere);
            assert!(sync.receive(link, vec![theirs]).await.unwrap());
            let row = state(&fixture, ada.0, movie).await.unwrap();
            assert_eq!((row.position_secs, row.last_file_id), (60.5, Some(file)));

            let at = later(&fixture);
            let theirs = event(movie, at, CLEARED);
            assert!(sync.receive(link, vec![theirs]).await.unwrap());
            assert_eq!(state(&fixture, ada.0, movie).await, None);
            later(&fixture);
            assert_eq!(due(&fixture, link).await, [], "nothing is sent back");
        }

        #[tokio::test]
        async fn a_dismissed_title_comes_back_only_with_a_position_reached_since() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            let (show, episodes) = new_episodes(&fixture, 2).await;
            report(&fixture, ada.0, movie, 10.0).await;
            report(&fixture, ada.0, episodes[0], 10.0).await;
            let before = later(&fixture);
            later(&fixture);
            let watch = fixture.watch();
            for title in [movie.title(), TitleRef::Show(show)] {
                watch.dismiss(ada.0, title).await.unwrap();
            }
            let since = later(&fixture);
            let file = fixture.new_file().await;
            for (at, shown) in [(before, 0), (since, 2)] {
                // Of the show, another episode than the one that was there.
                let theirs = [movie, episodes[1]].map(|it| event(it, at, stopped(file, 50)));
                let received = fixture.sync().receive(link, theirs.to_vec()).await;
                assert!(received.unwrap());
                let listed = watch.find_continue_candidates(ada.0, None, 10).await;
                assert_eq!(listed.unwrap().len(), shown);
            }
        }

        #[tokio::test]
        async fn an_answer_settles_the_position_too() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let reached = later(&fixture);
            let movie = new_movie(&fixture, Some(1)).await;
            let ours = report(&fixture, ada.0, movie, 40.0).await;
            let newer = later(&fixture);
            sent(&fixture, &due(&fixture, link).await).await;

            answered(&fixture, link, None, None).await;
            assert_eq!(due(&fixture, link).await, [], "one was just sent");
            fixture.clock().advance(Duration::from_secs(30));
            let told = due(&fixture, link).await;
            assert_eq!(told.len(), 1);
            let expected = (movie, reached, stopped(ours, 40));
            assert_eq!((told[0].target, told[0].at, told[0].change), expected);
            sent(&fixture, &told).await;

            let WatchTarget::Movie { movie_id } = movie else {
                panic!("a movie");
            };
            identify(&fixture, movie_id, Some(2)).await;
            let file = fixture.new_file().await;
            let WatchChange::Progress(theirs) = stopped(file, 70) else {
                panic!("a position");
            };
            answered(&fixture, link, None, Some((newer, theirs))).await;
            let row = state(&fixture, ada.0, movie).await.unwrap();
            assert_eq!((row.position_secs, row.last_played_at), (70.0, newer));
            later(&fixture);
            assert_eq!(due(&fixture, link).await, []);
        }

        #[tokio::test]
        async fn of_two_positions_of_merged_titles_the_later_waits() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let (from, to) = (
                new_movie(&fixture, None).await,
                new_movie(&fixture, None).await,
            );
            report(&fixture, ada.0, to, 10.0).await;
            let at = later(&fixture);
            let file = report(&fixture, ada.0, from, 20.0).await;
            fixture.watch().carry(from, to).await.unwrap();
            later(&fixture);
            let expected = [(to, at, stopped(file, 20))];
            assert_eq!(waiting(&fixture, link).await, expected);

            // So does when one was cleared.
            let gone = new_movie(&fixture, None).await;
            report(&fixture, ada.0, gone, 30.0).await;
            let between = later(&fixture);
            later(&fixture);
            let watch = fixture.watch();
            watch.clear_progress(ada.0, gone).await.unwrap();
            let kept = new_movie(&fixture, None).await;
            watch.carry(gone, kept).await.unwrap();
            let older = event(kept, between, stopped(file, 50));
            assert!(fixture.sync().receive(link, vec![older]).await.unwrap());
            assert_eq!(state(&fixture, ada.0, kept).await, None);
        }

        #[tokio::test]
        async fn a_play_from_stacks_counts_once_and_is_not_sent_back() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let movie = new_movie(&fixture, None).await;
            report(&fixture, ada.0, movie, 40.0).await;
            let link = linked(&fixture, ada).await;
            let at = later(&fixture);
            let first = due(&fixture, link).await;
            sent(&fixture, &first).await;

            let play = event(movie, at, watched(at));
            let sync = fixture.sync();
            let twice = vec![play.clone(), play.clone()];
            assert!(sync.receive(link, twice).await.unwrap());
            assert!(sync.receive(link, vec![play]).await.unwrap());
            let row = state(&fixture, ada.0, movie).await.unwrap();
            assert!(row.is_finished());
            assert_eq!((row.play_count, row.last_played_at), (1, at));

            let (_, episodes) = new_episodes(&fixture, 1).await;
            let second = event(episodes[0], at, BY_HAND);
            assert!(sync.receive(link, vec![second]).await.unwrap());
            let row = state(&fixture, ada.0, episodes[0]).await.unwrap();
            assert_eq!((row.target, row.play_count), (episodes[0], 1));
            assert_eq!(waiting(&fixture, link).await, []);
        }

        #[tokio::test]
        async fn unwatched_on_stacks_forgets_the_title() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let (gone, kept) = (
                new_movie(&fixture, None).await,
                new_movie(&fixture, None).await,
            );
            let both = [gone, kept];
            fixture.watch().mark_played(ada.0, &both).await.unwrap();
            let at = later(&fixture);
            // Started again since: where to resume it stays.
            later(&fixture);
            report(&fixture, ada.0, kept, 30.0).await;

            let changes = both.map(|title| event(title, at, WatchChange::Unwatched));
            let sync = fixture.sync();
            assert!(sync.receive(link, changes.to_vec()).await.unwrap());
            assert_eq!(state(&fixture, ada.0, gone).await, None);
            let row = state(&fixture, ada.0, kept).await.unwrap();
            assert_eq!((row.completed, row.play_count), (false, 0));
            assert!(row.is_resumable());
            assert_eq!(waiting(&fixture, link).await.len(), 2, "only the marks");
        }

        #[tokio::test]
        async fn the_newest_change_wins_whichever_arrives_first() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            let sync = fixture.sync();
            let times: Vec<_> = (0..6).map(|_| later(&fixture)).collect();

            // Theirs arrive in the wrong order.
            let unwatched = event(movie, times[1], WatchChange::Unwatched);
            let older = event(movie, times[0], BY_HAND);
            assert!(sync.receive(link, vec![unwatched, older]).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, movie).await, 0);

            // Ours is newer than what arrives after it.
            fixture.watch().mark_played(ada.0, &[movie]).await.unwrap();
            let older = event(movie, times[3], WatchChange::Unwatched);
            assert!(sync.receive(link, vec![older]).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, movie).await, 1);

            let now = later(&fixture);
            fixture
                .watch()
                .mark_unplayed(ada.0, &[movie])
                .await
                .unwrap();
            let older = event(movie, times[4], BY_HAND);
            assert!(sync.receive(link, vec![older]).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, movie).await, 0);

            let newer = event(movie, now + TimeDelta::seconds(1), BY_HAND);
            assert!(sync.receive(link, vec![newer]).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, movie).await, 1);
        }

        #[tokio::test]
        async fn an_event_without_a_title_is_dealt_with_and_an_ended_link_takes_none() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let movie = new_movie(&fixture, None).await;
            let at = later(&fixture);
            let sync = fixture.sync();

            let dropped = ReceivedChange {
                target: None,
                ..event(movie, at, BY_HAND)
            };
            assert!(sync.receive(link, vec![dropped.clone()]).await.unwrap());
            // The id is spent, whatever it would mean by now.
            let repeated = ReceivedChange {
                target: Some(movie),
                ..dropped
            };
            assert!(sync.receive(link, vec![repeated]).await.unwrap());
            assert_eq!(fixture.watch().count_by_user(ada.0).await.unwrap(), 0);

            fixture.links().end_for_user(ada.0, at).await.unwrap();
            assert!(!sync.links().await.unwrap().contains(&link));
            let late = event(movie, at, BY_HAND);
            assert!(!sync.receive(link, vec![late]).await.unwrap());
            assert!(!sync.receive(Uuid::new_v4(), vec![]).await.unwrap());
            fixture.watch().mark_played(ada.0, &[movie]).await.unwrap();
            assert_eq!(waiting(&fixture, link).await, []);
        }

        #[tokio::test]
        async fn what_waits_and_when_it_changed_follow_a_merged_title() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let (_, episodes) = new_episodes(&fixture, 4).await;
            let (from, to) = (episodes[0], episodes[1]);
            let (gone, here) = (episodes[2], episodes[3]);
            let watch = fixture.watch();
            let played = later(&fixture);
            watch.mark_played(ada.0, &[from]).await.unwrap();
            let old = later(&fixture);
            watch.mark_played(ada.0, &[gone]).await.unwrap();
            let unmarked = later(&fixture);
            watch.mark_unplayed(ada.0, &[gone]).await.unwrap();

            watch.carry(from, to).await.unwrap();
            watch.carry(gone, here).await.unwrap();
            let expected = [
                (to, played, BY_HAND),
                (here, old, BY_HAND),
                (here, unmarked, WatchChange::Unwatched),
            ];
            assert_eq!(waiting(&fixture, link).await, expected);

            let older = [event(here, old, BY_HAND), event(to, old, BY_HAND)];
            let sync = fixture.sync();
            assert!(sync.receive(link, older.to_vec()).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, here).await, 0, "unwatched since");
            assert_eq!(plays(&fixture, ada.0, to).await, 2);

            // Both were recorded: the later stays.
            watch.carry(to, here).await.unwrap();
            let between = event(here, old, WatchChange::Unwatched);
            assert!(sync.receive(link, vec![between]).await.unwrap());
            assert_eq!(plays(&fixture, ada.0, here).await, 2);
        }

        #[tokio::test]
        async fn a_title_is_asked_for_when_it_is_new_or_is_named_anew() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            new_movie(&fixture, Some(1)).await;
            let unnamed = new_movie(&fixture, None).await;
            let (show, episodes) = new_episodes(&fixture, 2).await;
            let link = linked(&fixture, ada).await;
            assert_eq!(asked(&fixture, link).await, [], "both told their history");

            let movie = new_movie(&fixture, Some(3)).await;
            assert_eq!(asked(&fixture, link).await, [movie]);
            settled(&fixture, link, None).await;
            assert_eq!(asked(&fixture, link).await, []);

            let WatchTarget::Movie { movie_id } = unnamed else {
                panic!("a movie");
            };
            identify(&fixture, movie_id, Some(4)).await;
            let stale = fixture.sync().titles_to_ask(link, 100).await.unwrap();
            assert_eq!(stale.len(), 1);
            identify(&fixture, movie_id, Some(5)).await;
            let answers = stale
                .into_iter()
                .map(|asked| TitleAnswer {
                    asked,
                    state: None,
                    position: None,
                })
                .collect();
            let now = fixture.clock().now();
            fixture.sync().settle(link, now, answers).await.unwrap();
            assert_eq!(asked(&fixture, link).await, [unnamed], "renamed meanwhile");
            settled(&fixture, link, None).await;

            let pin = $crate::models::ProviderPin::Anilist(6);
            let admin = $crate::models::PinSource::Admin;
            let shows = fixture.shows();
            assert!(shows.set_pinned_ref(show, &pin, admin).await.unwrap());
            let found = asked(&fixture, link).await;
            assert_eq!(found.len(), 2);
            assert!(episodes.iter().all(|episode| found.contains(episode)));
            let one = fixture.sync().titles_to_ask(link, 1).await.unwrap();
            assert_eq!(one.len(), 1);
        }

        #[tokio::test]
        async fn a_title_that_cannot_be_told_by_any_id_is_asked_for_once_it_can() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let movie = new_movie(&fixture, Some(1)).await;
            let link = linked(&fixture, ada).await;
            let WatchTarget::Movie { movie_id } = movie else {
                panic!("a movie");
            };
            identify(&fixture, movie_id, None).await;
            fixture.watch().mark_played(ada.0, &[movie]).await.unwrap();
            let sync = fixture.sync();
            let made = due(&fixture, link).await;
            let ids: Vec<Uuid> = made.iter().map(|change| change.id).collect();
            sync.postpone(&ids).await.unwrap();
            assert_eq!(waiting(&fixture, link).await, []);
            assert_eq!(asked(&fixture, link).await, []);

            identify(&fixture, movie_id, Some(1)).await;
            assert_eq!(asked(&fixture, link).await, [movie], "the same id again");
        }

        /// Nothing of the title that goes was ever told, and the one that stays
        /// was compared before it had that history.
        #[tokio::test]
        async fn a_title_is_asked_for_again_with_the_history_of_one_merged_into_it() {
            let fixture = $setup().await;
            let (ada, bob) = (fixture.new_session().await, fixture.new_session().await);
            let kept = new_movie(&fixture, Some(1)).await;
            let gone = new_movie(&fixture, None).await;
            let link = linked(&fixture, ada).await;
            let other = linked(&fixture, bob).await;
            let at = later(&fixture);
            fixture.watch().mark_played(ada.0, &[gone]).await.unwrap();
            let sync = fixture.sync();
            let made = due(&fixture, link).await;
            let ids: Vec<Uuid> = made.iter().map(|change| change.id).collect();
            sync.postpone(&ids).await.unwrap();
            assert_eq!(asked(&fixture, link).await, []);

            fixture.watch().carry(gone, kept).await.unwrap();
            assert_eq!(asked(&fixture, link).await, [kept]);
            assert_eq!(asked(&fixture, other).await, [], "Bob watched neither");
            settled(&fixture, link, None).await;
            assert_eq!(waiting(&fixture, link).await, [(kept, at, history(1, at))]);
            assert_eq!(asked(&fixture, link).await, []);
        }

        #[tokio::test]
        async fn an_answer_is_merged_and_what_stacks_lacks_waits() {
            let fixture = $setup().await;
            let ada = fixture.new_session().await;
            let link = linked(&fixture, ada).await;
            let sync = fixture.sync();

            let at = later(&fixture);
            let theirs = new_movie(&fixture, Some(1)).await;
            let state_of_theirs = StacksWatchState {
                plays: 3,
                last_watched_at: Some(at),
                changed_at: at,
            };
            settled(&fixture, link, Some(state_of_theirs)).await;
            let row = state(&fixture, ada.0, theirs).await.unwrap();
            assert_eq!((row.play_count, row.last_played_at), (3, at));
            assert_eq!(waiting(&fixture, link).await, []);

            let ours = new_movie(&fixture, Some(2)).await;
            fixture.watch().mark_played(ada.0, &[ours]).await.unwrap();
            let made = due(&fixture, link).await;
            let ids: Vec<Uuid> = made.iter().map(|change| change.id).collect();
            sync.forget_waiting(&ids).await.unwrap();
            settled(&fixture, link, None).await;
            assert_eq!(waiting(&fixture, link).await, [(ours, at, history(1, at))]);

            // An ended link is settled with nobody.
            let other = new_movie(&fixture, Some(3)).await;
            let titles = sync.titles_to_ask(link, 100).await.unwrap();
            let answers = titles
                .into_iter()
                .map(|asked: TitleToAsk| TitleAnswer {
                    asked,
                    state: Some(state_of_theirs),
                    position: None,
                })
                .collect();
            fixture.links().end_for_user(ada.0, at).await.unwrap();
            sync.settle(link, at, answers).await.unwrap();
            assert_eq!(state(&fixture, ada.0, other).await, None);
        }
    };
}
