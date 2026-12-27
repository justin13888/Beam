//! The codec vocabulary, as UniFFI sees it.
//!
//! The enums and every table that lands on them are `beam-demux`'s, because the
//! browser's demuxer needs them too. What follows declares their shape to
//! UniFFI, which generates the bindings from it and fails to compile where it
//! differs from the type itself.

pub use beam_demux::{AudioCodec, VideoCodec};

/// A video codec, normalised from either vocabulary.
#[uniffi::remote(Enum)]
pub enum VideoCodec {
    /// H.264 / AVC.
    H264,
    /// H.265 / HEVC.
    H265,
    /// AOMedia Video 1.
    Av1,
    /// VP9.
    Vp9,
    /// VP8.
    Vp8,
    /// MPEG-2 Part 2.
    Mpeg2,
    /// MPEG-4 Part 2.
    Mpeg4,
    /// SMPTE VC-1.
    Vc1,
    /// Recognised by neither table.
    Unknown,
}

/// An audio codec, normalised from either vocabulary.
#[uniffi::remote(Enum)]
pub enum AudioCodec {
    /// Advanced Audio Coding.
    Aac,
    /// Opus.
    Opus,
    /// Dolby Digital.
    Ac3,
    /// Dolby Digital Plus.
    Eac3,
    /// DTS, including its extensions.
    Dts,
    /// Dolby TrueHD.
    TrueHd,
    /// Free Lossless Audio Codec.
    Flac,
    /// Vorbis.
    Vorbis,
    /// MPEG-1/2 Audio Layer III.
    Mp3,
    /// Linear PCM, in any of its endian/width spellings.
    Pcm,
    /// Recognised by neither table.
    Unknown,
}
