//! The file deliveries running now, for an administrator to list and stop
//! (issue #692).
//!
//! In memory and nothing more: no history is kept, and a restart forgets it
//! along with the connections it describes. An entry names a file by id only,
//! and what lists it to an administrator leaves that out: what somebody is
//! watching is not an administrator's to see.
//!
//! A player makes many requests for one viewing, so an entry is one session
//! fetching one file, not one response: it keeps its start time across the gaps
//! between requests ([`LINGER`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use beam_domain::services::Clock;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// How long a stream with no open response is still the same stream. A player
/// that seeks, or has buffered enough, closes one response well before it asks
/// for the next.
pub const LINGER: Duration = Duration::from_secs(30);

/// How long a stopped session is refused the file it was stopped on. A player
/// answers a broken response by asking again at once, so ending the response
/// alone would stop nothing.
pub const STOP_HOLD: Duration = Duration::from_secs(10 * 60);

/// Whether a file is being played or saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamKind {
    Playback,
    Download,
}

/// What makes two responses one stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StreamKey {
    pub session_id: Uuid,
    pub file_id: Uuid,
    pub kind: StreamKind,
}

/// Who a stream goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub user_id: Uuid,
    /// The session's name.
    pub device: String,
    /// The address the request came from, as far as proxies are trusted.
    pub address: String,
}

/// One stream running now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStream {
    pub id: Uuid,
    pub key: StreamKey,
    pub viewer: Viewer,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug)]
struct Entry {
    stream: LiveStream,
    /// How many responses are open.
    open: usize,
    /// When the last of them closed, or the first opened.
    last_open: Instant,
    /// Set to end every open response.
    stopped: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct Streams {
    running: HashMap<StreamKey, Entry>,
    /// The files sessions were stopped on, and until when.
    held: HashMap<(Uuid, Uuid), Instant>,
}

/// See the module documentation.
#[derive(Debug)]
pub struct StreamRegistry {
    clock: Arc<dyn Clock>,
    streams: Mutex<Streams>,
}

impl StreamRegistry {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            streams: Mutex::new(Streams::default()),
        }
    }

    /// The streams, without those that have ended and holds that have lapsed.
    fn current(&self) -> MutexGuard<'_, Streams> {
        let now = self.clock.monotonic();
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        streams.running.retain(|_, entry| {
            entry.open > 0 || now.saturating_duration_since(entry.last_open) < LINGER
        });
        streams.held.retain(|_, until| *until > now);
        streams
    }

    /// Whether an administrator stopped `session_id` on `file_id` recently.
    pub fn is_held(&self, session_id: Uuid, file_id: Uuid) -> bool {
        self.current().held.contains_key(&(session_id, file_id))
    }

    /// Counts one response of the stream `key`, until the returned handle is
    /// dropped. `None` when the session was stopped on this file.
    pub fn open(self: &Arc<Self>, key: StreamKey, viewer: Viewer) -> Option<OpenStream> {
        let now = self.clock.monotonic();
        let started_at = self.clock.now();
        let mut streams = self.current();
        if streams.held.contains_key(&(key.session_id, key.file_id)) {
            return None;
        }
        let entry = streams.running.entry(key).or_insert_with(|| Entry {
            stream: LiveStream {
                id: Uuid::new_v4(),
                key,
                viewer: viewer.clone(),
                started_at,
            },
            open: 0,
            last_open: now,
            stopped: Arc::default(),
        });
        entry.open += 1;
        // A phone moves between networks mid-film.
        entry.stream.viewer = viewer;
        Some(OpenStream {
            registry: self.clone(),
            key,
            id: entry.stream.id,
            stopped: entry.stopped.clone(),
        })
    }

    /// Every stream running now, the longest-running first.
    pub fn list(&self) -> Vec<LiveStream> {
        let mut streams: Vec<LiveStream> = self
            .current()
            .running
            .values()
            .map(|entry| entry.stream.clone())
            .collect();
        streams.sort_by_key(|stream| (stream.started_at, stream.id));
        streams
    }

    /// Ends the stream `id` and refuses its session that file for
    /// [`STOP_HOLD`], played or downloaded. `None` when no such stream runs.
    pub fn stop(&self, id: Uuid) -> Option<LiveStream> {
        let until = self.clock.monotonic() + STOP_HOLD;
        let mut streams = self.current();
        let key = streams
            .running
            .values()
            .find(|entry| entry.stream.id == id)?
            .stream
            .key;
        let StreamKey {
            session_id,
            file_id,
            kind: _,
        } = key;
        streams.held.insert((session_id, file_id), until);
        let mut stopped = None;
        for kind in [StreamKind::Playback, StreamKind::Download] {
            if let Some(entry) = streams.running.remove(&StreamKey { kind, ..key }) {
                entry.stopped.store(true, Ordering::Relaxed);
                stopped = stopped.or((entry.stream.id == id).then_some(entry.stream));
            }
        }
        stopped
    }

    /// One response of the stream `id` closed.
    fn closed(&self, key: StreamKey, id: Uuid) {
        let now = self.clock.monotonic();
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        // Another stream may have taken the key since this one was stopped.
        if let Some(entry) = streams.running.get_mut(&key)
            && entry.stream.id == id
        {
            entry.open -= 1;
            entry.last_open = now;
        }
    }
}

/// One open response of a stream.
#[derive(Debug)]
pub struct OpenStream {
    registry: Arc<StreamRegistry>,
    key: StreamKey,
    id: Uuid,
    stopped: Arc<AtomicBool>,
}

impl OpenStream {
    /// Whether an administrator stopped the stream.
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        self.registry.closed(self.key, self.id);
    }
}

#[cfg(test)]
#[path = "stream_registry_tests.rs"]
mod stream_registry_tests;
