//! Beam's Matroska demuxer, and its repackaging for a browser.
//!
//! [ADR-0004] commits Beam to direct play: the server never transcodes and
//! never remuxes, so a client that cannot open a container has to open it
//! itself. This crate is the one parser every client that must do so shares
//! ([ADR-0025]):
//!
//! - `beam-client-core` wraps [`MatroskaExtractor`] for UniFFI, and the Apple
//!   client feeds its samples to the platform's hardware decoders ([ADR-0013]).
//! - `beam-web` runs [`fmp4::Remuxer`] as WebAssembly in a worker, and appends
//!   what it produces to Media Source Extensions.
//!
//! It fetches nothing and decodes nothing: bytes come through [`ByteSource`],
//! and encoded samples go out. It names no HTTP, TLS, UniFFI or generated API
//! type, which is what lets it build for `wasm32-unknown-unknown`;
//! `mise run demux:wasm` holds it to that.
//!
//! [ADR-0004]: ../../docs/architecture/decisions/ADR-0004-never-transcode.md
//! [ADR-0013]: ../../docs/architecture/decisions/ADR-0013-apple-client-two-engines.md
//! [ADR-0025]: ../../docs/architecture/decisions/ADR-0025-browser-matroska-playback.md

pub mod byte_source;
mod codec;
mod error;
pub mod fmp4;
mod layout;
mod mkv;
mod progress;
mod reader;
#[cfg(test)]
mod test_media;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use byte_source::ByteSource;
pub use codec::{AudioCodec, VideoCodec};
pub use error::{ByteSourceError, ExtractorError};
pub use layout::Font;
pub use mkv::{
    CONTAINERS, EncodedSample, ExtractorTrack, MatroskaExtractor, SubtitleFormat, TrackKind,
};
pub use reader::ByteSourceReader;
