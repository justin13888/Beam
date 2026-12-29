//! What a room does as people come, go, stall and take over, on a clock the
//! tests move. Each rule is asked of the room as a participant would see it.

use beam_domain::services::TestClock;

use super::*;

const ANA: Uuid = Uuid::from_u128(1);
const BEN: Uuid = Uuid::from_u128(2);
const CAM: Uuid = Uuid::from_u128(3);

const TITLE: RoomTitle = RoomTitle {
    title_id: Uuid::from_u128(10),
    media: TitleRef::Show(Uuid::from_u128(11)),
};

const SECOND: Duration = Duration::from_secs(1);

fn joiner(user_id: Uuid) -> Joiner {
    Joiner {
        user_id,
        name: format!("user {}", user_id.as_u128()),
    }
}

/// Somebody in the room, with its event stream open.
struct Member {
    user_id: Uuid,
    participant_id: Uuid,
    stream: RoomFollower,
}

struct Fixture {
    rooms: Arc<WatchTogether>,
    clock: Arc<TestClock>,
    id: Uuid,
}

impl Fixture {
    /// A room Ana made, with her in it.
    fn new() -> (Self, Member) {
        let clock = Arc::new(TestClock::new());
        let rooms = Arc::new(WatchTogether::new(clock.clone()));
        let joined = rooms.create(joiner(ANA), TITLE, 0.0).unwrap();
        let fixture = Self {
            rooms,
            clock,
            id: joined.room.id,
        };
        let ana = fixture.follow(ANA, joined.participant_id);
        (fixture, ana)
    }

    fn follow(&self, user_id: Uuid, participant_id: Uuid) -> Member {
        Member {
            user_id,
            participant_id,
            stream: self.rooms.follow(self.id, participant_id, user_id).unwrap(),
        }
    }

    fn join(&self, user_id: Uuid) -> Member {
        let joined = self.rooms.join(self.id, joiner(user_id), None).unwrap();
        self.follow(user_id, joined.participant_id)
    }

    fn play(&self, user_id: Uuid, position_secs: f64) -> Result<WatchRoom, WatchTogetherError> {
        self.set(user_id, true, position_secs)
    }

    fn set(
        &self,
        user_id: Uuid,
        is_playing: bool,
        position_secs: f64,
    ) -> Result<WatchRoom, WatchTogetherError> {
        let playback = WatchPlaybackRequest {
            is_playing,
            position_secs,
        };
        self.rooms.set_playback(self.id, user_id, playback)
    }

    fn choose(&self, controls: WatchControls, on_stall: WatchStallPolicy) {
        let settings = WatchRoomSettings { controls, on_stall };
        self.rooms.set_settings(self.id, ANA, settings).unwrap();
    }

    fn stall(&self, member: &Member, is_stalled: bool) {
        self.rooms
            .set_stalled(self.id, member.participant_id, member.user_id, is_stalled)
            .unwrap();
    }

    fn leave(&self, member: &Member) {
        self.rooms
            .leave(self.id, member.participant_id, member.user_id)
            .unwrap();
    }
}

/// Where a player given `room` would put the film now.
fn position(room: &WatchRoom) -> f64 {
    if room.is_playing && !room.is_waiting {
        let ms = u32::try_from(room.clock_ms - room.as_of_ms).unwrap();
        room.position_secs + f64::from(ms) / 1000.0
    } else {
        room.position_secs
    }
}

fn names(room: &WatchRoom) -> Vec<&str> {
    room.participants.iter().map(|p| p.name.as_str()).collect()
}

fn host(room: &WatchRoom) -> &str {
    let hosts: Vec<_> = room.participants.iter().filter(|p| p.is_host).collect();
    assert_eq!(hosts.len(), 1, "one host: {room:?}");
    &hosts[0].name
}

#[test]
fn everyone_reads_the_same_position_however_late_they_read_it() {
    let (fixture, mut ana) = Fixture::new();
    fixture.play(ANA, 60.0).unwrap();
    fixture.clock.advance(10 * SECOND);
    let mut ben = fixture.join(BEN);
    assert_eq!(position(&ana.stream.room().unwrap()), 70.0);
    assert_eq!(position(&ben.stream.room().unwrap()), 70.0);

    // Nobody said the host alone decides, so Ben may pause.
    fixture.set(BEN, false, 71.5).unwrap();
    fixture.clock.advance(10 * SECOND);
    let room = ana.stream.room().unwrap();
    assert!(!room.is_playing);
    assert_eq!(position(&room), 71.5);
}

#[tokio::test]
async fn a_change_wakes_the_others_and_raises_the_revision() {
    let (fixture, mut ana) = Fixture::new();
    let before = ana.stream.room().unwrap().revision;
    {
        let mut waiting = std::pin::pin!(ana.stream.changed());
        assert!(futures_poll(waiting.as_mut()).await.is_pending());
        fixture.play(ANA, 0.0).unwrap();
        assert!(futures_poll(waiting.as_mut()).await.is_ready());
    }
    let after = ana.stream.room().unwrap().revision;
    assert!(after > before);

    // Reading changes nothing, and neither does saying the same again.
    fixture.stall(&ana, false);
    assert_eq!(ana.stream.room().unwrap().revision, after);
}

/// Polls `future` once.
async fn futures_poll<F: Future>(mut future: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output> {
    std::future::poll_fn(|context| std::task::Poll::Ready(future.as_mut().poll(context))).await
}

#[test]
fn only_the_host_controls_a_room_kept_to_them_and_only_they_change_that() {
    let (fixture, _ana) = Fixture::new();
    let _ben = fixture.join(BEN);
    let denied = WatchTogetherError::NotHost;
    let settings = WatchRoomSettings::default();
    assert_eq!(
        fixture.rooms.set_settings(fixture.id, BEN, settings),
        Err(denied)
    );

    fixture.choose(WatchControls::Host, WatchStallPolicy::Wait);
    assert_eq!(fixture.play(BEN, 5.0), Err(denied));
    let room = fixture.play(ANA, 7.0).unwrap();
    assert_eq!(position(&room), 7.0);
}

#[test]
fn a_room_the_caller_is_not_in_answers_as_one_that_does_not_exist() {
    let (fixture, ana) = Fixture::new();
    let missing = Uuid::from_u128(99);
    let nowhere = WatchTogetherError::NotFound;
    for id in [fixture.id, missing] {
        let rooms = &fixture.rooms;
        let playback = WatchPlaybackRequest {
            is_playing: true,
            position_secs: 0.0,
        };
        let settings = WatchRoomSettings::default();
        // Ana's own participant id is no use to Cam.
        let place = ana.participant_id;
        assert_eq!(rooms.set_playback(id, CAM, playback), Err(nowhere));
        assert_eq!(rooms.set_settings(id, CAM, settings), Err(nowhere));
        assert_eq!(rooms.set_stalled(id, place, CAM, true), Err(nowhere));
        assert_eq!(rooms.leave(id, place, CAM), Err(nowhere));
        assert_eq!(rooms.follow(id, place, CAM).err(), Some(nowhere));
    }
    assert_eq!(
        fixture.rooms.join(missing, joiner(CAM), None).err(),
        Some(nowhere)
    );
}

#[test]
fn the_others_wait_for_a_stall_and_go_on_from_where_they_stopped() {
    let (fixture, mut ana) = Fixture::new();
    let ben = fixture.join(BEN);
    fixture.play(ANA, 0.0).unwrap();
    fixture.clock.advance(10 * SECOND);

    fixture.stall(&ben, true);
    fixture.clock.advance(5 * SECOND);
    let room = ana.stream.room().unwrap();
    assert!(room.is_playing && room.is_waiting);
    assert_eq!(position(&room), 10.0);

    fixture.stall(&ben, false);
    fixture.clock.advance(2 * SECOND);
    let room = ana.stream.room().unwrap();
    assert!(!room.is_waiting);
    assert_eq!(position(&room), 12.0);
}

#[test]
fn nobody_waits_longer_than_the_limit_or_for_a_paused_film() {
    let (fixture, mut ana) = Fixture::new();
    let ben = fixture.join(BEN);
    fixture.stall(&ben, true);
    assert!(!ana.stream.room().unwrap().is_waiting, "nothing plays");

    fixture.stall(&ben, false);
    fixture.play(ANA, 0.0).unwrap();
    fixture.stall(&ben, true);
    fixture.clock.advance(STALL_LIMIT - SECOND);
    assert!(ana.stream.room().unwrap().is_waiting);
    fixture.clock.advance(SECOND);
    let room = ana.stream.room().unwrap();
    assert!(!room.is_waiting);
    assert_eq!(position(&room), 0.0, "it goes on from where it was held");
    fixture.clock.advance(SECOND);
    assert_eq!(position(&ana.stream.room().unwrap()), 1.0);
}

#[test]
fn a_room_told_to_carry_on_does_not_wait() {
    let (fixture, mut ana) = Fixture::new();
    let ben = fixture.join(BEN);
    fixture.play(ANA, 0.0).unwrap();
    fixture.stall(&ben, true);
    assert!(ana.stream.room().unwrap().is_waiting);

    fixture.choose(WatchControls::Everyone, WatchStallPolicy::CarryOn);
    fixture.clock.advance(3 * SECOND);
    let room = ana.stream.room().unwrap();
    assert!(!room.is_waiting);
    assert_eq!(position(&room), 3.0);
}

#[test]
fn a_dropped_stream_keeps_its_place_until_the_linger_and_holds_nobody_up() {
    let (fixture, mut ana) = Fixture::new();
    let ben = fixture.join(BEN);
    fixture.play(ANA, 0.0).unwrap();
    fixture.stall(&ben, true);
    let place = ben.participant_id;
    drop(ben);
    let room = ana.stream.room().unwrap();
    assert!(!room.is_waiting);
    assert_eq!(names(&room), ["user 1", "user 2"]);
    assert!(!room.participants[1].is_connected);

    // Back in time: the same place, not a second one.
    fixture.clock.advance(LINGER - SECOND);
    let back = fixture
        .rooms
        .join(fixture.id, joiner(BEN), Some(place))
        .unwrap();
    assert_eq!(back.participant_id, place);
    assert_eq!(names(&back.room), ["user 1", "user 2"]);
    let ben = fixture.follow(BEN, place);

    drop(ben);
    fixture.clock.advance(LINGER);
    assert_eq!(names(&ana.stream.room().unwrap()), ["user 1"]);
    let late = fixture
        .rooms
        .join(fixture.id, joiner(BEN), Some(place))
        .unwrap();
    assert_ne!(late.participant_id, place);
}

#[test]
fn a_place_is_only_taken_back_by_whoever_had_it() {
    let (fixture, ana) = Fixture::new();
    let place = Some(ana.participant_id);
    let cam = fixture.rooms.join(fixture.id, joiner(CAM), place).unwrap();
    assert_ne!(cam.participant_id, ana.participant_id);
    assert_eq!(names(&cam.room), ["user 1", "user 3"]);
}

#[test]
fn a_duplicated_tab_is_connected_until_both_streams_close() {
    let (fixture, mut ana) = Fixture::new();
    let first = fixture.join(BEN);
    let second = fixture.follow(BEN, first.participant_id);
    drop(first);
    assert!(ana.stream.room().unwrap().participants[1].is_connected);
    drop(second);
    assert!(!ana.stream.room().unwrap().participants[1].is_connected);
}

#[test]
fn when_the_host_is_gone_whoever_is_there_longest_takes_over() {
    let (fixture, ana) = Fixture::new();
    // Ben came first, but is not there now.
    let ben = fixture.join(BEN);
    drop(ben.stream);
    let mut cam = fixture.join(CAM);
    fixture.choose(WatchControls::Host, WatchStallPolicy::Wait);
    assert!(fixture.play(CAM, 0.0).is_err());

    fixture.leave(&ana);
    assert_eq!(host(&cam.stream.room().unwrap()), "user 3");
    fixture.play(CAM, 0.0).unwrap();
}

#[test]
fn a_host_who_loses_the_connection_is_replaced_only_once_they_have_left() {
    let (fixture, ana) = Fixture::new();
    let mut ben = fixture.join(BEN);
    drop(ana);
    fixture.clock.advance(LINGER - SECOND);
    assert_eq!(host(&ben.stream.room().unwrap()), "user 1");
    fixture.clock.advance(SECOND);
    let room = ben.stream.room().unwrap();
    assert_eq!(names(&room), ["user 2"]);
    assert_eq!(host(&room), "user 2");
}

#[tokio::test]
async fn a_participant_who_leaves_is_told_nothing_more() {
    let (fixture, mut ana) = Fixture::new();
    let mut ben = fixture.join(BEN);
    fixture.leave(&ben);
    ben.stream.changed().await;
    assert!(ben.stream.room().is_none());
    assert_eq!(names(&ana.stream.room().unwrap()), ["user 1"]);
}

#[test]
fn a_user_who_lost_access_is_taken_out_wherever_they_were_watching() {
    let (fixture, mut ana) = Fixture::new();
    let mut phone = fixture.join(BEN);
    let mut laptop = fixture.join(BEN);
    fixture.rooms.remove_user(fixture.id, BEN);
    assert!(phone.stream.room().is_none());
    assert!(laptop.stream.room().is_none());
    assert_eq!(names(&ana.stream.room().unwrap()), ["user 1"]);
}

#[tokio::test]
async fn a_room_nobody_is_in_is_gone_and_no_longer_counts() {
    let clock = Arc::new(TestClock::new());
    let rooms = Arc::new(WatchTogether::new(clock.clone()));
    let mut made = Vec::new();
    for _ in 0..MAX_ROOMS_PER_USER {
        made.push(rooms.create(joiner(ANA), TITLE, 0.0).unwrap());
    }
    let refused = rooms.create(joiner(ANA), TITLE, 0.0);
    assert_eq!(refused, Err(WatchTogetherError::TooManyRooms));
    assert!(rooms.create(joiner(BEN), TITLE, 0.0).is_ok());

    // One is left on purpose, and the others are never joined.
    let first = &made[0];
    rooms
        .leave(first.room.id, first.participant_id, ANA)
        .unwrap();
    assert_eq!(rooms.title(first.room.id), None);
    assert_eq!(rooms.title(made[1].room.id), Some(TITLE));
    assert!(rooms.create(joiner(ANA), TITLE, 0.0).is_ok());
    clock.advance(LINGER);
    assert_eq!(rooms.title(made[1].room.id), None);
}

#[test]
fn a_full_room_takes_nobody_new_but_lets_its_own_back_in() {
    let (fixture, ana) = Fixture::new();
    let others: Vec<_> = (0..MAX_PARTICIPANTS - 1)
        .map(|n| fixture.join(Uuid::from_u128(100 + n as u128)))
        .collect();
    let refused = fixture.rooms.join(fixture.id, joiner(CAM), None);
    assert_eq!(refused.err(), Some(WatchTogetherError::Full));
    let back = Some(ana.participant_id);
    assert!(fixture.rooms.join(fixture.id, joiner(ANA), back).is_ok());
    drop(others);
}
