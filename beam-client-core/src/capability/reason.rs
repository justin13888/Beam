//! Why a source was chosen, and why each other one was not, as data.
//!
//! The core decides; each client phrases. A sentence built here would be
//! English on every device whatever its locale, so the outcome crosses the
//! FFI as an enum with whatever parameters a sentence about it needs, and
//! Android and Apple word it from their own string resources (#544).
//!
//! The one English rendering left, [`RejectionCause::describe`], is for the
//! places that are not UI copy: the detail of the [`crate::BeamError`] a
//! selection with nothing playable fails with, and logs.

use super::select::RejectionReason;

/// Why a [`super::SourceSelection`] chose the source it did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SelectionReason {
    /// The viewer picked this file in the source picker.
    Chosen,
    /// The highest-quality source this device can play.
    Highest,
    /// The smallest playable source, to save data.
    Smallest,
    /// The highest-quality source that does not exceed the screen.
    BestForScreen,
    /// Every playable source exceeds the screen; this is the least of them.
    LowestAboveScreen,
    /// The best source the link measured can carry, where a better one would
    /// have been chosen without it.
    FitsLink,
    /// The link measured carries no playable source; this one asks the least
    /// of it.
    NoneFitsLink,
    /// Playback kept stalling, so it stepped down to this smaller file.
    Downgraded {
        /// The new file's height in pixels, where it is known.
        height: Option<u32>,
    },
}

/// What exactly ruled a source out, with what a sentence about it names.
///
/// Every variant falls under one [`RejectionReason`], given by
/// [`Self::reason`]; the cause is the finer, phraseable form of it. Codec and
/// container names are upper-cased as the picker shows them (`HEVC`, `MKV`):
/// they are identifiers, the same in every language.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RejectionCause {
    /// A Blu-ray folder rip, which no native player here is confirmed to
    /// demux.
    DiscStructureUnsupported,
    /// The player cannot demux the container.
    ContainerUnsupported {
        /// The container, upper-cased.
        container: String,
    },
    /// The source carries no video stream.
    NoVideoStream,
    /// No decoder for the video codec.
    VideoCodecUnsupported {
        /// The video codec, upper-cased.
        codec: String,
    },
    /// The codec's decoder does not reach this resolution.
    ResolutionExceedsDecoder {
        /// The video codec, upper-cased.
        codec: String,
        /// The source's width in pixels.
        width: u32,
        /// The source's height in pixels.
        height: u32,
    },
    /// The codec's decoder does not reach this bit rate.
    BitrateExceedsDecoder {
        /// The video codec, upper-cased.
        codec: String,
        /// The source's bit rate, in whole megabits per second (rounded
        /// down).
        megabits_per_second: u64,
    },
    /// The stream is HDR in a form nothing here can decode.
    HdrUnsupported {
        /// The HDR format, as probed (`HDR10`, `Dolby Vision`, ...).
        hdr_format: String,
    },
    /// No decoder for any of the audio tracks.
    AudioCodecUnsupported {
        /// Every audio track's codec, upper-cased, in the file's order.
        codecs: Vec<String>,
    },
    /// Only a software decoder matched, and software decoding is turned off.
    SoftwareDecodeDisabled {
        /// The video codec, upper-cased.
        codec: String,
    },
    /// The file the viewer picked is no longer among the title's sources.
    NoLongerAvailable,
    /// Playable, but another source suited the policy better.
    NotBestMatch,
    /// Playable, but more than the link measured can carry.
    ExceedsLink {
        /// What it needs of a link, in bits per second.
        required_bps: u64,
    },
}

impl RejectionCause {
    /// The machine-readable reason this cause falls under.
    ///
    /// Exhaustive with no wildcard arm, so a new cause cannot be added
    /// without deciding which reason -- and so which telemetry bucket -- it
    /// counts under.
    #[must_use]
    pub const fn reason(&self) -> RejectionReason {
        match self {
            Self::DiscStructureUnsupported => RejectionReason::DiscStructureUnsupported,
            Self::ContainerUnsupported { .. } => RejectionReason::ContainerUnsupported,
            Self::NoVideoStream => RejectionReason::NoVideoStream,
            Self::VideoCodecUnsupported { .. } => RejectionReason::VideoCodecUnsupported,
            Self::ResolutionExceedsDecoder { .. } => RejectionReason::ResolutionExceedsDecoder,
            Self::BitrateExceedsDecoder { .. } => RejectionReason::BitrateExceedsDecoder,
            Self::HdrUnsupported { .. } => RejectionReason::HdrUnsupported,
            Self::AudioCodecUnsupported { .. } => RejectionReason::AudioCodecUnsupported,
            Self::SoftwareDecodeDisabled { .. } => RejectionReason::SoftwareDecodeDisabled,
            Self::NoLongerAvailable | Self::NotBestMatch | Self::ExceedsLink { .. } => {
                RejectionReason::ExcludedByPolicy
            }
        }
    }

    /// The cause in English, for an error's detail and for logs -- never for
    /// a screen, which phrases the cause from its own resources.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::DiscStructureUnsupported => {
                "Blu-ray disc folders cannot be played on this device".to_owned()
            }
            Self::ContainerUnsupported { container } => {
                format!("This device cannot open {container} files")
            }
            Self::NoVideoStream => "This file has no video stream".to_owned(),
            Self::VideoCodecUnsupported { codec } => format!("No {codec} decoder on this device"),
            Self::ResolutionExceedsDecoder {
                codec,
                width,
                height,
            } => format!("This device's {codec} decoder does not reach {width}x{height}"),
            Self::BitrateExceedsDecoder {
                codec,
                megabits_per_second,
            } => format!("This device's {codec} decoder does not reach {megabits_per_second} Mbps"),
            Self::HdrUnsupported { hdr_format } => {
                format!("This device cannot decode {hdr_format}")
            }
            Self::AudioCodecUnsupported { codecs } => {
                format!("No decoder for this file's audio ({})", codecs.join(", "))
            }
            Self::SoftwareDecodeDisabled { codec } => {
                format!("{codec} on this device is software-only, which is turned off")
            }
            Self::NoLongerAvailable => "That version is no longer available".to_owned(),
            Self::NotBestMatch => "Available, but not the best match for this device".to_owned(),
            Self::ExceedsLink { required_bps } => format!(
                "Needs a connection of {} Mbps",
                required_bps.div_ceil(1_000_000)
            ),
        }
    }
}
