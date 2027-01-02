//! Syncing watched titles and resume positions through the served router, from both sides: what a
//! user does in their browser, and events of a Stacks server that are signed
//! for real. The stores keep what a restart would.

use std::time::Duration;

use beam_auth::utils::models::User;
use beam_domain::models::enrichment::FieldLocks;
use beam_domain::models::file::MediaFileContent;
use beam_domain::models::movie::{CreateMovie, CreateMovieEntry};
use beam_domain::models::show::{CreateEpisode, CreateShow};
use beam_domain::models::stacks_link::{NewStacksPairing, RedeemedPairing, StacksAccount};
use beam_domain::providers::enrichment::{MovieEnrichment, ShowEnrichment};
use beam_domain::repositories::{
    MovieRepository as _, ShowRepository as _, StacksLinkRepository as _,
};
use beam_domain::services::Clock as _;
use beam_domain::utils::media_path::EpisodeNumbering;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use kynos::http::StatusCode;
use kynos::test::{TestClient, TestResponse};
use serde_json::{Value, json};
use stacks_link::wire::{
    LinkChange, LinkEvent, LinkEventBatch, LinkPlay, LinkPosition, LinkProgress, LinkTitle,
    LinkTitleIds, LinkUnwatched, WatchState,
};
use uuid::Uuid;

use super::stacks_test_support::{Servers, account, browser};
use crate::models::time::{instant, timestamp};
use crate::state::AppState;

const EVENTS: &str = "/v1/peer/events";

/// Both servers, and Ada signed in to Beam and linked with Stacks.
struct World {
    servers: Servers,
    state: AppState,
    ada: User,
    browser: TestClient<AppState>,
    link: Uuid,
}

fn tmdb(id: u64) -> LinkTitleIds {
    LinkTitleIds {
        tmdb: Some(id),
        ..LinkTitleIds::default()
    }
}

fn movie(id: u64) -> LinkTitle {
    LinkTitle::Movie { ids: tmdb(id) }
}

fn episode(show: u64, number: u32) -> LinkTitle {
    LinkTitle::Episode {
        show: tmdb(show),
        season: 1,
        number,
        air_date: None,
    }
}

fn play(title: LinkTitle, at: DateTime<Utc>) -> LinkEvent {
    let play = LinkPlay {
        title,
        watched_at: Some(timestamp(at)),
        by_hand: false,
        count: None,
    };
    LinkEvent::new(Uuid::new_v4(), timestamp(at), LinkChange::Play(play))
}

fn unwatched(title: LinkTitle, at: DateTime<Utc>) -> LinkEvent {
    let change = LinkChange::Unwatched(LinkUnwatched { title });
    LinkEvent::new(Uuid::new_v4(), timestamp(at), change)
}

fn position(position_secs: u64, duration_secs: u64) -> LinkPosition {
    LinkPosition {
        position_ms: position_secs * 1000,
        duration_ms: Some(duration_secs * 1000),
    }
}

fn progress(title: LinkTitle, at: DateTime<Utc>, position: Option<LinkPosition>) -> LinkEvent {
    let change = LinkChange::Progress(LinkProgress { title, position });
    LinkEvent::new(Uuid::new_v4(), timestamp(at), change)
}

/// The title of an event, and its plays when it is one: `Some(None)` is a
/// single play.
fn told(event: &LinkEvent) -> (LinkTitle, Option<Option<u32>>) {
    match event.clone().into_change() {
        Some(LinkChange::Play(play)) => (play.title, Some(play.count)),
        Some(LinkChange::Unwatched(unwatched)) => (unwatched.title, None),
        other => panic!("neither a play nor an unwatching: {other:?}"),
    }
}

impl World {
    async fn linked() -> Self {
        let servers = Servers::new();
        let state = servers.start();
        let ada = account(&state, "Ada", false).await;
        let browser = browser(&state, &ada).await;
        let link = link(&servers, &ada).await;
        Self {
            servers,
            state,
            ada,
            browser,
            link,
        }
    }

    fn now(&self) -> DateTime<Utc> {
        self.servers.clock.now()
    }

    /// Start the sending, and wait until there is nothing left to do.
    async fn running(&self) {
        let sync = self.state.services.stacks_link.as_ref().unwrap().sync();
        let sync = sync.clone();
        tokio::spawn(async move { sync.run().await });
        self.settled().await;
    }

    async fn settled(&self) {
        while self.servers.clock.waiter_count() == 0 {
            tokio::task::yield_now().await;
        }
    }

    /// Time passes, and what it was waited for is done.
    async fn after(&self, seconds: u64) {
        self.servers.clock.advance(Duration::from_secs(seconds));
        self.settled().await;
    }

    async fn movie(&self, tmdb_id: Option<u32>) -> Uuid {
        let movies = &self.servers.movies;
        let create = CreateMovie::new(Uuid::new_v4().to_string(), None, None);
        let movie = movies.find_or_create_by_identity(create).await.unwrap().id;
        if tmdb_id.is_some() {
            self.identify(movie, tmdb_id).await;
        }
        movie
    }

    async fn identify(&self, movie: Uuid, tmdb_id: Option<u32>) {
        let found = MovieEnrichment {
            tmdb_id,
            ..MovieEnrichment::default()
        };
        let movies = &self.servers.movies;
        let none = FieldLocks::none();
        movies.apply_enrichment(movie, &found, &none).await.unwrap();
    }

    /// A show, and its first `count` episodes.
    async fn show(&self, ids: ShowEnrichment, count: u32) -> (Uuid, Vec<Uuid>) {
        let shows = &self.servers.shows;
        let create = CreateShow::new(Uuid::new_v4().to_string(), None);
        let show = shows.find_or_create_by_identity(create).await.unwrap().id;
        let none = FieldLocks::none();
        shows.apply_enrichment(show, &ids, &none).await.unwrap();
        let season = shows.find_or_create_season(show, 1).await.unwrap().id;
        let mut episodes = Vec::new();
        for episode_number in 1..=count {
            let create = CreateEpisode {
                season_id: season,
                episode_number,
                title: String::new(),
                runtime: None,
                air_date: NaiveDate::from_ymd_opt(2018, 7, episode_number),
                numbering: EpisodeNumbering::Standard,
            };
            episodes.push(shows.find_or_create_episode(create).await.unwrap().id);
        }
        (show, episodes)
    }

    /// Play a movie to `position_secs` of 100.
    async fn plays(&self, movie_id: Uuid, position_secs: f64) {
        let file = self.file(movie_id, 100, None).await;
        self.reports(file, position_secs).await;
    }

    /// Put in a file of a movie, or one part of it.
    async fn file(&self, movie_id: Uuid, secs: u64, part_number: Option<u32>) -> Uuid {
        let entry = CreateMovieEntry {
            library_id: Uuid::nil(),
            movie_id,
            edition: None,
        };
        let entry = self.servers.movies.find_or_create_entry(entry).await;
        let mut file = beam_domain::test_utils::media_file(Uuid::new_v4(), "/media/film.mkv");
        file.content = Some(MediaFileContent::Movie {
            movie_entry_id: entry.unwrap().id,
            part_number,
        });
        file.duration = Some(Duration::from_secs(secs));
        let id = file.id;
        self.servers.files.files.lock().unwrap().insert(id, file);
        id
    }

    async fn reports(&self, file: Uuid, position_secs: f64) {
        let path = format!("/v1/files/{file}/progress");
        let report = json!({ "position_secs": position_secs });
        let response = self.browser.put(&path).json(&report).send().await;
        response.assert_status(StatusCode::OK);
    }

    async fn marks(&self, title: Uuid, watched: bool) {
        let path = format!("/v1/media/{title}/watched");
        let request = match watched {
            true => self.browser.put(&path),
            false => self.browser.delete(&path),
        };
        request.send().await.assert_status(StatusCode::NO_CONTENT);
    }

    /// What Beam's continue watching offers: each title's file and where in it.
    async fn resumes(&self) -> Vec<(Uuid, Uuid, f64)> {
        let request = self.browser.get("/v1/continue-watching");
        let shelf: Value = request.send().await.json();
        let items = shelf["items"].as_array().unwrap().iter();
        items
            .map(|item| {
                let id = |name: &str| item[name].as_str().unwrap().parse().unwrap();
                let position = item["position_secs"].as_f64().unwrap();
                (id("media_id"), id("file_id"), position)
            })
            .collect()
    }

    /// The positions Stacks was told of, each with when it was reached.
    fn positions(&self) -> Vec<(DateTime<Utc>, LinkTitle, Option<LinkPosition>)> {
        let events = self.servers.peer.events(self.link).into_iter();
        let progress = events.filter_map(|event| Some((event.at, event.progress?)));
        progress
            .map(|(at, it)| (instant(at), it.title, it.position))
            .collect()
    }

    /// How often Beam shows a title as played.
    async fn play_count(&self, title: Uuid) -> Value {
        let path = format!("/v1/media/{title}/progress");
        let state: Value = self.browser.get(&path).send().await.json();
        assert_eq!(state["played"], state["play_count"] != 0, "{state}");
        state["play_count"].clone()
    }

    async fn sent(&self, events: Vec<LinkEvent>) -> TestResponse {
        let batch = LinkEventBatch {
            link: self.link,
            events,
        };
        self.servers.call(&self.browser, EVENTS, &batch).await
    }

    async fn stacks_sends(&self, events: Vec<LinkEvent>) {
        let response = self.sent(events).await;
        response.assert_status(StatusCode::NO_CONTENT);
    }

    /// What Stacks was told, as [`told`].
    fn heard(&self) -> Vec<(LinkTitle, Option<Option<u32>>)> {
        let events = self.servers.peer.events(self.link);
        events.iter().map(told).collect()
    }
}

/// A link of `user`, as pairing makes one.
async fn link(servers: &Servers, user: &User) -> Uuid {
    let (link, now) = (Uuid::new_v4(), servers.clock.now());
    let until = now + TimeDelta::minutes(10);
    let pairing = NewStacksPairing {
        user_id: user.id,
        session_id: Uuid::new_v4(),
        code_hash: link.to_string(),
        expires_at: until,
    };
    let account = StacksAccount {
        id: user.id.to_string(),
        name: user.display_name.clone(),
    };
    let redeemed = RedeemedPairing { link, account };
    let links = &servers.links;
    links.begin_pairing(pairing, now).await.unwrap();
    let code = link.to_string();
    links.redeem(&code, redeemed, now, until).await.unwrap();
    assert!(links.activate(link, now).await.unwrap());
    link
}

#[tokio::test]
async fn what_a_linked_user_finishes_and_marks_reaches_stacks() {
    let world = World::linked().await;
    world.running().await;
    let film = world.movie(Some(550)).await;
    let ids = ShowEnrichment {
        tmdb_id: Some(1429),
        imdb_id: Some("tt2560140".to_owned()),
        tvdb_id: Some(267_440),
        anilist_id: Some(16498),
        ..ShowEnrichment::default()
    };
    let (show, _) = world.show(ids, 2).await;

    let at = timestamp(world.now());
    world.plays(film, 50.0).await;
    world.plays(film, 97.0).await;
    world.marks(show, true).await;
    world.marks(film, false).await;
    assert_eq!(world.heard(), [], "nothing waits for Stacks");
    world.after(5).await;

    let mut events = world.servers.peer.events(world.link);
    assert_eq!(events.len(), 4);
    // Both of a show's episodes are marked at once, in no order.
    events[1..3].sort_by_key(|event| serde_json::to_string(&told(event).0).unwrap());
    let film = json!({ "kind": "movie", "ids": { "tmdb": 550 } });
    let episode = |number: u32| {
        json!({
            "kind": "episode",
            "show": { "tmdb": 1429, "imdb": "tt2560140", "tvdb": 267_440, "anilist": 16498 },
            "season": 1,
            "number": number,
            "air_date": format!("2018-07-0{number}"),
        })
    };
    let expected = [
        json!({ "play": { "title": film, "watched_at": at } }),
        json!({ "play": { "title": episode(1), "by_hand": true } }),
        json!({ "play": { "title": episode(2), "by_hand": true } }),
        json!({ "unwatched": { "title": film } }),
    ];
    for (event, mut expected) in events.iter().zip(expected) {
        expected["id"] = json!(event.id);
        expected["at"] = json!(at);
        assert_eq!(serde_json::to_value(event).unwrap(), expected);
    }
    world.after(5).await;
    assert_eq!(world.heard().len(), 4, "each is sent once");
}

#[tokio::test]
async fn what_happens_while_stacks_is_down_arrives_later_in_order() {
    let world = World::linked().await;
    let (film, other) = (world.movie(Some(1)).await, world.movie(Some(2)).await);
    world
        .servers
        .peer
        .fail(Some(StatusCode::SERVICE_UNAVAILABLE));
    world.running().await;
    world.marks(film, true).await;
    world.after(5).await;
    world.marks(other, true).await;
    world.marks(film, false).await;
    let calls = world.servers.peer.calls();
    world.after(5).await;
    assert_eq!(
        world.servers.peer.calls(),
        calls,
        "it is left alone a while"
    );
    world.after(5).await;
    assert_eq!(world.servers.peer.calls(), calls + 1);

    world.servers.peer.fail(None);
    world.after(300).await;
    let single = Some(None);
    let expected = [(movie(1), single), (movie(2), single), (movie(1), None)];
    assert_eq!(world.heard(), expected);
}

#[tokio::test]
async fn each_wait_for_stacks_is_twice_the_last_up_to_five_minutes() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    world.marks(film, true).await;
    let peer = &world.servers.peer;
    peer.fail(Some(StatusCode::SERVICE_UNAVAILABLE));
    world.running().await;
    for (failures, wait) in (1..).zip([10, 20, 40, 80, 160, 300, 300]) {
        assert_eq!(peer.calls(), failures);
        world.after(wait - 5).await;
        assert_eq!(peer.calls(), failures, "before {wait} seconds are over");
        world.after(5).await;
        assert_eq!(peer.calls(), failures + 1, "after {wait} seconds");
    }
}

#[tokio::test]
async fn a_play_on_stacks_shows_here_and_counts_once() {
    let world = World::linked().await;
    world.running().await;
    let film = world.movie(Some(1)).await;
    let (_, episodes) = world.show(show_ids(7), 2).await;
    world.after(60).await;
    let earlier = world.now() - TimeDelta::hours(1);

    let first = play(movie(1), earlier);
    let events = vec![first.clone(), play(episode(7, 2), earlier), first.clone()];
    world.stacks_sends(events).await;
    world.stacks_sends(vec![first]).await;
    assert_eq!(world.play_count(film).await, 1);
    assert_eq!(world.play_count(episodes[0]).await, 0);
    assert_eq!(world.play_count(episodes[1]).await, 1);

    let gone = unwatched(episode(7, 2), world.now());
    world.stacks_sends(vec![gone]).await;
    assert_eq!(world.play_count(episodes[1]).await, 0);

    world.after(60).await;
    assert_eq!(world.heard(), [], "nothing is sent back");
}

fn show_ids(tmdb_id: u32) -> ShowEnrichment {
    ShowEnrichment {
        tmdb_id: Some(tmdb_id),
        ..ShowEnrichment::default()
    }
}

#[tokio::test]
async fn a_title_is_known_by_any_of_its_ids() {
    let world = World::linked().await;
    let anime = ShowEnrichment {
        anilist_id: Some(16498),
        ..ShowEnrichment::default()
    };
    let (_, episodes) = world.show(anime, 1).await;
    let title = LinkTitle::Episode {
        show: LinkTitleIds {
            tmdb: Some(1429),
            anilist: Some(16498),
            ..LinkTitleIds::default()
        },
        season: 1,
        number: 1,
        air_date: None,
    };
    world.stacks_sends(vec![play(title, world.now())]).await;
    assert_eq!(world.play_count(episodes[0]).await, 1);
}

#[tokio::test]
async fn a_time_in_the_future_counts_as_the_time_of_arrival() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let tomorrow = world.now() + TimeDelta::days(1);
    world.stacks_sends(vec![play(movie(1), tomorrow)]).await;
    world.servers.clock.advance(Duration::from_secs(1));
    let gone = unwatched(movie(1), world.now());
    world.stacks_sends(vec![gone]).await;
    assert_eq!(world.play_count(film).await, 0);
}

/// The answer is the same for a title that is here and for one that is not,
/// so an event reveals nothing of the library.
#[tokio::test]
async fn what_beam_cannot_use_is_acknowledged_and_dropped() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    world.file(film, 100, None).await;
    let now = world.now();
    let unknown = LinkEvent {
        progress: None,
        ..progress(movie(1), now, None)
    };
    let whole_show = LinkTitle::Show { ids: tmdb(7) };
    let unnamed = LinkTitle::Movie {
        ids: LinkTitleIds::default(),
    };
    for event in [
        progress(movie(2), now, Some(position(10, 100))),
        progress(movie(1), now, Some(position(10, 150))),
        unknown,
        play(whole_show, now),
        play(unnamed, now),
        play(movie(2), now),
        play(episode(7, 1), now),
    ] {
        let response = world.sent(vec![event]).await;
        response.assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(world.play_count(film).await, 0);
    assert_eq!(world.resumes().await, []);
}

/// Each side changed both titles while they could not reach each other. The
/// newest change stands on both, whatever arrives last.
#[tokio::test]
async fn the_newest_change_wins_when_the_servers_meet_again() {
    let world = World::linked().await;
    let (film, other) = (world.movie(Some(1)).await, world.movie(Some(2)).await);
    world.marks(film, true).await;
    world.servers.clock.advance(Duration::from_secs(60));
    let theirs = world.now();
    world.servers.clock.advance(Duration::from_secs(60));
    world.marks(film, false).await;
    world.marks(other, true).await;

    let events = vec![play(movie(1), theirs), unwatched(movie(2), theirs)];
    world.stacks_sends(events).await;
    assert_eq!(world.play_count(film).await, 0);
    assert_eq!(world.play_count(other).await, 1);
    world.running().await;
    let last: Vec<_> = world.heard().split_off(1);
    assert_eq!(last, [(movie(1), None), (movie(2), Some(None))]);
}

#[tokio::test]
async fn a_change_that_stacks_refuses_does_not_hold_up_the_others() {
    let world = World::linked().await;
    for id in 1..=3 {
        let film = world.movie(Some(id)).await;
        world.marks(film, true).await;
    }
    let sync = world.state.services.stacks_link.as_ref().unwrap();
    let waiting = sync.sync().waiting(world.link).await;
    world.servers.peer.refuse_event(waiting[1].id);
    world.running().await;
    let single = Some(None);
    assert_eq!(world.heard(), [(movie(1), single), (movie(3), single)]);
    assert!(sync.sync().waiting(world.link).await.is_empty());
}

/// Each is asked for on its own then, and the refused one counts as unknown to
/// Stacks.
#[tokio::test]
async fn a_title_that_stacks_refuses_does_not_hold_up_the_others() {
    let world = World::linked().await;
    world.running().await;
    let mut films = Vec::new();
    for id in 1..=3 {
        films.push(world.movie(Some(id)).await);
        world.servers.peer.holds(movie(id.into()), seen(&world, 2));
    }
    world.servers.peer.refuse_title(movie(2));
    world.after(60).await;

    let asked = world.servers.peer.asked();
    let sizes: Vec<_> = asked.iter().map(Vec::len).collect();
    assert_eq!(sizes, [3, 1, 1, 1]);
    for (film, plays) in films.into_iter().zip([2, 0, 2]) {
        assert_eq!(world.play_count(film).await, plays);
    }
    world.after(60).await;
    assert_eq!(world.servers.peer.asked().len(), 4, "none is asked again");
}

/// What Stacks says of a title watched `plays` times, the last time now.
fn seen(world: &World, plays: u32) -> WatchState {
    let now = Some(timestamp(world.now()));
    WatchState {
        index: 0,
        plays,
        last_watched_at: now,
        changed_at: now,
        position: None,
        position_changed_at: None,
    }
}

/// Two titles turn out to be one while an event of the first waits: it is
/// told as the one that stays.
#[tokio::test]
async fn an_event_of_a_merged_episode_is_sent_as_the_one_that_stays() {
    let world = World::linked().await;
    let (_, episodes) = world.show(show_ids(7), 2).await;
    world.marks(episodes[0], true).await;
    let shows = &world.servers.shows;
    let home = shows.rehome_episode(episodes[0], 1, 2).await.unwrap();
    assert_eq!(home.unwrap().id, episodes[1]);
    // As Stacks answers once it has the event.
    let title = LinkTitle::Episode {
        show: tmdb(7),
        season: 1,
        number: 2,
        air_date: Some("2018-07-02".parse().unwrap()),
    };
    world.servers.peer.holds(title, seen(&world, 1));
    world.running().await;
    let [(LinkTitle::Episode { number, .. }, Some(None))] = world.heard()[..] else {
        panic!("one play of an episode: {:?}", world.heard());
    };
    assert_eq!(number, 2);
    assert_eq!(world.play_count(episodes[1]).await, 1);
}

#[tokio::test]
async fn the_first_link_sends_every_watched_title_even_over_a_restart() {
    let servers = Servers::new();
    let state = servers.start();
    let ada = account(&state, "Ada", false).await;
    let browser = browser(&state, &ada).await;
    let mut world = World {
        servers,
        state,
        ada,
        browser,
        link: Uuid::nil(),
    };
    for id in 1..=250 {
        let film = world.movie(Some(id)).await;
        world.marks(film, true).await;
        if id == 1 {
            world.plays(film, 10.0).await;
            world.marks(film, true).await;
        }
        world.servers.clock.advance(Duration::from_secs(1));
    }
    let unnamed = world.movie(None).await;
    world.marks(unnamed, true).await;
    world.link = link(&world.servers, &world.ada).await;

    // Stacks goes down after the first batch, and then Beam does.
    world.servers.peer.fail_after(1);
    world.running().await;
    assert_eq!(world.heard().len(), 100);
    world.servers.peer.fail(None);
    let restarted = world.servers.start();
    let sync = restarted.services.stacks_link.as_ref().unwrap();
    let sync = sync.sync().clone();
    tokio::spawn(async move { sync.run().await });
    while world.heard().len() < 250 {
        tokio::task::yield_now().await;
    }

    let expected: Vec<_> = (1..=250)
        .map(|id| (movie(id), Some(Some(if id == 1 { 2 } else { 1 }))))
        .collect();
    assert_eq!(world.heard(), expected);
    let first = world.servers.peer.events(world.link).remove(0);
    let watched_at = first.play.unwrap().watched_at;
    assert_eq!(watched_at, Some(first.at), "dated by the last play");
    assert_eq!(world.servers.peer.asked().len(), 0, "Stacks sends its own");
}

#[tokio::test]
async fn stacks_is_asked_for_titles_that_are_added_or_named() {
    let world = World::linked().await;
    let old = world.movie(None).await;
    world.marks(old, true).await;
    world.running().await;
    assert_eq!(world.heard(), [], "there is no id to tell it by");

    let state = seen(&world, 3);
    let only_started = WatchState {
        plays: 0,
        last_watched_at: None,
        changed_at: None,
        ..state.clone()
    };
    world.servers.peer.holds(movie(120), state);
    world.servers.peer.holds(movie(5), only_started);
    let mut films = Vec::new();
    for id in 1..=120 {
        films.push(world.movie(Some(id)).await);
    }
    world.identify(old, Some(200)).await;
    world.after(60).await;

    let asked = world.servers.peer.asked();
    assert_eq!(asked.iter().map(Vec::len).sum::<usize>(), 121);
    assert!(asked.iter().all(|batch| batch.len() <= 100));
    assert_eq!(world.play_count(films[119]).await, 3);
    assert_eq!(world.play_count(films[4]).await, 0);
    world.after(60).await;
    assert_eq!(world.servers.peer.asked().len(), asked.len(), "once each");
    assert_eq!(world.heard(), [(movie(200), Some(Some(1)))]);
}

#[tokio::test]
async fn nothing_is_sent_for_a_disabled_user_until_they_are_enabled() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    world.marks(film, true).await;
    let users = &world.state.services.user_repo;
    users.set_disabled(world.ada.id, true).await.unwrap();
    world.running().await;
    assert_eq!(world.servers.peer.calls(), 0);
    users.set_disabled(world.ada.id, false).await.unwrap();
    world.after(5).await;
    assert_eq!(world.heard().len(), 1);
}

#[tokio::test]
async fn a_link_that_stacks_ended_ends_here() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    world.marks(film, true).await;
    world.servers.peer.has_ended(world.link);
    world.running().await;
    assert_eq!(world.servers.links.find(world.link).await.unwrap(), None);
    assert_eq!(world.play_count(film).await, 1, "history stays");
}

/// A player reports every ten seconds and then stops.
#[tokio::test]
async fn where_a_linked_user_is_reaches_stacks_every_thirty_seconds_and_once_they_stop() {
    let world = World::linked().await;
    world.running().await;
    let film = world.movie(Some(1)).await;
    let file = world.file(film, 100, None).await;
    let begun = world.now();
    for tick in 1..=9 {
        world.reports(file, f64::from(tick * 10)).await;
        for _ in 0..2 {
            world.after(5).await;
        }
    }
    for _ in 0..12 {
        world.after(5).await;
    }
    let sent = |secs, reached| {
        let at = begun + TimeDelta::seconds(secs);
        (at, movie(1), Some(position(reached, 100)))
    };
    // The last of each thirty seconds, and then where they stopped.
    let expected = [sent(20, 30), sent(50, 60), sent(80, 90)];
    assert_eq!(world.positions(), expected);

    let path = format!("/v1/media/{film}/progress");
    let cleared = world.now();
    let response = world.browser.delete(&path).send().await;
    response.assert_status(StatusCode::NO_CONTENT);
    for _ in 0..6 {
        world.after(5).await;
    }
    let last = world.positions().pop().unwrap();
    assert_eq!(last, (cleared, movie(1), None));
}

#[tokio::test]
async fn watching_goes_on_while_stacks_is_down_and_only_the_last_position_is_sent() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let file = world.file(film, 100, None).await;
    world
        .servers
        .peer
        .fail(Some(StatusCode::SERVICE_UNAVAILABLE));
    world.running().await;
    for secs in 1..=90 {
        world.reports(file, f64::from(secs)).await;
        world.after(5).await;
    }
    let reached = world.now() - TimeDelta::seconds(5);
    assert!(world.servers.peer.calls() > 1);
    assert_eq!(world.resumes().await, [(film, file, 90.0)]);

    world.servers.peer.fail(None);
    world.after(300).await;
    let last = (reached, movie(1), Some(position(90, 100)));
    assert_eq!(world.positions(), [last]);
}

#[tokio::test]
async fn a_position_on_stacks_resumes_here_unless_something_newer_was_done() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let file = world.file(film, 100, None).await;
    let times: Vec<_> = (0..5)
        .map(|_| {
            world.servers.clock.advance(Duration::from_secs(60));
            world.now()
        })
        .collect();
    let at = |index: usize, secs| progress(movie(1), times[index], Some(position(secs, 100)));

    world.stacks_sends(vec![at(1, 40)]).await;
    assert_eq!(world.resumes().await, [(film, file, 40.0)]);
    world.stacks_sends(vec![at(0, 20)]).await;
    assert_eq!(world.resumes().await, [(film, file, 40.0)], "older");

    // Finished there, and what was reached before that arrives late.
    world.stacks_sends(vec![play(movie(1), times[3])]).await;
    world.stacks_sends(vec![at(2, 60)]).await;
    assert_eq!(world.resumes().await, []);
    world.stacks_sends(vec![at(4, 10)]).await;
    assert_eq!(world.resumes().await, [(film, file, 10.0)], "watched again");
    assert_eq!(world.play_count(film).await, 1);

    world.servers.clock.advance(Duration::from_secs(60));
    let cleared = progress(movie(1), world.now(), None);
    world.stacks_sends(vec![cleared]).await;
    assert_eq!(world.resumes().await, []);
    world.running().await;
    world.after(60).await;
    assert_eq!(world.heard(), [], "nothing is sent back");
}

#[tokio::test]
async fn a_position_is_kept_within_a_file_of_the_same_cut() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let theatrical = world.file(film, 100, None).await;
    let extended = world.file(film, 130, None).await;
    world.reports(theatrical, 30.0).await;
    for (theirs, expected) in [
        (position(50, 115), (theatrical, 30.0)),
        (position(103, 104), (theatrical, 100.0)),
        (position(50, 131), (extended, 50.0)),
    ] {
        world.servers.clock.advance(Duration::from_secs(60));
        let event = progress(movie(1), world.now(), Some(theirs));
        world.stacks_sends(vec![event]).await;
        let (file, secs) = expected;
        assert_eq!(world.resumes().await, [(film, file, secs)], "{theirs:?}");
    }
}

#[tokio::test]
async fn a_dismissed_title_returns_with_a_position_reached_after_that() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let file = world.file(film, 100, None).await;
    world.reports(file, 30.0).await;
    world.servers.clock.advance(Duration::from_secs(60));
    let before = world.now();
    world.servers.clock.advance(Duration::from_secs(60));
    let path = format!("/v1/continue-watching/{film}");
    let response = world.browser.delete(&path).send().await;
    response.assert_status(StatusCode::NO_CONTENT);

    let theirs = progress(movie(1), before, Some(position(40, 100)));
    world.stacks_sends(vec![theirs]).await;
    assert_eq!(world.resumes().await, []);
    world.servers.clock.advance(Duration::from_secs(60));
    let theirs = progress(movie(1), world.now(), Some(position(50, 100)));
    world.stacks_sends(vec![theirs]).await;
    assert_eq!(world.resumes().await, [(film, file, 50.0)]);
}

/// The two servers compare a title when Beam adds it: whichever position is
/// newer stands, and one in another cut is not taken.
#[tokio::test]
async fn a_title_that_is_added_resumes_where_stacks_knows_it_was_stopped() {
    let world = World::linked().await;
    world.running().await;
    let now = Some(timestamp(world.now()));
    let only_started = |theirs| WatchState {
        index: 0,
        plays: 0,
        last_watched_at: None,
        changed_at: None,
        position: Some(theirs),
        position_changed_at: now,
    };
    let peer = &world.servers.peer;
    peer.holds(movie(1), only_started(position(40, 100)));
    peer.holds(movie(2), only_started(position(40, 150)));
    peer.holds(movie(3), only_started(position(40, 100)));
    let mut files = Vec::new();
    for id in 1..=3 {
        let film = world.movie(Some(id)).await;
        files.push((film, world.file(film, 100, None).await));
    }
    world.servers.clock.advance(Duration::from_secs(1));
    let reached = world.now();
    world.reports(files[2].1, 70.0).await;
    world.after(60).await;

    let (first, third) = (files[0], files[2]);
    let expected = [(third.0, third.1, 70.0), (first.0, first.1, 40.0)];
    assert_eq!(world.resumes().await, expected);
    let told = (reached, movie(3), Some(position(70, 100)));
    assert!(world.positions().iter().all(|it| *it == told));
    assert!(!world.positions().is_empty());
}

/// A movie in two files is one title to Stacks, and a position in the second
/// is beyond the first.
#[tokio::test]
async fn a_position_in_a_part_is_told_and_taken_as_one_in_the_movie() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let first = world.file(film, 100, Some(1)).await;
    let second = world.file(film, 60, Some(2)).await;
    world.reports(second, 20.0).await;
    world.servers.clock.advance(Duration::from_secs(30));
    world.running().await;
    let told: Vec<_> = world.positions().into_iter().map(|(_, _, it)| it).collect();
    assert_eq!(told, [Some(position(120, 160))]);

    for (secs, file, in_file) in [(90, first, 90.0), (130, second, 30.0)] {
        world.servers.clock.advance(Duration::from_secs(1));
        let theirs = progress(movie(1), world.now(), Some(position(secs, 161)));
        world.stacks_sends(vec![theirs]).await;
        assert_eq!(world.resumes().await, [(film, file, in_file)]);
    }
}
