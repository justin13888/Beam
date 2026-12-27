//! A buffered [`Read`] + [`Seek`] view over a foreign [`ByteSource`].
//!
//! The Matroska parser walks an element tree with many small reads and
//! frequent short seeks. Passing each of those straight through the FFI
//! boundary to a ranged HTTP request would issue thousands of requests to read
//! one header, so this holds a single sliding window and serves reads from it.
//!
//! The window is deliberately simple -- one contiguous range, refilled
//! whenever a read falls outside it. A more elaborate cache would have to
//! decide what to evict, and the access pattern that matters (a linear sweep
//! through clusters, punctuated by a seek) is served exactly as well by one
//! window.

use crate::byte_source::ByteSource;
use crate::error::ByteSourceError;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// The last failure a [`ByteSourceReader`] saw, shared with whoever is driving
/// it.
///
/// `Read` can only report a `std::io::Error`, so once a byte-source failure has
/// been through that keyhole it is indistinguishable from the unexpected-EOF a
/// parser produces when it runs off the end of a *corrupt* file. Those two need
/// different answers -- one is worth retrying and the other never is -- so the
/// reader records which one actually happened instead of leaving the caller to
/// guess from an error string.
pub type FaultLog = Arc<Mutex<Option<ByteSourceError>>>;

/// How many bytes to fetch on a miss.
///
/// Large enough that a cluster's worth of frames is usually one fetch, small
/// enough that a seek does not pull a megabyte that is immediately discarded.
const WINDOW_BYTES: u32 = 128 * 1024;

/// How many windows to keep.
///
/// Opening a file goes from its start to the index at its end and back, and a
/// seek passes through both again; each trip should not be another request.
const WINDOWS_KEPT: usize = 4;

/// A seekable reader over bytes the platform fetches.
///
/// A clone starts where the original is, with the windows it holds, and reports
/// to the same fault log.
#[derive(Debug, Clone)]
pub struct ByteSourceReader {
    source: Arc<dyn ByteSource>,
    len: u64,
    position: u64,
    /// What was fetched last, the window in use first.
    windows: VecDeque<Window>,
    fault: FaultLog,
}

/// A stretch of the file.
#[derive(Debug, Clone)]
struct Window {
    start: u64,
    bytes: Arc<Vec<u8>>,
}

impl Window {
    /// The bytes from `position` on, unless it lies outside.
    fn from(&self, position: u64) -> Option<&[u8]> {
        let offset = usize::try_from(position.checked_sub(self.start)?).ok()?;
        self.bytes.get(offset..).filter(|bytes| !bytes.is_empty())
    }
}

impl ByteSourceReader {
    /// Wrap `source`, positioned at its start.
    #[must_use]
    pub fn new(source: Arc<dyn ByteSource>) -> Self {
        let len = source.len();
        Self {
            source,
            len,
            position: 0,
            windows: VecDeque::new(),
            fault: FaultLog::default(),
        }
    }

    /// A handle on this reader's fault log.
    ///
    /// Taken before the reader is moved into a parser that offers no way back
    /// to it.
    #[must_use]
    pub fn fault_log(&self) -> FaultLog {
        Arc::clone(&self.fault)
    }

    /// The total size of the underlying source.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the source holds no bytes at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The current position.
    pub(crate) fn position(&self) -> u64 {
        self.position
    }

    /// Put the window holding the current position first, fetching it if none
    /// does.
    fn load_window(&mut self) -> Result<(), ByteSourceError> {
        let held = self
            .windows
            .iter()
            .position(|window| window.from(self.position).is_some());
        match held {
            Some(0) => Ok(()),
            Some(index) => {
                if let Some(window) = self.windows.remove(index) {
                    self.windows.push_front(window);
                }
                Ok(())
            }
            None => self.refill(),
        }
    }

    /// Fetch a window starting at the current position.
    fn refill(&mut self) -> Result<(), ByteSourceError> {
        // Never ask for more than remains: `read_at` treats a short read as an
        // error, so a request that overruns the end would fail rather than
        // return the tail.
        let remaining = self.len.saturating_sub(self.position);
        let wanted = u32::try_from(remaining.min(u64::from(WINDOW_BYTES))).unwrap_or(WINDOW_BYTES);
        match self.source.read_at(self.position, wanted) {
            Ok(bytes) => {
                self.windows.truncate(WINDOWS_KEPT - 1);
                self.windows.push_front(Window {
                    start: self.position,
                    bytes: Arc::new(bytes),
                });
                Ok(())
            }
            Err(error) => {
                *self
                    .fault
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error.clone());
                Err(error)
            }
        }
    }
}

impl Read for ByteSourceReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() || self.position >= self.len {
            return Ok(0);
        }

        self.load_window().map_err(std::io::Error::other)?;

        // A source that returned fewer bytes than asked for leaves the window
        // empty; treating that as EOF rather than looping forever is the only
        // safe reading of it.
        let Some(available) = self
            .windows
            .front()
            .and_then(|window| window.from(self.position))
        else {
            return Ok(0);
        };

        let count = available.len().min(out.len());
        out[..count].copy_from_slice(&available[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for ByteSourceReader {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        // Seeking past the end is legal and must not error: the parser probes
        // beyond the last element to detect EOF, and an error there would be
        // reported as a malformed container.
        let target = match from {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::End(delta) => i128::from(self.len) + i128::from(delta),
            SeekFrom::Current(delta) => i128::from(self.position) + i128::from(delta),
        };

        if target < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "seek to a negative position",
            ));
        }

        self.position = u64::try_from(target)
            .map_err(|_| std::io::Error::other("seek beyond the addressable range"))?;
        Ok(self.position)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_source::InMemoryByteSource;

    fn reader_over(bytes: Vec<u8>) -> ByteSourceReader {
        ByteSourceReader::new(Arc::new(InMemoryByteSource::new(bytes)))
    }

    #[test]
    fn a_linear_read_returns_every_byte_in_order() {
        let bytes: Vec<u8> = (0..=u8::MAX).collect();
        let mut reader = reader_over(bytes.clone());

        let mut read_back = Vec::new();
        reader.read_to_end(&mut read_back).expect("read failed");

        assert_eq!(read_back, bytes);
    }

    #[test]
    fn a_read_after_a_seek_starts_at_the_seeked_byte() {
        let bytes: Vec<u8> = (0..100).collect();
        let mut reader = reader_over(bytes);

        reader.seek(SeekFrom::Start(40)).expect("seek failed");
        let mut buf = [0_u8; 4];
        reader.read_exact(&mut buf).expect("read failed");

        assert_eq!(buf, [40, 41, 42, 43]);
    }

    #[test]
    fn seek_from_end_and_current_resolve_against_the_right_origin() {
        let mut reader = reader_over((0..100).collect());

        assert_eq!(reader.seek(SeekFrom::End(-10)).expect("seek failed"), 90);
        assert_eq!(reader.seek(SeekFrom::Current(-5)).expect("seek failed"), 85);
        assert_eq!(reader.seek(SeekFrom::Current(10)).expect("seek failed"), 95);
    }

    #[test]
    fn reading_at_or_past_the_end_reports_eof_rather_than_failing() {
        // The parser probes past the last element to find EOF. If that came
        // back as an error it would be reported as a malformed container --
        // which is a user-visible lie about the file.
        let mut reader = reader_over((0..10).collect());

        reader.seek(SeekFrom::Start(10)).expect("seek failed");
        assert_eq!(reader.read(&mut [0_u8; 4]).expect("read failed"), 0);

        reader.seek(SeekFrom::Start(9_999)).expect("seek failed");
        assert_eq!(reader.read(&mut [0_u8; 4]).expect("read failed"), 0);
    }

    #[test]
    fn seeking_before_the_start_is_an_error_rather_than_a_clamp() {
        let mut reader = reader_over((0..10).collect());

        let error = reader
            .seek(SeekFrom::Current(-1))
            .expect_err("expected refusal");

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_window_serves_many_reads_from_one_fetch() {
        // The reason this type exists: without coalescing, one ranged HTTP
        // request per element would make opening a file take thousands.
        let source = Arc::new(InMemoryByteSource::new(vec![7_u8; 4096]));
        let mut reader = ByteSourceReader::new(source.clone());

        for _ in 0..512 {
            let mut byte = [0_u8; 1];
            reader.read_exact(&mut byte).expect("read failed");
        }

        assert_eq!(source.read_count(), 1);
    }

    /// A window is the whole fetch size: reading every byte of one costs one
    /// request, and the byte after it the next.
    #[test]
    fn one_fetch_serves_a_whole_window_and_no_more() {
        let window = WINDOW_BYTES as usize;
        let source = Arc::new(InMemoryByteSource::new(vec![7_u8; 2 * window]));
        let mut reader = ByteSourceReader::new(source.clone());

        let mut chunk = vec![0_u8; window];
        reader.read_exact(&mut chunk).expect("read failed");
        assert_eq!(source.read_count(), 1);

        reader.read_exact(&mut [0_u8; 1]).expect("read failed");
        assert_eq!(source.read_count(), 2);
    }

    /// Asking for no bytes fetches none, wherever the reader stands.
    #[test]
    fn an_empty_read_fetches_nothing() {
        let source = Arc::new(InMemoryByteSource::new(vec![7_u8; 4096]));
        let mut reader = ByteSourceReader::new(source.clone());

        assert_eq!(reader.read(&mut []).expect("read failed"), 0);
        assert_eq!(source.read_count(), 0);
    }

    /// The start itself is a position a seek may land on, from any origin.
    #[test]
    fn seeking_to_the_start_is_allowed_from_every_origin() {
        let mut reader = reader_over((0..10).collect());

        assert_eq!(reader.seek(SeekFrom::Start(0)).expect("seek failed"), 0);
        reader.seek(SeekFrom::Start(4)).expect("seek failed");
        assert_eq!(reader.seek(SeekFrom::Current(-4)).expect("seek failed"), 0);
        assert_eq!(reader.seek(SeekFrom::End(-10)).expect("seek failed"), 0);
    }

    /// The reader reports the source's size.
    #[test]
    fn the_reader_reports_the_sources_size() {
        let reader = reader_over(vec![0_u8; 4096]);

        assert_eq!(reader.len(), 4096);
        assert!(!reader.is_empty());
    }

    #[test]
    fn an_empty_source_reads_as_eof_immediately() {
        let mut reader = reader_over(Vec::new());

        assert!(reader.is_empty());
        assert_eq!(reader.read(&mut [0_u8; 4]).expect("read failed"), 0);
    }

    #[test]
    fn a_source_failure_surfaces_as_an_io_error_carrying_its_reason() {
        // The extractor turns this back into ExtractorError::Source, so the
        // detail has to survive the round trip through io::Error.
        let source = Arc::new(InMemoryByteSource::failing_after(vec![0_u8; 4096], 0));
        let mut reader = ByteSourceReader::new(source);

        let error = reader.read(&mut [0_u8; 16]).expect_err("expected failure");

        assert!(
            error.to_string().contains("configured to fail"),
            "reason was lost: {error}"
        );
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use crate::byte_source::InMemoryByteSource;
    use proptest::prelude::*;

    /// Bytes that differ at every offset a test could confuse with another:
    /// no short period, so a read served from the wrong place in a window
    /// cannot happen to match.
    fn content(len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| {
                let mixed = (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                mixed.to_be_bytes()[0]
            })
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever the parser asks for, in whatever order, a read returns
        /// exactly the source's bytes at the position it was made from --
        /// across window refills -- and never more than was asked for or than
        /// remains.
        #[test]
        fn a_read_is_exactly_the_source_slice(
            len in 0_usize..(3 * WINDOW_BYTES as usize),
            steps in proptest::collection::vec(
                (proptest::option::of(any::<proptest::sample::Index>()), 0_usize..70_000),
                1..40,
            ),
        ) {
            let bytes = content(len);
            let mut reader = ByteSourceReader::new(Arc::new(InMemoryByteSource::new(bytes.clone())));
            let mut position = 0_usize;

            for (seek, wanted) in steps {
                if let Some(target) = seek {
                    // Including one past the end, which the parser probes.
                    position = target.index(len + 2);
                    prop_assert_eq!(
                        reader.seek(SeekFrom::Start(position as u64)).expect("seekable"),
                        position as u64
                    );
                }
                let mut out = vec![0_u8; wanted];
                let count = reader.read(&mut out).expect("in-memory reads succeed");
                let remaining = len.saturating_sub(position);
                prop_assert!(count <= wanted.min(remaining));
                if wanted > 0 && remaining > 0 {
                    prop_assert!(count > 0, "a read with bytes left made no progress");
                }
                prop_assert_eq!(&out[..count], &bytes[position.min(len)..position.min(len) + count]);
                position += count;
                prop_assert_eq!(reader.stream_position().expect("known"), position as u64);
            }
        }
    }
}
