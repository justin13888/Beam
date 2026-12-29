//! Which waiting piece of a file is sent next, and when: the arithmetic of the
//! upload budget, with the time passed in.
//!
//! Three rules, in this order:
//!
//! 1. **The limits hold.** The server has one [`Bucket`] and each user has one.
//!    A piece is sent while both have a balance, and is then charged to both.
//!    A piece may cost more than the balance: the bucket goes into debt and
//!    sends nothing until it is paid.
//! 2. **Playback goes before downloads.** While anybody's playback can be sent,
//!    no download is.
//! 3. **Users take equal turns**, by bytes: start-time fair queueing over users
//!    rather than requests, so a user with fifty requests waiting is served as
//!    often as one with a single request.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::services::stream_registry::StreamKind;

/// How much a limit lets through at once after a pause, as time at its rate.
/// Long enough to hide the millisecond a timer is rounded to, short enough that
/// no one-second average is over its limit by more than a tenth.
const BURST_SECS: f64 = 0.1;

/// The least the scheduler asks to be woken in: a timer's own resolution.
const MIN_WAIT: Duration = Duration::from_millis(1);

/// The kinds, the one sent first in front.
const BY_PRIORITY: [StreamKind; 2] = [StreamKind::Playback, StreamKind::Download];

/// Bytes a limit has left to give.
#[derive(Debug)]
struct Bucket {
    bytes_per_second: f64,
    /// Below zero is a debt.
    balance: f64,
    counted_at: Instant,
}

impl Bucket {
    /// A full one.
    fn new(rate: UploadRate, now: Instant) -> Self {
        let bytes_per_second = rate.bytes_per_second();
        Self {
            bytes_per_second,
            balance: bytes_per_second * BURST_SECS,
            counted_at: now,
        }
    }

    fn count(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.counted_at);
        self.counted_at = now;
        self.balance = (self.balance + elapsed.as_secs_f64() * self.bytes_per_second)
            .min(self.bytes_per_second * BURST_SECS);
    }

    /// How long until its debt is paid. `None` when it has none.
    fn wait(&mut self, now: Instant) -> Option<Duration> {
        self.count(now);
        (self.balance < 0.0)
            .then(|| Duration::from_secs_f64(-self.balance / self.bytes_per_second).max(MIN_WAIT))
    }
}

/// One piece waiting to be sent.
#[derive(Debug)]
struct Piece {
    bytes: u64,
    /// Told when it may be. Closed when its response is gone.
    granted: oneshot::Sender<()>,
}

/// One user's pieces of one [`StreamKind`].
#[derive(Debug, Default)]
struct Queue {
    waiting: VecDeque<Piece>,
    /// Where the last piece sent ends on the kind's virtual line.
    finish: u64,
}

#[derive(Debug, Default)]
struct User {
    bucket: Option<Bucket>,
    playback: Queue,
    download: Queue,
}

impl User {
    fn queue(&mut self, kind: StreamKind) -> &mut Queue {
        match kind {
            StreamKind::Playback => &mut self.playback,
            StreamKind::Download => &mut self.download,
        }
    }

    fn is_waiting(&self) -> bool {
        !(self.playback.waiting.is_empty() && self.download.waiting.is_empty())
    }
}

/// See the module documentation.
///
/// It keeps an entry for each user it has sent something to since the limits
/// were last set: some two hundred bytes for each account.
#[derive(Debug)]
pub(super) struct Scheduler {
    limits: UploadLimits,
    server: Option<Bucket>,
    users: HashMap<Uuid, User>,
    /// For each kind, where the last piece sent began on its virtual line. A
    /// user who was away joins here, so being away earns nothing.
    playback_now: u64,
    download_now: u64,
}

impl Scheduler {
    pub(super) fn new(limits: UploadLimits, now: Instant) -> Self {
        let mut scheduler = Self {
            limits: UploadLimits::default(),
            server: None,
            users: HashMap::new(),
            playback_now: 0,
            download_now: 0,
        };
        scheduler.set_limits(limits, now);
        scheduler
    }

    pub(super) fn limits(&self) -> UploadLimits {
        self.limits
    }

    /// Changes the limits, keeping everything that waits. Debts at the old
    /// limits are forgotten.
    pub(super) fn set_limits(&mut self, limits: UploadLimits, now: Instant) {
        self.limits = limits;
        self.server = limits.server.map(|rate| Bucket::new(rate, now));
        self.users.retain(|_, user| {
            user.bucket = limits.per_user.map(|rate| Bucket::new(rate, now));
            user.is_waiting()
        });
    }

    /// Queues `bytes` of a response to `user_id`. The receiver is told when
    /// they may be sent, by a later [`Self::send`]; dropping it withdraws them.
    pub(super) fn enqueue(
        &mut self,
        user_id: Uuid,
        kind: StreamKind,
        bytes: u64,
        now: Instant,
    ) -> oneshot::Receiver<()> {
        let (granted, receiver) = oneshot::channel();
        let per_user = self.limits.per_user;
        self.users
            .entry(user_id)
            .or_insert_with(|| User {
                bucket: per_user.map(|rate| Bucket::new(rate, now)),
                ..User::default()
            })
            .queue(kind)
            .waiting
            .push_back(Piece { bytes, granted });
        receiver
    }

    /// Lets go everything that may be sent at `now`. Answers how long until
    /// more may be, or `None` when nothing waits.
    pub(super) fn send(&mut self, now: Instant) -> Option<Duration> {
        self.forget_withdrawn();
        loop {
            if !self.users.values().any(User::is_waiting) {
                return None;
            }
            if let Some(wait) = self.server.as_mut().and_then(|server| server.wait(now)) {
                return Some(wait);
            }
            let next = BY_PRIORITY
                .into_iter()
                .find_map(|kind| Some((kind, self.next_user(kind, now)?)));
            let Some((kind, user_id)) = next else {
                // Everybody waiting is over their own limit.
                return self
                    .users
                    .values_mut()
                    .filter(|user| user.is_waiting())
                    .filter_map(|user| user.bucket.as_mut()?.wait(now))
                    .min();
            };
            self.send_one(kind, user_id);
        }
    }

    fn forget_withdrawn(&mut self) {
        for user in self.users.values_mut() {
            for kind in BY_PRIORITY {
                let waiting = &mut user.queue(kind).waiting;
                waiting.retain(|piece| !piece.granted.is_closed());
            }
        }
    }

    /// Whose turn it is: of the users with a piece of `kind` waiting and a
    /// balance of their own, the one furthest behind.
    fn next_user(&mut self, kind: StreamKind, now: Instant) -> Option<Uuid> {
        let line = *self.line(kind);
        self.users
            .iter_mut()
            .filter_map(|(id, user)| {
                let queue = user.queue(kind);
                let start = queue.finish.max(line);
                if queue.waiting.is_empty() {
                    return None;
                }
                let own = user.bucket.as_mut().and_then(|own| own.wait(now));
                own.is_none().then_some((start, *id))
            })
            .min()
            .map(|(_, id)| id)
    }

    /// Sends the first piece of `kind` that `user_id` has waiting.
    fn send_one(&mut self, kind: StreamKind, user_id: Uuid) {
        let line = *self.line(kind);
        let Some(user) = self.users.get_mut(&user_id) else {
            return;
        };
        let queue = user.queue(kind);
        let Some(Piece { bytes, granted }) = queue.waiting.pop_front() else {
            return;
        };
        if granted.send(()).is_err() {
            // Withdrawn since: it costs nobody anything.
            return;
        }
        let start = queue.finish.max(line);
        queue.finish = start.saturating_add(bytes);
        *self.line(kind) = start;
        // A piece is at most 64 KiB, far within what an f64 counts exactly.
        let cost = bytes as f64;
        if let Some(own) = self
            .users
            .get_mut(&user_id)
            .and_then(|user| user.bucket.as_mut())
        {
            own.balance -= cost;
        }
        if let Some(server) = &mut self.server {
            server.balance -= cost;
        }
    }

    fn line(&mut self, kind: StreamKind) -> &mut u64 {
        match kind {
            StreamKind::Playback => &mut self.playback_now,
            StreamKind::Download => &mut self.download_now,
        }
    }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
