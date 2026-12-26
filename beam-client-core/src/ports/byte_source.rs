//! Random-access byte reads, implemented by the foreign side.
//!
//! The core demuxes containers ([`crate::demux`]) but never fetches their
//! bytes. That split is the same one [`crate::ffi::PlaybackHttpConfig`] draws
//! for the platform player, and for the same reason: the platform already has
//! a tuned HTTP stack with connection reuse, background transfer and the
//! user's trust decisions wired in, and routing a whole media file through the
//! FFI boundary would buy nothing but copies. Apple supplies one
//! implementation over `URLSession` ranged requests and another over a local
//! file, and the extractor cannot tell them apart.
//!
//! Deliberately **synchronous**. The Matroska parser pulls bytes as it walks
//! the element tree, so an async boundary here would mean either blocking on a
//! future inside a sync parser or rewriting the parser; the extractor is
//! already required to run off the caller's main thread, which is where a
//! blocking read belongs anyway.

use crate::error::ByteSourceError;
use std::sync::Arc;

/// Random-access reads over some sequence of bytes the platform owns.
#[uniffi::export(with_foreign)]
pub trait ByteSource: Send + Sync + std::fmt::Debug {
    /// The total number of bytes available.
    ///
    /// Must not change across the life of the source. A stream whose length is
    /// unknown cannot back a seekable demuxer and should not be offered here.
    fn len(&self) -> u64;

    /// Read exactly `length` bytes starting at `offset`.
    ///
    /// A short read is an error, not a truncated success: the parser treats
    /// the returned slice as the bytes it asked for, and silently returning
    /// fewer would be read as a malformed container rather than as a failed
    /// fetch.
    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, ByteSourceError>;
}

/// Hands the demuxer a foreign [`ByteSource`].
#[derive(Debug)]
pub(crate) struct ForeignByteSource(pub(crate) Arc<dyn ByteSource>);

impl beam_demux::ByteSource for ForeignByteSource {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, ByteSourceError> {
        self.0.read_at(offset, length)
    }
}
