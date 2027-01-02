//! Syncing where a linked user stopped, through the served router (issue
//! #727). The rest of syncing is in the parent module.

use super::*;

/// What Stacks says of a title nobody finished, whose position last changed
/// at `at`.
fn only_started(at: DateTime<Utc>, position: Option<LinkPosition>) -> WatchState {
    WatchState {
        index: 0,
        plays: 0,
        last_watched_at: None,
        changed_at: None,
        position,
        position_changed_at: Some(timestamp(at)),
    }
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
    let now = world.now();
    let peer = &world.servers.peer;
    for (id, theirs) in [
        (1, position(40, 100)),
        (2, position(40, 150)),
        (3, position(40, 100)),
    ] {
        peer.holds(movie(id), only_started(now, Some(theirs)));
    }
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

/// The servers compare a title once Beam can name it. Until then neither hears
/// what the other does, and a clearing counts like a position: the newer
/// stands on both.
#[tokio::test]
async fn a_position_cleared_on_either_side_is_cleared_on_both_once_they_compare() {
    let world = World::linked().await;
    let start = position(0, 150);
    let theirs = [None, Some(start), Some(position(40, 100))];
    let mut films = Vec::new();
    for _ in &theirs {
        let film = world.movie(None).await;
        films.push((film, world.file(film, 100, None).await));
        world.reports(films[films.len() - 1].1, 30.0).await;
    }
    world.servers.clock.advance(Duration::from_secs(60));
    for (id, theirs) in (1..).zip(theirs) {
        let state = only_started(world.now(), theirs);
        world.servers.peer.holds(movie(id), state);
    }
    world.servers.clock.advance(Duration::from_secs(60));
    let cleared = world.now();
    let path = format!("/v1/media/{}/progress", films[2].0);
    let response = world.browser.delete(&path).send().await;
    response.assert_status(StatusCode::NO_CONTENT);
    world.servers.clock.advance(Duration::from_secs(60));
    world.running().await;
    assert_eq!(world.positions(), [], "there is no id to tell them by");
    assert_eq!(world.resumes().await.len(), 2);

    for (id, (film, _)) in (1..).zip(&films) {
        world.identify(*film, Some(id)).await;
    }
    world.after(60).await;
    assert_eq!(world.resumes().await, []);
    world.after(30).await;
    assert_eq!(world.positions(), [(cleared, movie(3), None)]);
}

/// The start is the start in any cut.
#[tokio::test]
async fn a_position_of_zero_on_stacks_clears_the_one_here() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let file = world.file(film, 100, None).await;
    world.reports(file, 30.0).await;
    world.servers.clock.advance(Duration::from_secs(60));
    let start = progress(movie(1), world.now(), Some(position(0, 150)));
    world.stacks_sends(vec![start]).await;
    assert_eq!(world.resumes().await, []);
}

/// Where the second part begins in the movie is not known, and trying again
/// would not tell.
#[tokio::test]
async fn a_position_after_a_part_of_unknown_length_is_dropped_and_not_retried() {
    let world = World::linked().await;
    let film = world.movie(Some(1)).await;
    let first = world.file(film, 100, Some(1)).await;
    let second = world.file(film, 60, Some(2)).await;
    let files = &world.servers.files.files;
    files.lock().unwrap().get_mut(&first).unwrap().duration = None;
    world.reports(second, 20.0).await;
    let thirty = Duration::from_secs(30);
    world.servers.clock.advance(thirty);
    world.running().await;
    // When it would be its turn again.
    world.servers.clock.advance(thirty);
    let sync = world.state.services.stacks_link.as_ref().unwrap().sync();
    assert_eq!(sync.waiting(world.link).await, []);
    assert_eq!(world.positions(), []);
    assert_eq!(world.resumes().await, [(film, second, 20.0)]);
}
