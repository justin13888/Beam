//! The three rules, over responses that ask for their next piece the moment
//! they get one, with the time simulated.

use super::*;

const PIECE: u64 = 64 * 1024;
const PLAYBACK: StreamKind = StreamKind::Playback;
const DOWNLOAD: StreamKind = StreamKind::Download;

fn user(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// Limits in megabits per second.
fn limits(server: Option<u32>, per_user: Option<u32>) -> UploadLimits {
    let rate = |mbps: u32| UploadRate::from_kbps(mbps * 1000).unwrap();
    UploadLimits {
        server: server.map(rate),
        per_user: per_user.map(rate),
    }
}

struct Simulation {
    scheduler: Scheduler,
    now: Instant,
}

impl Simulation {
    fn new(limits: UploadLimits) -> Self {
        let now = Instant::now();
        Self {
            scheduler: Scheduler::new(limits, now),
            now,
        }
    }

    /// Runs `responses` for `secs`, and answers how many megabits per second
    /// each got.
    fn run(&mut self, secs: u64, responses: &[(Uuid, StreamKind)]) -> Vec<f64> {
        let end = self.now + Duration::from_secs(secs);
        let mut sent = vec![0_u64; responses.len()];
        let mut waiting: Vec<_> = responses
            .iter()
            .map(|&(user, kind)| self.scheduler.enqueue(user, kind, PIECE, self.now))
            .collect();
        while self.now < end {
            let wait = self.scheduler.send(self.now);
            let mut was_sent = false;
            for (index, receiver) in waiting.iter_mut().enumerate() {
                if receiver.try_recv().is_ok() {
                    was_sent = true;
                    sent[index] += PIECE;
                    let (user, kind) = responses[index];
                    *receiver = self.scheduler.enqueue(user, kind, PIECE, self.now);
                }
            }
            if !was_sent {
                self.now += wait.expect("everybody wants more");
            }
        }
        sent.iter()
            .map(|bytes| *bytes as f64 * 8.0 / 1e6 / secs as f64)
            .collect()
    }
}

#[track_caller]
fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= expected * 0.03,
        "{actual} Mbit/s, not {expected}"
    );
}

#[test]
fn the_server_limit_holds_whatever_is_asked_of_it() {
    for mbps in [1, 20, 900] {
        let mut simulation = Simulation::new(limits(Some(mbps), None));
        let responses = [
            (user(1), PLAYBACK),
            (user(2), PLAYBACK),
            (user(3), DOWNLOAD),
        ];
        let total: f64 = simulation.run(30, &responses).iter().sum();
        assert_close(total, f64::from(mbps));
    }
}

#[test]
fn many_parallel_requests_gain_a_user_nothing() {
    for kind in [PLAYBACK, DOWNLOAD] {
        let mut simulation = Simulation::new(limits(Some(20), None));
        let mut responses = vec![(user(1), kind)];
        responses.extend([(user(2), kind); 50]);

        let sent = simulation.run(30, &responses);

        assert_close(sent[0], 10.0);
        assert_close(sent[1..].iter().sum(), 10.0);
    }
}

#[test]
fn many_parallel_requests_do_not_pass_a_users_own_limit() {
    let mut simulation = Simulation::new(limits(None, Some(8)));
    let mut responses = vec![(user(1), PLAYBACK)];
    responses.extend([(user(2), PLAYBACK); 20]);

    let sent = simulation.run(30, &responses);

    assert_close(sent[0], 8.0);
    assert_close(sent[1..].iter().sum(), 8.0);
}

#[test]
fn playback_goes_before_downloads_and_leaves_them_the_rest() {
    let mut simulation = Simulation::new(limits(Some(20), Some(5)));
    let responses = [
        (user(1), PLAYBACK),
        (user(2), DOWNLOAD),
        (user(3), DOWNLOAD),
        (user(4), DOWNLOAD),
        (user(5), DOWNLOAD),
    ];
    let sent = simulation.run(30, &responses);
    assert_close(sent[0], 5.0);
    assert_close(sent[1..].iter().sum(), 15.0);

    let mut simulation = Simulation::new(limits(Some(20), None));
    let sent = simulation.run(30, &[(user(1), DOWNLOAD), (user(1), PLAYBACK)]);
    // A rested limit lets both begin; from then on playback takes everything.
    assert!(sent[0] < 0.05, "{} Mbit/s", sent[0]);
    assert_close(sent[1], 20.0);
}

#[test]
fn a_user_over_their_own_limit_leaves_the_rest_to_others() {
    let mut simulation = Simulation::new(limits(Some(10), Some(6)));
    let sent = simulation.run(30, &[(user(1), PLAYBACK), (user(2), DOWNLOAD)]);
    assert_close(sent[0], 6.0);
    assert_close(sent[1], 4.0);
}

/// Having been away, or having had the server to oneself, counts neither for
/// nor against anybody.
#[test]
fn turns_are_equal_from_the_moment_somebody_joins() {
    let mut simulation = Simulation::new(limits(Some(20), None));
    simulation.run(30, &[(user(1), PLAYBACK)]);
    let sent = simulation.run(10, &[(user(1), PLAYBACK), (user(2), PLAYBACK)]);
    assert_close(sent[0], 10.0);
    assert_close(sent[1], 10.0);
}

#[test]
fn a_withdrawn_piece_costs_nothing_and_holds_nobody_up() {
    let mut simulation = Simulation::new(limits(Some(1), None));
    let now = simulation.now;
    // Puts the server in debt, so that everything after it waits.
    let mut first = simulation.scheduler.enqueue(user(1), PLAYBACK, PIECE, now);
    simulation.scheduler.send(now);
    first.try_recv().expect("a rested limit sends at once");
    let withdrawn = simulation
        .scheduler
        .enqueue(user(1), PLAYBACK, PIECE * 1000, now);
    let wait = simulation.scheduler.send(now).expect("one piece waits");
    drop(withdrawn);
    assert_eq!(simulation.scheduler.send(now), None, "nothing is left");

    let mut next = simulation.scheduler.enqueue(user(2), PLAYBACK, PIECE, now);
    simulation.scheduler.send(now + wait);
    next.try_recv().expect("sent once the first is paid for");
}

#[test]
fn new_limits_hold_for_what_already_waits() {
    let mut simulation = Simulation::new(limits(Some(1), None));
    let responses = [(user(1), PLAYBACK), (user(2), PLAYBACK)];
    assert_close(simulation.run(30, &responses).iter().sum(), 1.0);

    let now = simulation.now;
    simulation.scheduler.set_limits(limits(Some(40), None), now);
    assert_close(simulation.run(30, &responses).iter().sum(), 40.0);

    let now = simulation.now;
    let mut waiting = simulation
        .scheduler
        .enqueue(user(1), DOWNLOAD, PIECE * 100, now);
    simulation
        .scheduler
        .set_limits(UploadLimits::default(), now);
    assert_eq!(simulation.scheduler.send(now), None);
    waiting.try_recv().expect("no limit holds nothing back");
}
