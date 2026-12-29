//! Deciding which of a title's files this device should actually play.
//!
//! Beam never transcodes ([ADR-0004]), so the server offers whatever files an
//! operator happened to index and the client must choose among them. That
//! makes this module the substance of a native client: a browser that cannot
//! decode HEVC simply fails, whereas a device with a hardware HEVC decoder
//! plays the same file untouched. The rule lives here, once, rather than
//! three times across Android, Apple, and GTK.
//!
//! Quality switching is a discrete action, never an automatic ladder -- there
//! is no ABR to fall back on, so a wrong automatic choice is a failed playback
//! rather than a rebuffer. The one automatic switch is the visible downgrade
//! [`rebuffer`] and [`select_downgrade`] decide between them: a smaller
//! existing file, after sustained rebuffering, and only when the viewer did
//! not pick the source themselves.
//!
//! [ADR-0004]: ../../../docs/architecture/decisions/ADR-0004-never-transcode.md

pub mod buffering;
pub mod codec;
pub mod extras;
pub mod link_speed;
pub mod preload;
pub mod reason;
pub mod rebuffer;
pub mod receiver;
pub mod recovery;
pub mod select;
pub mod start_tracks;

pub use codec::{AudioCodec, VideoCodec};
pub use reason::{RejectionCause, SelectionReason};
pub use rebuffer::RebufferDetector;
pub use select::{
    MediaSourceView, Playability, QualityPolicy, RejectedSource, RejectionReason, SourceSelection,
    select_downgrade, select_source,
};
pub use start_tracks::{StartSubtitle, StartTracks};

/// One decoder the device reports through `MediaCodecList`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DecoderCapability {
    /// The MIME type, exactly as Android reported it.
    pub mime_type: String,

    /// Whether the decoder is hardware-backed. Software decoders are treated
    /// as a last resort rather than a disqualification: they play, but a 4K
    /// HEVC stream through one will stutter, and the user is told so.
    pub is_hardware_accelerated: bool,

    /// Largest width the decoder advertises, if it declared one.
    pub max_width: Option<u32>,

    /// Largest height the decoder advertises, if it declared one.
    pub max_height: Option<u32>,

    /// Highest bit rate the decoder advertises, if it declared one.
    pub max_bitrate_bps: Option<u64>,

    /// Whether the decoder advertises an HDR10 profile.
    pub supports_hdr10: bool,

    /// Whether the decoder advertises a Dolby Vision profile.
    pub supports_dolby_vision: bool,

    /// Whether the decoder advertises a 10-bit profile. An 8-bit-only decoder
    /// cannot play a 10-bit stream even at a supported resolution.
    pub supports_10_bit: bool,
}

impl DecoderCapability {
    /// Whether this decoder can carry `width` x `height`.
    ///
    /// A decoder that declared no maximum is taken at its word rather than
    /// assumed unlimited-but-suspect: `MediaCodecInfo` omitting the field
    /// means "no declared ceiling", and inventing one here would reject
    /// sources that in fact play.
    #[must_use]
    pub fn accepts_size(&self, width: u32, height: u32) -> bool {
        self.max_width.is_none_or(|max| width <= max)
            && self.max_height.is_none_or(|max| height <= max)
    }

    /// Whether this decoder can carry `bits_per_second`.
    #[must_use]
    pub fn accepts_bitrate(&self, bits_per_second: u64) -> bool {
        self.max_bitrate_bps
            .is_none_or(|max| bits_per_second <= max)
    }
}

/// What this device can decode and display.
///
/// Assembled on the foreign side, where the platform APIs live, and handed to
/// the core so the decision itself stays portable.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DeviceProfile {
    /// Every video decoder the device reports.
    pub video_decoders: Vec<DecoderCapability>,

    /// Every audio decoder the device reports.
    pub audio_decoders: Vec<DecoderCapability>,

    /// Containers the player's extractors can demux, lowercased (`mkv`,
    /// `mp4`, ...). Codec support is worthless if the container cannot be
    /// opened, and this is the most common reason a file that "should" play
    /// does not.
    pub supported_containers: Vec<String>,

    /// The display's width in pixels, used by
    /// [`QualityPolicy::MatchScreen`].
    pub display_width: u32,

    /// The display's height in pixels.
    pub display_height: u32,

    /// Whether the display can present HDR.
    pub display_supports_hdr: bool,

    /// Preferred audio languages, best first, as ISO 639 codes.
    pub preferred_audio_languages: Vec<String>,

    /// Whether to consider software decoders at all. Off by default on
    /// battery-powered devices in the UI, but the core does not assume.
    pub allow_software_decode: bool,
}

impl DecoderCapability {
    /// The video codec this decoder handles, whichever vocabulary named it.
    ///
    /// [`DecoderCapability::mime_type`] holds whatever the platform calls the
    /// decoder: an Android `MediaCodecList` MIME type, or an Apple
    /// `CMVideoCodecType` four-character code. Normalising against only one of
    /// those would make every profile built by the other platform match
    /// nothing at all -- and the symptom would not be an error but a library
    /// in which every title is reported unplayable.
    ///
    /// Android is tried first because its MIME types are the longer, more
    /// distinctive strings; a four-character code cannot be mistaken for one.
    #[must_use]
    pub fn video_codec(&self) -> VideoCodec {
        match VideoCodec::from_android_mime(&self.mime_type) {
            VideoCodec::Unknown => VideoCodec::from_apple_fourcc(&self.mime_type),
            known => known,
        }
    }

    /// The audio codec this decoder handles, whichever vocabulary named it.
    #[must_use]
    pub fn audio_codec(&self) -> AudioCodec {
        match AudioCodec::from_android_mime(&self.mime_type) {
            AudioCodec::Unknown => AudioCodec::from_apple_fourcc(&self.mime_type),
            known => known,
        }
    }
}

impl DeviceProfile {
    /// The best decoder for `codec`, preferring hardware.
    #[must_use]
    pub fn video_decoder_for(&self, codec: VideoCodec) -> Option<&DecoderCapability> {
        best_decoder(&self.video_decoders, |decoder| {
            decoder.video_codec() == codec
        })
    }

    /// The best decoder for `codec`, preferring hardware.
    #[must_use]
    pub fn audio_decoder_for(&self, codec: AudioCodec) -> Option<&DecoderCapability> {
        best_decoder(&self.audio_decoders, |decoder| {
            decoder.audio_codec() == codec
        })
    }

    /// Whether the player can demux `container`.
    ///
    /// `container` is what the server probed, which is FFmpeg's
    /// comma-separated list of the demuxers that matched the file
    /// (`mov,mp4,m4a,3gp,3g2,mj2` for an MP4, `matroska,webm` for Matroska
    /// and WebM alike), or a single name. The player can demux the file when
    /// it lists any one of those names. FFmpeg names Matroska by its format
    /// rather than its extension, so `matroska` also matches a profile
    /// listing `mkv` -- see [`container_aliases`].
    #[must_use]
    pub fn supports_container(&self, container: &str) -> bool {
        if container_names(container).next().is_none() {
            // Beam does not always know the container. Refusing to play on
            // that basis would be worse than trying: the extractor sniffs
            // content anyway.
            return true;
        }
        container_lists_any(container, &self.supported_containers)
    }
}

/// Whether the probed `container` names any of `known`.
///
/// `container` is a single name or FFmpeg's comma-separated demuxer list, and
/// it matches when any one of its names equals a `known` entry -- in any case,
/// with or without a leading dot, and with FFmpeg's `matroska` also matching
/// `mkv` (see [`container_aliases`]). An unknown container (empty, or only
/// separators) names nothing, so it matches nothing: callers that would rather
/// attempt such a file, as [`DeviceProfile::supports_container`] does, decide
/// that before asking.
///
/// The one place the split and the alias live, so the core's source selection
/// and a platform's engine routing ([`crate::demux::core_demuxes_container`])
/// cannot disagree about what a probed list names.
pub(crate) fn container_lists_any(container: &str, known: &[String]) -> bool {
    known.iter().any(|known| {
        let known = normalise_container(known);
        container_names(container).any(|name| {
            name.eq_ignore_ascii_case(known)
                || container_aliases(name)
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(known))
        })
    })
}

/// The non-empty names in a probed container value, normalised.
fn container_names(container: &str) -> impl Iterator<Item = &str> {
    container
        .split(',')
        .map(normalise_container)
        .filter(|name| !name.is_empty())
}

/// One container name, without surrounding whitespace or a leading dot.
fn normalise_container(name: &str) -> &str {
    name.trim().trim_start_matches('.')
}

/// The file-extension spellings a platform lists for an FFmpeg demuxer name
/// that is not itself an extension.
///
/// Only names a demuxer list actually contains belong here: every other name
/// in `mov,mp4,m4a,3gp,3g2,mj2` is already the extension a platform lists.
fn container_aliases(demuxer: &str) -> &'static [&'static str] {
    if demuxer.eq_ignore_ascii_case("matroska") {
        &["mkv"]
    } else {
        &[]
    }
}

fn best_decoder(
    decoders: &[DecoderCapability],
    matches: impl Fn(&DecoderCapability) -> bool,
) -> Option<&DecoderCapability> {
    decoders
        .iter()
        .filter(|decoder| matches(decoder))
        // Hardware first, then the most capable of the remainder.
        .max_by_key(|decoder| {
            (
                decoder.is_hardware_accelerated,
                decoder.max_height.unwrap_or(u32::MAX),
            )
        })
}

// No `#[mutants::skip]` here: an attribute proc macro on a non-inline module
// declaration is unstable ("non-inline modules in proc macro input"). The
// literal `#[cfg(test)]` is what cargo-mutants skips, and the file is also
// excluded by path in `.cargo/mutants.toml`.
#[cfg(test)]
pub mod builders;

#[cfg(test)]
mod tests {
    use super::builders::DeviceProfileBuilder;
    use super::*;

    #[test]
    fn a_decoder_with_no_declared_ceiling_accepts_anything() {
        let decoder = DecoderCapability {
            mime_type: "video/avc".to_owned(),
            is_hardware_accelerated: true,
            max_width: None,
            max_height: None,
            max_bitrate_bps: None,
            supports_hdr10: false,
            supports_dolby_vision: false,
            supports_10_bit: false,
        };
        assert!(decoder.accepts_size(7680, 4320));
        assert!(decoder.accepts_bitrate(u64::MAX));
    }

    #[test]
    fn a_declared_ceiling_is_enforced_on_both_axes() {
        let decoder = DecoderCapability {
            mime_type: "video/avc".to_owned(),
            is_hardware_accelerated: true,
            max_width: Some(1920),
            max_height: Some(1080),
            max_bitrate_bps: Some(20_000_000),
            supports_hdr10: false,
            supports_dolby_vision: false,
            supports_10_bit: false,
        };
        assert!(decoder.accepts_size(1920, 1080));
        assert!(!decoder.accepts_size(3840, 2160));
        // Each axis on its own: an ultrawide too wide, a portrait too tall.
        assert!(!decoder.accepts_size(3840, 1080));
        assert!(!decoder.accepts_size(1920, 2160));
        assert!(decoder.accepts_bitrate(20_000_000));
        assert!(!decoder.accepts_bitrate(80_000_000));
    }

    #[test]
    fn a_hardware_decoder_is_chosen_over_a_software_one_for_the_same_codec() {
        let profile = DeviceProfileBuilder::new()
            .software_video("video/hevc", 3840, 2160)
            .hardware_video("video/hevc", 1920, 1080)
            .build();
        let chosen = profile
            .video_decoder_for(VideoCodec::H265)
            .expect("a decoder");
        assert!(
            chosen.is_hardware_accelerated,
            "hardware must win even when the software decoder claims more pixels"
        );
    }

    #[test]
    fn container_support_ignores_case_and_a_leading_dot() {
        let profile = DeviceProfileBuilder::new()
            .containers(&["mkv", "mp4"])
            .build();
        assert!(profile.supports_container("MKV"));
        assert!(profile.supports_container(".mp4"));
        assert!(!profile.supports_container("avi"));
    }

    #[test]
    fn a_probed_demuxer_list_is_supported_when_the_profile_lists_any_of_its_names() {
        // The server stores what FFmpeg's probe reports: the list of every
        // demuxer that matched (pinned by beam-index's real-media probe
        // tests), never a single extension.
        for (probed, listed, expected) in [
            ("mov,mp4,m4a,3gp,3g2,mj2", &["mp4"][..], true),
            ("mov,mp4,m4a,3gp,3g2,mj2", &["mov"][..], true),
            ("mov,mp4,m4a,3gp,3g2,mj2", &["3gp"][..], true),
            ("MOV,MP4,M4A,3GP,3G2,MJ2", &["mp4"][..], true),
            ("mov,mp4,m4a,3gp,3g2,mj2", &["mkv", "webm"][..], false),
            // FFmpeg names Matroska by format, a platform by extension.
            ("matroska,webm", &["mkv"][..], true),
            ("matroska,webm", &["webm"][..], true),
            ("matroska,webm", &["mp4", "mov"][..], false),
            ("matroska", &["mkv"][..], true),
            // A name must match whole, not as a substring of the list.
            ("mov,mp4,m4a,3gp,3g2,mj2", &["mp"][..], false),
            ("mpegts", &["mpegts"][..], true),
            ("mpegts", &["mkv"][..], false),
        ] {
            let profile = DeviceProfileBuilder::new().containers(listed).build();
            assert_eq!(
                profile.supports_container(probed),
                expected,
                "{probed} against a profile listing {listed:?}"
            );
        }
    }

    #[test]
    fn an_unknown_container_is_attempted_rather_than_refused() {
        // Beam leaves container_format null for some files. Refusing on that
        // basis would reject sources that play fine, since the extractor
        // sniffs the content regardless.
        let profile = DeviceProfileBuilder::new().containers(&["mkv"]).build();
        assert!(profile.supports_container(""));
    }

    #[test]
    fn a_decoder_named_in_either_platform_vocabulary_resolves_to_the_same_codec() {
        // `mime_type` holds whatever the platform calls the decoder: an
        // Android MediaCodecList MIME, or an Apple CMVideoCodecType
        // four-character code. Normalising against only one of them would make
        // every profile built by the other platform match nothing -- and the
        // symptom is not an error but a library where every title reports as
        // unplayable.
        for (android, apple, expected) in [
            ("video/avc", "avc1", VideoCodec::H264),
            ("video/hevc", "hvc1", VideoCodec::H265),
            ("video/av01", "av01", VideoCodec::Av1),
        ] {
            let android_profile = DeviceProfileBuilder::new()
                .hardware_video(android, 3840, 2160)
                .build();
            let apple_profile = DeviceProfileBuilder::new()
                .hardware_video(apple, 3840, 2160)
                .build();

            assert!(
                android_profile.video_decoder_for(expected).is_some(),
                "{android} did not resolve to {expected:?}"
            );
            assert!(
                apple_profile.video_decoder_for(expected).is_some(),
                "{apple} did not resolve to {expected:?}"
            );
        }
    }

    #[test]
    fn an_apple_audio_decoder_resolves_the_same_way_an_android_one_does() {
        for (android, apple, expected) in [
            ("audio/mp4a-latm", "aac ", AudioCodec::Aac),
            ("audio/ac3", "ac-3", AudioCodec::Ac3),
            ("audio/eac3", "ec-3", AudioCodec::Eac3),
        ] {
            let android_profile = DeviceProfileBuilder::new().hardware_audio(android).build();
            let apple_profile = DeviceProfileBuilder::new().hardware_audio(apple).build();

            assert!(android_profile.audio_decoder_for(expected).is_some());
            assert!(apple_profile.audio_decoder_for(expected).is_some());
        }
    }

    #[test]
    fn a_decoder_name_from_neither_vocabulary_matches_nothing() {
        // Falling back across tables must not become "match anything": a
        // profile listing an unrecognised decoder should offer no decoder at
        // all, not the first one in the list.
        let profile = DeviceProfileBuilder::new()
            .hardware_video("video/nonsense", 3840, 2160)
            .build();

        assert!(profile.video_decoder_for(VideoCodec::H264).is_none());
        assert!(profile.video_decoder_for(VideoCodec::Unknown).is_some());
    }
}
