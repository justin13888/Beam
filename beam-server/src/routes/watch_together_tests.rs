//! Subcutaneous tests for `/v1/watch-rooms` (ADR-0028): the served router, the
//! real rooms and the real access service over in-memory stores. The rules of
//! a room are `services::watch_together`'s to test; these ask who gets in, what
//! somebody who does not is told, and what the event stream sends.

use std::sync::Arc;

use beam_auth::utils::models::CreateUser;
use beam_auth::utils::session_store::SessionData;
use beam_domain::models::access::{AccessPolicy, LibraryAccess};
use beam_domain::models::movie::CreateMovie;
use beam_domain::models::show::{CreateEpisode, CreateShow};
use beam_domain::repositories::file::in_memory::InMemoryFileRepository;
use beam_domain::repositories::movie::in_memory::InMemoryMovieRepository;
use beam_domain::repositories::show::in_memory::InMemoryShowRepository;
use beam_domain::repositories::{MovieRepository, ShowRepository};
use beam_domain::services::TestClock;
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};
use serde_json::{Value, json};
use uuid::Uuid;

use super::TICK;
use crate::routes::test_support::{
    WithSession, access_over, make_app_state_with_clock, served_client,
};
use crate::services::stream_access::RECHECK_INTERVAL;
use crate::state::{AppServices, AppState};

const ROOM_NOT_FOUND: &str = "https://beam.justinchung.net/reference/errors/#watch-room-not-found";
const MEDIA_NOT_FOUND: &str = "https://beam.justinchung.net/reference/errors/#media-not-found";
const HOST_REQUIRED: &str = "https://beam.justinchung.net/reference/errors/#watch-host-required";
const VALIDATION_FAILED: &str = "https://beam.justinchung.net/reference/errors/#validation-failed";
const TOO_MANY_ROOMS: &str = "https://beam.justinchung.net/reference/errors/#too-many-watch-rooms";
const ROOM_FULL: &str = "https://beam.justinchung.net/reference/errors/#watch-room-full";

struct Fixture {
    state: AppState,
    clock: Arc<TestClock>,
    movie_id: Uuid,
    show_id: Uuid,
    season_id: Uuid,
    episode_id: Uuid,
}

/// Somebody signed in.
struct Viewer {
    user_id: Uuid,
    token: String,
    client: TestClient<AppState>,
}

impl Fixture {
    async fn new() -> Self {
        let clock = Arc::new(TestClock::starting_at(chrono::Utc::now()));
        let base = make_app_state_with_clock(|_| {}, clock.clone());
        let files = Arc::new(InMemoryFileRepository::default());
        let movies = Arc::new(InMemoryMovieRepository::with_files(files.clone()));
        let shows = Arc::new(InMemoryShowRepository::with_files(files.clone()));
        let movie = movies
            .find_or_create_by_identity(CreateMovie::new("Heat".to_owned(), Some(1995), None))
            .await
            .unwrap();
        let show = shows
            .find_or_create_by_identity(CreateShow::new("Dark".to_owned(), Some(2017)))
            .await
            .unwrap();
        let season = shows.find_or_create_season(show.id, 1).await.unwrap();
        let episode = shows
            .find_or_create_episode(CreateEpisode {
                season_id: season.id,
                numbering: beam_domain::utils::media_path::EpisodeNumbering::Standard,
                episode_number: 1,
                title: "Secrets".to_owned(),
                air_date: None,
                runtime: None,
            })
            .await
            .unwrap();
        let services = AppServices {
            access: access_over(movies.clone(), shows.clone(), files),
            movie_repo: movies,
            show_repo: shows,
            ..base.services.clone()
        };
        let state = AppState::with_clock(
            base.config.clone(),
            services,
            base.probe.clone(),
            clock.clone(),
            None,
        );
        Self {
            state,
            clock,
            movie_id: movie.id,
            show_id: show.id,
            season_id: season.id,
            episode_id: episode.id,
        }
    }

    async fn sign_in(&self, name: &str) -> Viewer {
        let user = self
            .state
            .services
            .user_repo
            .create(CreateUser {
                oidc_issuer: "https://test.example".to_owned(),
                oidc_subject: name.to_owned(),
                email: Some(format!("{name}@example.com")),
                display_name: name.to_owned(),
                avatar_url: None,
                is_admin: false,
            })
            .await
            .unwrap();
        let session = SessionData {
            user_id: user.id.to_string(),
            ..SessionData::default()
        };
        let token = self
            .state
            .services
            .session_store
            .create(&session, 86_400, 86_400)
            .await
            .unwrap();
        Viewer {
            user_id: user.id,
            client: served_client(self.state.clone()).with_session(&token),
            token,
        }
    }

    /// Lets `viewer` see nothing from here on.
    async fn hide_everything(&self, viewer: &Viewer) {
        let nothing = AccessPolicy {
            libraries: LibraryAccess::Only(Default::default()),
            ..AccessPolicy::unrestricted()
        };
        let access = &self.state.services.access;
        access.replace(viewer.user_id, &nothing).await.unwrap();
    }

    /// Lets time pass while a stream is being read beside this.
    async fn pass(&self, time: std::time::Duration) {
        while self.clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
        self.clock.advance(time);
        tokio::task::yield_now().await;
    }
}

/// A place in a room, as the wire names it.
struct Place {
    room: String,
    participant: String,
}

impl Place {
    fn of(joined: &Value) -> Self {
        Self {
            room: joined["room"]["id"].as_str().unwrap().to_owned(),
            participant: joined["participant_id"].as_str().unwrap().to_owned(),
        }
    }

    fn path(&self, rest: &str) -> String {
        format!("/v1/watch-rooms/{}{rest}", self.room)
    }

    fn participant_path(&self) -> String {
        self.path(&format!("/participants/{}", self.participant))
    }
}

impl Viewer {
    async fn create(&self, title_id: Uuid) -> TestResponse {
        let body = json!({"title_id": title_id, "position_secs": 12.5});
        self.client.post("/v1/watch-rooms").json(&body).send().await
    }

    async fn host(&self, title_id: Uuid) -> Place {
        let created = self.create(title_id).await;
        Place::of(&created.assert_status(StatusCode::OK).json())
    }

    async fn try_join(&self, room: &str) -> TestResponse {
        self.client
            .post(&format!("/v1/watch-rooms/{room}/participants"))
            .json(&json!({}))
            .send()
            .await
    }

    async fn join(&self, room: &str) -> Place {
        let joined = self.try_join(room).await;
        Place::of(&joined.assert_status(StatusCode::OK).json())
    }

    async fn put(&self, path: &str, body: Value) -> TestResponse {
        self.client.put(path).json(&body).send().await
    }
}

#[tokio::test]
async fn two_people_share_what_one_of_them_does() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let ben = fixture.sign_in("Ben").await;
    let created: Value = ana
        .create(fixture.episode_id)
        .await
        .assert_status(StatusCode::OK)
        .json();
    let room = &created["room"];
    assert_eq!(room["title_id"], fixture.episode_id.to_string());
    assert_eq!(room["media_id"], fixture.show_id.to_string());
    assert_eq!(room["position_secs"], 12.5);
    assert_eq!(room["is_playing"], false);
    assert_eq!(
        room["settings"],
        json!({"controls": "everyone", "on_stall": "wait"})
    );

    let place = ben.join(room["id"].as_str().unwrap()).await;
    let playback = json!({"is_playing": true, "position_secs": 40.0});
    ben.put(&place.path("/playback"), playback)
        .await
        .assert_status(StatusCode::OK);

    let ana_path = Place::of(&created).participant_path();
    let seen: Value = ana
        .put(&ana_path, json!({"is_stalled": false}))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(seen["is_playing"], true);
    assert_eq!(seen["position_secs"], 40.0);
    let people: Vec<_> = seen["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["is_host"].as_bool().unwrap()))
        .collect();
    assert_eq!(people, [("Ana", true), ("Ben", false)]);
    // A name is all the others learn of a person.
    let sent = seen.to_string();
    assert!(!sent.contains("example.com"));
    assert!(!sent.contains(&ben.user_id.to_string()));
}

/// The one thing an invitation must not do: every operation answers somebody
/// who may not see the title exactly as it answers a room that never was.
#[tokio::test]
async fn somebody_who_may_not_see_the_title_learns_nothing_from_an_invitation() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let kid = fixture.sign_in("Kid").await;
    let place = ana.host(fixture.movie_id).await;
    fixture.hide_everything(&kid).await;

    let refusals = async |room: &str| {
        let of = |rest: &str| format!("/v1/watch-rooms/{room}{rest}");
        let participant = of(&format!("/participants/{}", place.participant));
        let playback = json!({"is_playing": true, "position_secs": 1.0});
        let settings = json!({"controls": "host", "on_stall": "wait"});
        let events = kid.client.get(&format!("{participant}/events"));
        let answers = [
            kid.try_join(room).await,
            kid.put(&participant, json!({"is_stalled": true})).await,
            kid.client.delete(&participant).send().await,
            events.send().await,
            kid.put(&of("/playback"), playback).await,
            kid.put(&of("/settings"), settings).await,
        ];
        answers.map(|answer| {
            let answer = answer
                .assert_status(StatusCode::NOT_FOUND)
                .assert_problem_type(ROOM_NOT_FOUND);
            answer.text().replace(room, "ROOM")
        })
    };
    let hidden = refusals(&place.room).await;
    let missing = refusals(&Uuid::from_u128(1).to_string()).await;
    assert_eq!(hidden, missing);

    // Nor can they find out by making a room of their own.
    let hidden = kid.create(fixture.movie_id).await;
    let missing = kid.create(Uuid::from_u128(1)).await;
    let hidden = hidden
        .assert_status(StatusCode::NOT_FOUND)
        .assert_problem_type(MEDIA_NOT_FOUND);
    assert_eq!(
        hidden
            .text()
            .replace(&fixture.movie_id.to_string(), "TITLE"),
        missing
            .text()
            .replace(&Uuid::from_u128(1).to_string(), "TITLE")
    );
}

#[tokio::test]
async fn a_room_plays_a_movie_or_an_episode_and_nothing_else() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    ana.host(fixture.movie_id).await;
    for id in [fixture.show_id, fixture.season_id, Uuid::from_u128(1)] {
        ana.create(id)
            .await
            .assert_status(StatusCode::NOT_FOUND)
            .assert_problem_type(MEDIA_NOT_FOUND);
    }
}

#[tokio::test]
async fn a_position_before_the_start_is_refused_and_moves_nobody() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let body = json!({"title_id": fixture.movie_id, "position_secs": -1.0});
    let created = ana.client.post("/v1/watch-rooms").json(&body).send().await;
    created
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_problem_type(VALIDATION_FAILED);

    let place = ana.host(fixture.movie_id).await;
    let playback = json!({"is_playing": true, "position_secs": -0.5});
    let refused = ana.put(&place.path("/playback"), playback).await;
    let refused: Value = refused
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_problem_type(VALIDATION_FAILED)
        .json();
    assert_eq!(refused["errors"][0]["pointer"], "/position_secs");
    let stalled = json!({"is_stalled": false});
    let room: Value = ana.put(&place.participant_path(), stalled).await.json();
    assert_eq!(room["is_playing"], false);
    assert_eq!(room["position_secs"], 12.5);
}

#[tokio::test]
async fn a_guest_may_not_control_a_room_its_host_keeps_to_themselves() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let ben = fixture.sign_in("Ben").await;
    let place = ana.host(fixture.movie_id).await;
    ben.join(&place.room).await;
    let host_only = json!({"controls": "host", "on_stall": "carry_on"});
    let settings = place.path("/settings");
    ben.put(&settings, host_only.clone())
        .await
        .assert_status(StatusCode::CONFLICT)
        .assert_problem_type(HOST_REQUIRED);
    let room: Value = ana
        .put(&settings, host_only.clone())
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(room["settings"], host_only);

    let playback = json!({"is_playing": true, "position_secs": 1.0});
    ben.put(&place.path("/playback"), playback)
        .await
        .assert_status(StatusCode::CONFLICT)
        .assert_problem_type(HOST_REQUIRED);
}

#[tokio::test]
async fn a_user_with_enough_rooms_is_told_so() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    for _ in 0..crate::services::watch_together::MAX_ROOMS_PER_USER {
        ana.host(fixture.movie_id).await;
    }
    ana.create(fixture.movie_id)
        .await
        .assert_status(StatusCode::CONFLICT)
        .assert_problem_type(TOO_MANY_ROOMS);
}

#[tokio::test]
async fn somebody_invited_to_a_full_room_is_told_so() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let ben = fixture.sign_in("Ben").await;
    let place = ana.host(fixture.movie_id).await;
    // Each tab without a place takes one of its own.
    for _ in 1..crate::services::watch_together::MAX_PARTICIPANTS {
        ana.join(&place.room).await;
    }
    ben.try_join(&place.room)
        .await
        .assert_status(StatusCode::CONFLICT)
        .assert_problem_type(ROOM_FULL);
}

#[tokio::test]
async fn a_visitor_who_is_not_signed_in_is_refused() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let place = ana.host(fixture.movie_id).await;
    let nobody = served_client(fixture.state.clone());
    nobody
        .post(&place.path("/participants"))
        .json(&json!({}))
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    nobody
        .get(&format!("{}/events", place.participant_path()))
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_stream_sends_the_room_at_each_change_and_ends_when_its_reader_leaves() {
    let fixture = Fixture::new().await;
    let ana = fixture.sign_in("Ana").await;
    let ben = fixture.sign_in("Ben").await;
    let place = ana.host(fixture.movie_id).await;
    let seat = ben.join(&place.room).await;

    let events_path = format!("{}/events", seat.participant_path());
    let reading = ben.client.get(&events_path).send();
    let acting = async {
        fixture.pass(TICK).await;
        let playback = json!({"is_playing": true, "position_secs": 3.0});
        ana.put(&place.path("/playback"), playback).await;
        // Time passing is not a change.
        fixture.pass(TICK).await;
        fixture.pass(TICK).await;
        ben.client.delete(&seat.participant_path()).send().await
    };
    let (response, left) = tokio::join!(reading, acting);
    left.assert_status(StatusCode::NO_CONTENT);

    let response = response.assert_status(StatusCode::OK);
    assert_eq!(response.header("content-type"), Some("text/event-stream"));
    assert_eq!(response.header("cache-control"), Some("no-cache"));
    assert_eq!(response.header("x-accel-buffering"), Some("no"));
    let sent: Vec<Value> = response.events().iter().map(|e| e.json()).collect();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    assert_eq!(sent[0]["is_playing"], false);
    assert_eq!(sent[0]["participants"][1]["is_connected"], true);
    assert_eq!(sent[1]["is_playing"], true);
    assert_eq!(sent[1]["position_secs"], 3.0);
}

/// FR-610 holds for a stream already open, as it does for a file being sent.
#[tokio::test]
async fn an_open_stream_ends_when_its_reader_may_no_longer_have_it() {
    #[derive(Clone, Copy, Debug)]
    enum Cause {
        TitleHidden,
        SessionEnded,
    }
    for cause in [Cause::TitleHidden, Cause::SessionEnded] {
        let fixture = Fixture::new().await;
        let ana = fixture.sign_in("Ana").await;
        let ben = fixture.sign_in("Ben").await;
        let place = ana.host(fixture.movie_id).await;
        let seat = ben.join(&place.room).await;

        let events_path = format!("{}/events", seat.participant_path());
        let reading = ben.client.get(&events_path).send();
        let acting = async {
            fixture.pass(TICK).await;
            match cause {
                Cause::TitleHidden => fixture.hide_everything(&ben).await,
                Cause::SessionEnded => {
                    let sessions = &fixture.state.services.session_store;
                    sessions.delete(&ben.token).await.unwrap();
                }
            }
            fixture.pass(RECHECK_INTERVAL).await;
        };
        let (response, ()) = tokio::join!(reading, acting);
        assert_eq!(response.events().len(), 1, "{cause:?}");

        let stalled = json!({"is_stalled": false});
        let room: Value = ana.put(&place.participant_path(), stalled).await.json();
        let ben_after = room["participants"].get(1);
        match cause {
            Cause::TitleHidden => assert_eq!(ben_after, None),
            // Signed in again within the linger, he has his place back.
            Cause::SessionEnded => assert_eq!(ben_after.unwrap()["is_connected"], false),
        }
    }
}
