//! A bound on how long one container-parser call may go round in circles.
//!
//! matroska-demuxer 0.8.1 has loops a file can turn into cycles. The one that
//! hung `a_corrupted_file_never_panics` for seven hours (#545) is
//! `search_seek_head`, which re-seeks to the start of the Segment on every
//! turn: a Segment whose first element is a CRC-32 sends it straight back to
//! that same CRC-32 header, forever (hasenbanck/matroska-demuxer#29). A
//! corrupt byte produces that, and so does a well-formed file that happens to
//! checksum its Segment.
//!
//! The parser cannot be changed from here and does not expose its reader, so
//! the guard sits in the reader it is handed. It needs to know nothing about
//! any particular loop: every loop that never ends must re-read bytes, because
//! a walk that only moves forward reaches the end of the file and stops. So
//! the guard counts the reads one call makes over bytes that same call has
//! already read, and past a limit no well-formed file approaches, it fails
//! every read until the call returns.

use crate::demux::reader::ByteSourceReader;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// How many reads one parser call may make over bytes that same call has
/// already read, before the call is judged to be going round in circles.
///
/// A parser walking a well-formed file only ever moves forward, except where
/// it re-enters an element it skipped a moment ago: a master element whose
/// children it parses after listing them, or the cluster a seek backs up to.
/// Each of those re-reads a bounded stretch a handful of times -- about twenty
/// reads per cue point, so a few million for `open` over a feature film with a
/// cue point on every frame. A loop that makes no progress re-reads the same
/// bytes on every turn and reaches this in a few seconds even in a debug
/// build.
pub(crate) const REVISIT_READ_LIMIT: u64 = 16 * 1024 * 1024;

/// Counts one parser call's reads over bytes it has already read.
///
/// Shared between the reader inside the parser, which reports to it, and the
/// extractor, which resets it before each call and consults it after.
#[derive(Debug)]
pub(crate) struct ProgressGuard {
    /// Reads over already-read bytes one call may make.
    limit: u64,
    /// One past the furthest byte read during the current call.
    frontier: AtomicU64,
    /// Reads during the current call that started before `frontier`.
    revisits: AtomicU64,
    /// Set once `revisits` passes `limit`; every read then fails until the
    /// next call begins, so the parser unwinds instead of spinning on.
    stalled: AtomicBool,
}

impl ProgressGuard {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            limit,
            frontier: AtomicU64::new(0),
            revisits: AtomicU64::new(0),
            stalled: AtomicBool::new(false),
        }
    }

    /// Start counting afresh for one parser call. The allowance is per call,
    /// not per file: a long playback re-reads a little on every seek, and
    /// those must never add up to a refusal.
    pub(crate) fn begin(&self) {
        self.frontier.store(0, Ordering::Relaxed);
        self.revisits.store(0, Ordering::Relaxed);
        self.stalled.store(false, Ordering::Relaxed);
    }

    /// Whether the current call has used up its allowance.
    pub(crate) fn is_stalled(&self) -> bool {
        self.stalled.load(Ordering::Relaxed)
    }

    /// Account for a read about to start at `start`, refusing it once the
    /// call has gone round in circles too often.
    fn before_read(&self, start: u64) -> std::io::Result<()> {
        if !self.is_stalled() && start < self.frontier.load(Ordering::Relaxed) {
            let revisits = self.revisits.fetch_add(1, Ordering::Relaxed) + 1;
            if revisits > self.limit {
                self.stalled.store(true, Ordering::Relaxed);
            }
        }
        if self.is_stalled() {
            return Err(std::io::Error::other(
                "the parser stopped making progress through the file",
            ));
        }
        Ok(())
    }

    /// Account for `count` bytes read from `start`.
    fn after_read(&self, start: u64, count: usize) {
        self.frontier
            .fetch_max(start.saturating_add(count as u64), Ordering::Relaxed);
    }
}

/// The reader the parser is handed: a [`ByteSourceReader`] that reports every
/// read to a [`ProgressGuard`].
#[derive(Debug)]
pub(crate) struct GuardedReader {
    inner: ByteSourceReader,
    progress: Arc<ProgressGuard>,
}

impl GuardedReader {
    pub(crate) fn new(inner: ByteSourceReader, progress: Arc<ProgressGuard>) -> Self {
        Self { inner, progress }
    }
}

impl Read for GuardedReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let start = self.inner.stream_position()?;
        self.progress.before_read(start)?;
        let count = self.inner.read(out)?;
        self.progress.after_read(start, count);
        Ok(count)
    }
}

impl Seek for GuardedReader {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(from)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        self.inner.stream_position()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::byte_source::InMemoryByteSource;

    fn reader(limit: u64) -> (GuardedReader, Arc<ProgressGuard>) {
        let bytes: Vec<u8> = (0..64).collect();
        let progress = Arc::new(ProgressGuard::new(limit));
        let inner = ByteSourceReader::new(Arc::new(InMemoryByteSource::new(bytes)));
        progress.begin();
        (GuardedReader::new(inner, Arc::clone(&progress)), progress)
    }

    fn read_one(reader: &mut GuardedReader) -> std::io::Result<u8> {
        let mut byte = [0_u8];
        reader.read_exact(&mut byte)?;
        Ok(byte[0])
    }

    /// The shape of the loop in #545: the same header read again and again.
    /// Each re-read is served until the allowance runs out, and from then on
    /// every read fails -- forward ones too -- so the parser cannot find a
    /// way to carry on spinning.
    #[test]
    fn re_reading_the_same_bytes_is_refused_once_the_allowance_is_spent() {
        let (mut reader, progress) = reader(3);
        let mut header = [0_u8; 3];
        reader.read_exact(&mut header).expect("first read");

        for _ in 0..3 {
            reader.seek(SeekFrom::Start(0)).expect("seek");
            assert_eq!(read_one(&mut reader).expect("within the allowance"), 0);
        }
        assert!(!progress.is_stalled());

        reader.seek(SeekFrom::Start(0)).expect("seek");
        assert!(
            read_one(&mut reader).is_err(),
            "the fourth re-read was served"
        );
        assert!(progress.is_stalled());

        reader.seek(SeekFrom::Start(40)).expect("seek");
        assert!(read_one(&mut reader).is_err(), "a stalled call read on");
    }

    /// A walk that only moves forward -- skipping as it goes, as the parser
    /// does over an element it does not need -- never spends the allowance,
    /// however small.
    #[test]
    fn a_forward_walk_never_trips_the_guard() {
        let (mut reader, progress) = reader(0);

        // Contiguous: each read starts exactly where the last one ended.
        for expected in 0..8 {
            assert_eq!(read_one(&mut reader).expect("contiguous read"), expected);
        }
        for position in (16..64).step_by(5) {
            reader.seek(SeekFrom::Start(position)).expect("seek");
            assert_eq!(
                u64::from(read_one(&mut reader).expect("forward read")),
                position
            );
        }

        assert!(!progress.is_stalled());
    }

    /// The allowance is per call: re-reads in one call do not count against
    /// the next, so a long playback that re-reads a little on every seek is
    /// never refused for having seeked often.
    #[test]
    fn each_call_starts_with_a_fresh_allowance() {
        let (mut reader, progress) = reader(1);

        for _ in 0..3 {
            progress.begin();
            read_one(&mut reader).expect("read");
            reader.seek(SeekFrom::Start(0)).expect("seek");
            read_one(&mut reader).expect("one re-read is within the allowance");
            reader.seek(SeekFrom::Start(0)).expect("seek");
        }

        assert!(!progress.is_stalled());
    }

    /// A refusal ends with the call: the next one is served again.
    #[test]
    fn beginning_a_call_clears_a_refusal() {
        let (mut reader, progress) = reader(0);
        read_one(&mut reader).expect("read");
        reader.seek(SeekFrom::Start(0)).expect("seek");
        assert!(read_one(&mut reader).is_err());

        progress.begin();

        assert_eq!(read_one(&mut reader).expect("a fresh call reads"), 0);
        assert!(!progress.is_stalled());
    }
}
