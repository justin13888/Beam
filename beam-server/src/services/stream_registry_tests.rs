use beam_domain::services::TestClock;

use super::*;

fn registry() -> (Arc<StreamRegistry>, Arc<TestClock>) {
    let clock = Arc::new(TestClock::new());
    (Arc::new(StreamRegistry::new(clock.clone())), clock)
}

fn key(session: u128, file: u128, kind: StreamKind) -> StreamKey {
    StreamKey {
        session_id: Uuid::from_u128(session),
        file_id: Uuid::from_u128(file),
        kind,
    }
}

fn viewer(address: &str) -> Viewer {
    Viewer {
        user_id: Uuid::from_u128(9),
        device: "Firefox on Linux".to_owned(),
        address: address.to_owned(),
    }
}

#[test]
fn a_players_many_responses_are_one_stream_that_keeps_its_start() {
    let (registry, clock) = registry();
    let key = key(1, 1, StreamKind::Playback);
    let first = registry.open(key, viewer("192.0.2.1")).unwrap();
    let started = registry.list()[0].clone();

    // A second response beside the first, then a gap with none open.
    clock.advance(Duration::from_secs(60));
    drop(registry.open(key, viewer("192.0.2.1")));
    drop(first);
    clock.advance(LINGER - Duration::from_secs(1));
    let _later = registry.open(key, viewer("198.51.100.7")).unwrap();

    let running = registry.list();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].id, started.id);
    assert_eq!(running[0].started_at, started.started_at);
    assert_eq!(running[0].viewer.address, "198.51.100.7");
}

#[test]
fn a_stream_is_listed_while_open_and_for_the_linger_after() {
    let (registry, clock) = registry();
    let open = registry
        .open(key(1, 1, StreamKind::Playback), viewer("192.0.2.1"))
        .unwrap();
    clock.advance(LINGER * 10);
    assert_eq!(registry.list().len(), 1, "one long response");

    drop(open);
    assert_eq!(registry.list().len(), 1);
    clock.advance(LINGER);
    assert!(registry.list().is_empty());
}

#[test]
fn stopping_ends_that_session_on_that_file_and_nothing_else() {
    let (registry, clock) = registry();
    let open = |session, file, kind| {
        registry
            .open(key(session, file, kind), viewer("192.0.2.1"))
            .unwrap()
    };
    let playing = open(1, 1, StreamKind::Playback);
    let saving = open(1, 1, StreamKind::Download);
    let other_file = open(1, 2, StreamKind::Playback);
    let other_session = open(2, 1, StreamKind::Playback);
    let id = registry
        .list()
        .into_iter()
        .find(|stream| stream.key == key(1, 1, StreamKind::Playback))
        .unwrap()
        .id;

    assert_eq!(registry.stop(id).map(|stream| stream.id), Some(id));

    assert!(playing.is_stopped() && saving.is_stopped());
    assert!(!other_file.is_stopped() && !other_session.is_stopped());
    assert_eq!(registry.list().len(), 2);
    assert_eq!(registry.stop(id), None, "it runs no more");

    // The player asks again at once, and is refused until the hold lapses.
    let again = || registry.open(key(1, 1, StreamKind::Playback), viewer("192.0.2.1"));
    assert!(again().is_none());
    clock.advance(STOP_HOLD - Duration::from_secs(1));
    assert!(registry.is_held(Uuid::from_u128(1), Uuid::from_u128(1)));
    clock.advance(Duration::from_secs(1));
    let fresh = again().expect("the hold lapsed");

    // The stopped response closing late does not touch the new stream.
    drop(playing);
    clock.advance(LINGER);
    assert!(!fresh.is_stopped());
    assert_eq!(registry.list().len(), 3);
}
