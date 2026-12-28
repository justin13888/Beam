//! What a television can be handed, and when its link has to be replaced.
//!
//! A receiver fetches the file itself with a media grant (ADR-0022), and Beam
//! never converts one for it (ADR-0004). No sender is told what a receiver
//! decodes, so the version is chosen by what every receiver of its kind is
//! documented to play.

use super::select::{AudioTrackView, MediaSourceView};

/// A kind of television receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Receiver {
    /// Google Cast's default media receiver, on any Chromecast.
    Cast,
    /// An `AirPlay` receiver.
    AirPlay,
}

impl Receiver {
    /// Whether every receiver of this kind plays `source`.
    fn plays(self, source: &MediaSourceView) -> bool {
        let Some(video) = source.video_codec.as_deref() else {
            return false;
        };
        if source.disc_structure.is_some() {
            return false;
        }
        let has_container = |name: &str| {
            source
                .container
                .as_deref()
                .is_some_and(|names| names.split(',').any(|it| it.trim() == name))
        };
        let fits = |width, height| {
            source.width.is_some_and(|it| it <= width)
                && source.height.is_some_and(|it| it <= height)
        };
        let audio = starting_audio(source).map(|track| track.codec.as_str());
        let sounds = |codecs: &[&str]| audio.is_none_or(|codec| codecs.contains(&codec));
        match self {
            Self::Cast => {
                let is_mp4 = has_container("mp4") && video == "h264" && sounds(&["aac", "mp3"]);
                // FFmpeg names Matroska and WebM alike, and only WebM is
                // played: the one that holds these codecs is as good as one.
                let is_webm =
                    has_container("webm") && video == "vp8" && sounds(&["opus", "vorbis"]);
                (is_mp4 || is_webm) && source.hdr_format.is_none() && fits(1920, 1080)
            }
            Self::AirPlay => {
                (has_container("mp4") || has_container("mov"))
                    && ["h264", "hevc"].contains(&video)
                    && sounds(&["aac", "mp3", "ac3", "eac3", "alac"])
                    && fits(3840, 2160)
            }
        }
    }
}

/// The track a player left to itself starts on.
fn starting_audio(source: &MediaSourceView) -> Option<&AudioTrackView> {
    source
        .audio_tracks
        .iter()
        .find(|track| track.is_default)
        .or_else(|| source.audio_tracks.first())
}

/// The version to hand `receiver`: the one playing where it can play that,
/// else the first of `sources` it can. `None` where it can play none.
#[uniffi::export]
#[must_use]
#[expect(
    clippy::needless_pass_by_value,
    reason = "an exported function receives its arguments owned from the foreign side"
)]
pub fn receiver_source(
    sources: Vec<MediaSourceView>,
    current_file_id: String,
    receiver: Receiver,
) -> Option<MediaSourceView> {
    let playable = |source: &&MediaSourceView| receiver.plays(source);
    sources
        .iter()
        .filter(|source| source.contains_file(&current_file_id))
        .find(playable)
        .or_else(|| sources.iter().find(playable))
        .cloned()
}

/// How long before a grant expires it is replaced.
const RENEWAL_LEAD_SECS: i64 = 600;

/// The longest a grant is kept, whatever this device's clock makes of its
/// expiry: under the four hours one lasts.
const LONGEST_KEPT_SECS: i64 = 12_600;

/// The shortest, so a clock that is far ahead does not ask without end.
const SHORTEST_KEPT_SECS: i64 = 300;

/// How many seconds from now to replace a grant that expires at
/// `expires_at_unix`, so that what is playing on it never stops.
#[uniffi::export]
#[must_use]
pub fn grant_renewal_delay_secs(expires_at_unix: i64, now_unix: i64) -> u64 {
    expires_at_unix
        .saturating_sub(now_unix)
        .saturating_sub(RENEWAL_LEAD_SECS)
        .clamp(SHORTEST_KEPT_SECS, LONGEST_KEPT_SECS)
        .unsigned_abs()
}

#[cfg(test)]
mod tests {
    use super::super::builders::MediaSourceBuilder;
    use super::super::select::DiscStructure;
    use super::*;

    const MATROSKA: &str = "matroska,webm";

    #[test]
    fn a_receiver_is_only_handed_what_its_kind_plays() {
        let mp4 = || MediaSourceBuilder::new("file");
        let stereo = |codec| [(codec, None, 2, true)];
        // (what it is, the source, on Cast, over AirPlay)
        let cases = [
            ("1080p H.264", mp4(), true, true),
            ("2160p H.264", mp4().video("h264", 3840, 2160), false, true),
            ("too tall", mp4().video("h264", 1080, 1920), false, true),
            ("HEVC", mp4().video("hevc", 1920, 1080), false, true),
            ("8K HEVC", mp4().video("hevc", 7680, 4320), false, false),
            ("HDR", mp4().hdr("HDR10"), false, true),
            ("AC-3", mp4().audio(&stereo("ac3")), false, true),
            ("DTS", mp4().audio(&stereo("dts")), false, false),
            ("silent", mp4().audio(&[]), true, true),
            (
                "AAC it does not start on",
                mp4().audio(&[("aac", None, 2, false), ("dts", None, 6, true)]),
                false,
                false,
            ),
            (
                "no default, AAC first",
                mp4().audio(&[("aac", None, 2, false), ("dts", None, 6, false)]),
                true,
                true,
            ),
            ("Matroska", mp4().container(MATROSKA), false, false),
            (
                "WebM",
                mp4()
                    .container(MATROSKA)
                    .video("vp8", 1280, 720)
                    .audio(&stereo("vorbis")),
                true,
                false,
            ),
            (
                "WebM's picture with another's sound",
                mp4().container(MATROSKA).video("vp8", 1280, 720),
                false,
                false,
            ),
            ("no picture", mp4().without_video(), false, false),
            ("a disc", mp4().disc(DiscStructure::Dvd), false, false),
        ];
        for (name, source, on_cast, over_airplay) in cases {
            let source = source.build();
            assert_eq!(Receiver::Cast.plays(&source), on_cast, "{name} on Cast");
            assert_eq!(
                Receiver::AirPlay.plays(&source),
                over_airplay,
                "{name} over AirPlay"
            );
        }
    }

    #[test]
    fn the_version_playing_is_kept_where_it_plays_there_too() {
        let sources = vec![
            MediaSourceBuilder::new("remux").container(MATROSKA).build(),
            MediaSourceBuilder::new("first").build(),
            MediaSourceBuilder::new("second")
                .parts(&[("second", 1.0), ("second-2", 1.0)])
                .build(),
        ];
        let chosen = |current: &str, sources: &[MediaSourceView]| {
            receiver_source(sources.to_vec(), current.to_owned(), Receiver::Cast)
                .map(|source| source.file_id)
        };
        assert_eq!(chosen("second", &sources).as_deref(), Some("second"));
        // By a later part of it, too.
        assert_eq!(chosen("second-2", &sources).as_deref(), Some("second"));
        assert_eq!(chosen("remux", &sources).as_deref(), Some("first"));
        assert_eq!(chosen("remux", &sources[..1]), None);
    }

    #[test]
    fn a_grant_is_replaced_before_it_expires() {
        const HOUR: i64 = 3_600;
        for (left, delay) in [
            // Four hours, held to the longest.
            (4 * HOUR, 12_600),
            (3 * HOUR, 10_200),
            (HOUR, 3_000),
            // Expired by this clock, and years away by it.
            (-HOUR, 300),
            (i64::MAX, 12_600),
        ] {
            assert_eq!(grant_renewal_delay_secs(left, 0), delay, "{left} left");
        }
    }
}
