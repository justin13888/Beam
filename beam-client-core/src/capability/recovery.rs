//! What to do when the bytes stop: try again quietly while there is film left
//! to play, then visibly, then stop and say why.
//!
//! One rule for every player. A platform reports what it saw -- a read that
//! failed and how much it has buffered, a network that came back -- and is told
//! what to do next. The rule holds no clock: every timestamp is the platform's
//! monotonic one, in milliseconds.

/// The waits between attempts, in milliseconds. The last one repeats.
pub const RETRY_DELAYS_MS: [u64; 4] = [1_000, 2_000, 4_000, 8_000];

/// How long the viewer is kept waiting on an empty buffer, in milliseconds,
/// before the player stops trying. A router takes about this long to restart.
pub const GIVE_UP_MS: u64 = 60_000;

/// Less film than this ahead, in milliseconds, and the picture has stopped or
/// is about to.
pub const EMPTY_BUFFER_MS: u64 = 500;

/// A stall that has lasted this long, in milliseconds, with no read having
/// failed is worth asking the server about. A server that is gone often says
/// nothing at all.
pub const ASK_SERVER_AFTER_MS: u64 = 5_000;

/// How long the server is given to answer that question, in milliseconds.
pub const ASK_SERVER_MS: u64 = 5_000;

/// Why a read of the film failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReadFailure {
    /// Nothing answered: no network, no server, or a connection that broke.
    NoAnswer,
    /// The server, or a proxy before it, answered that it cannot just now.
    ServerError,
    /// The server refused this viewer: the session ended, or access was
    /// withdrawn. Asking again asks the same question.
    Refused,
    /// The server answered that there is no such file, or not to this request.
    Missing,
}

/// What a response status that is not a success means for the film.
#[uniffi::export]
#[must_use]
pub fn read_failure_for_status(status: u16) -> ReadFailure {
    match status {
        401 | 403 => ReadFailure::Refused,
        408 | 425 | 429 => ReadFailure::ServerError,
        400..=499 => ReadFailure::Missing,
        _ => ReadFailure::ServerError,
    }
}

/// Why playback stopped for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StopCause {
    /// The server could not be reached.
    Unreachable,
    /// The server answered, with failures.
    ServerError,
    /// The server refused this viewer.
    Refused,
    /// The file is not there.
    Missing,
}

/// What a player does about a failed read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RecoveryStep {
    /// Read again from the same place.
    Retry {
        /// How long to wait first, unless the network returns sooner.
        after_ms: u64,
        /// Whether to tell the viewer: the film has run out.
        is_visible: bool,
    },
    /// Give up, and say why.
    Stop {
        /// What to say.
        cause: StopCause,
    },
}

/// The recovery of one player.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovery {
    /// Reads failed in a row.
    attempts: usize,
    /// Since when there has been nothing left to play.
    empty_since_ms: Option<u64>,
}

impl Recovery {
    /// A read failed at `now_ms` with `buffered_ms` of film left to play.
    pub fn read_failed(
        &mut self,
        now_ms: u64,
        buffered_ms: u64,
        failure: ReadFailure,
    ) -> RecoveryStep {
        let cause = match failure {
            ReadFailure::Refused | ReadFailure::Missing => {
                self.recovered();
                return RecoveryStep::Stop {
                    cause: if failure == ReadFailure::Refused {
                        StopCause::Refused
                    } else {
                        StopCause::Missing
                    },
                };
            }
            ReadFailure::NoAnswer => StopCause::Unreachable,
            ReadFailure::ServerError => StopCause::ServerError,
        };
        let is_visible = buffered_ms < EMPTY_BUFFER_MS;
        if is_visible {
            let since = *self.empty_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= GIVE_UP_MS {
                self.recovered();
                return RecoveryStep::Stop { cause };
            }
        } else {
            self.empty_since_ms = None;
        }
        let after_ms = RETRY_DELAYS_MS[self.attempts.min(RETRY_DELAYS_MS.len() - 1)];
        self.attempts += 1;
        RecoveryStep::Retry {
            after_ms,
            is_visible,
        }
    }

    /// The device has a network again. Whether a read is waiting for its next
    /// attempt, which should then be made at once.
    pub fn network_returned(&mut self) -> bool {
        let is_waiting = self.attempts > 0;
        self.attempts = 0;
        is_waiting
    }

    /// The film is being read again, or something else is playing.
    pub fn recovered(&mut self) {
        *self = Self::default();
    }
}

/// What a stall is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StallCause {
    /// The film arrives more slowly than it plays. The one a smaller version
    /// helps.
    SlowLink,
    /// The server cannot be reached.
    Outage,
    /// The film is here and the device has yet to show it.
    Decoder,
}

/// What a stall with `buffered_ms` of film ahead is waiting for.
///
/// `is_reachable` is what the device knows of its network, or the server's own
/// answer once it has been asked; unknown is taken for reachable, since a
/// device that is offline says so.
#[uniffi::export]
#[must_use]
pub fn stall_cause(buffered_ms: u64, is_reachable: Option<bool>) -> StallCause {
    // More than a player needs to go on (ExoPlayer's default is two seconds
    // and a half to start, five after a stall).
    const ENOUGH_MS: u64 = 6_000;
    if buffered_ms >= ENOUGH_MS {
        StallCause::Decoder
    } else if is_reachable == Some(false) {
        StallCause::Outage
    } else {
        StallCause::SlowLink
    }
}

/// One stall, as a report tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ReportedStall {
    /// Since playback was asked for.
    pub at_ms: u64,
    /// How long it lasted.
    pub duration_ms: u64,
    /// What it waited for.
    pub cause: StallCause,
}

/// What a viewer may copy to tell somebody how playback went.
///
/// There is no field for a title, an address or a credential, and the few that
/// hold text are cut down to what a codec's name is made of.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaybackReport {
    /// The app and its version.
    pub client: String,
    /// The container, as probed.
    pub container: Option<String>,
    /// The picture's codec.
    pub video_codec: Option<String>,
    /// The sound's codec.
    pub audio_codec: Option<String>,
    /// The picture's height.
    pub height: Option<u32>,
    /// What the version needs of a link, in bits per second.
    pub required_bps: Option<u64>,
    /// The speed last measured, in bits per second.
    pub link_bps: Option<u64>,
    /// Whether the connection is metered.
    pub is_metered: bool,
    /// From asking for playback to the first picture.
    pub first_picture_ms: Option<u64>,
    /// How far into the file playback was.
    pub position_ms: u64,
    /// Every stall.
    pub stalls: Vec<ReportedStall>,
    /// Failed reads tried again.
    pub retries: u32,
    /// Why playback stopped, where it did.
    pub stopped: Option<StopCause>,
}

/// The report as text, in English: it is for whoever runs the server.
#[uniffi::export]
#[must_use]
pub fn describe_playback_report(report: &PlaybackReport) -> String {
    let PlaybackReport {
        client,
        container,
        video_codec,
        audio_codec,
        height,
        required_bps,
        link_bps,
        is_metered,
        first_picture_ms,
        position_ms,
        stalls,
        retries,
        stopped,
    } = report;
    let name = |name: &Option<String>| name.as_deref().map_or("unknown".to_owned(), plain);
    let speed = |bps: &Option<u64>| {
        bps.map_or("unknown".to_owned(), |bps| {
            format!("{}.{} Mbit/s", bps / 1_000_000, bps % 1_000_000 / 100_000)
        })
    };
    let seconds = |ms: u64| format!("{}.{} s", ms / 1_000, ms % 1_000 / 100);
    let mut lines = vec![
        "Beam playback report".to_owned(),
        format!("App: {}", plain(client)),
        format!(
            "Version: {}, {} picture, {} sound, {}",
            name(container),
            name(video_codec),
            name(audio_codec),
            height.map_or("unknown height".to_owned(), |height| format!("{height}p")),
        ),
        format!("Needs: {}", speed(required_bps)),
        format!(
            "Link: {}{}",
            speed(link_bps),
            if *is_metered { ", metered" } else { "" }
        ),
        format!(
            "First picture: {}",
            first_picture_ms.map_or("none".to_owned(), seconds)
        ),
        format!("Position: {}", seconds(*position_ms)),
        format!("Reads tried again: {retries}"),
        format!("Stalls: {}", stalls.len()),
    ];
    lines.extend(stalls.iter().map(|stall| {
        let ReportedStall {
            at_ms,
            duration_ms,
            cause,
        } = stall;
        format!(
            "- at {} for {}: {}",
            seconds(*at_ms),
            seconds(*duration_ms),
            match cause {
                StallCause::SlowLink => "slow link",
                StallCause::Outage => "server unreachable",
                StallCause::Decoder => "slow device",
            }
        )
    }));
    if let Some(stopped) = stopped {
        lines.push(format!(
            "Stopped: {}",
            match stopped {
                StopCause::Unreachable => "server unreachable",
                StopCause::ServerError => "server errors",
                StopCause::Refused => "refused by the server",
                StopCause::Missing => "file missing",
            }
        ));
    }
    lines.join("\n")
}

/// `text` without anything an address, a path or a cookie needs, and short.
fn plain(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | ',' | '-' | '_'))
        .take(48)
        .collect();
    if kept.is_empty() {
        "unknown".to_owned()
    } else {
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn retry(after_ms: u64, is_visible: bool) -> RecoveryStep {
        RecoveryStep::Retry {
            after_ms,
            is_visible,
        }
    }

    #[test]
    fn a_failure_is_retried_unseen_while_there_is_film_left_and_seen_after() {
        let mut recovery = Recovery::default();
        for (now_ms, buffered_ms, expected) in [
            (0, 30_000, retry(1_000, false)),
            (1_000, 29_000, retry(2_000, false)),
            (3_000, 27_000, retry(4_000, false)),
            (7_000, 23_000, retry(8_000, false)),
            (15_000, 15_000, retry(8_000, false)),
            (23_000, EMPTY_BUFFER_MS, retry(8_000, false)),
            (31_000, EMPTY_BUFFER_MS - 1, retry(8_000, true)),
        ] {
            assert_eq!(
                recovery.read_failed(now_ms, buffered_ms, ReadFailure::NoAnswer),
                expected,
                "at {now_ms} ms"
            );
        }
    }

    #[test]
    fn it_stops_once_the_viewer_has_waited_long_enough_and_says_who_failed() {
        for (failure, cause) in [
            (ReadFailure::NoAnswer, StopCause::Unreachable),
            (ReadFailure::ServerError, StopCause::ServerError),
        ] {
            let mut recovery = Recovery::default();
            // However long it took to play what there was.
            recovery.read_failed(0, 90_000, failure);
            recovery.read_failed(90_000, 0, failure);
            assert!(matches!(
                recovery.read_failed(90_000 + GIVE_UP_MS - 1, 0, failure),
                RecoveryStep::Retry {
                    is_visible: true,
                    ..
                }
            ));
            assert_eq!(
                recovery.read_failed(90_000 + GIVE_UP_MS, 0, failure),
                RecoveryStep::Stop { cause }
            );
            // Pressing "try again" starts the rule over.
            assert_eq!(
                recovery.read_failed(90_000 + GIVE_UP_MS + 1, 0, failure),
                retry(1_000, true)
            );
        }
    }

    #[test]
    fn a_refusal_and_a_missing_file_stop_at_once() {
        for (failure, cause) in [
            (ReadFailure::Refused, StopCause::Refused),
            (ReadFailure::Missing, StopCause::Missing),
        ] {
            assert_eq!(
                Recovery::default().read_failed(0, 60_000, failure),
                RecoveryStep::Stop { cause }
            );
        }
    }

    #[test]
    fn a_returning_network_is_used_at_once_and_only_by_a_read_that_waits() {
        let mut recovery = Recovery::default();
        assert!(!recovery.network_returned());
        recovery.read_failed(0, 0, ReadFailure::NoAnswer);
        recovery.read_failed(1_000, 0, ReadFailure::NoAnswer);
        assert!(recovery.network_returned());
        assert_eq!(
            recovery.read_failed(1_500, 0, ReadFailure::NoAnswer),
            retry(1_000, true)
        );
        // A network that flaps must not keep the viewer waiting for ever.
        assert_eq!(
            recovery.read_failed(GIVE_UP_MS, 0, ReadFailure::NoAnswer),
            RecoveryStep::Stop {
                cause: StopCause::Unreachable
            }
        );
    }

    #[test]
    fn playing_again_forgets_the_outage() {
        let mut recovery = Recovery::default();
        recovery.read_failed(0, 0, ReadFailure::NoAnswer);
        recovery.recovered();
        assert!(!recovery.network_returned());
        assert_eq!(
            recovery.read_failed(GIVE_UP_MS, 0, ReadFailure::NoAnswer),
            retry(1_000, true)
        );
    }

    #[test]
    fn a_status_says_whether_to_ask_again() {
        for (status, expected) in [
            (401, ReadFailure::Refused),
            (403, ReadFailure::Refused),
            (404, ReadFailure::Missing),
            (409, ReadFailure::Missing),
            (416, ReadFailure::Missing),
            (408, ReadFailure::ServerError),
            (425, ReadFailure::ServerError),
            (429, ReadFailure::ServerError),
            (500, ReadFailure::ServerError),
            (503, ReadFailure::ServerError),
            (302, ReadFailure::ServerError),
        ] {
            assert_eq!(read_failure_for_status(status), expected, "{status}");
        }
    }

    #[test]
    fn only_a_link_that_is_there_and_slow_is_a_slow_link() {
        for (buffered_ms, is_reachable, expected) in [
            (0, None, StallCause::SlowLink),
            (0, Some(true), StallCause::SlowLink),
            (5_999, Some(true), StallCause::SlowLink),
            (0, Some(false), StallCause::Outage),
            (6_000, Some(true), StallCause::Decoder),
            (6_000, Some(false), StallCause::Decoder),
        ] {
            assert_eq!(
                stall_cause(buffered_ms, is_reachable),
                expected,
                "{buffered_ms} ms, {is_reachable:?}"
            );
        }
    }

    fn report() -> PlaybackReport {
        PlaybackReport {
            client: "Beam 1.2.3, Android 17".to_owned(),
            container: Some("matroska,webm".to_owned()),
            video_codec: Some("hevc".to_owned()),
            audio_codec: None,
            height: Some(2160),
            required_bps: Some(25_360_000),
            link_bps: Some(9_000_000),
            is_metered: true,
            first_picture_ms: Some(2_540),
            position_ms: 61_000,
            stalls: vec![
                ReportedStall {
                    at_ms: 10_000,
                    duration_ms: 1_200,
                    cause: StallCause::SlowLink,
                },
                ReportedStall {
                    at_ms: 30_000,
                    duration_ms: 60_000,
                    cause: StallCause::Outage,
                },
            ],
            retries: 9,
            stopped: Some(StopCause::Unreachable),
        }
    }

    #[test]
    fn the_report_says_what_happened_and_why() {
        let text = describe_playback_report(&report());
        for expected in [
            "App: Beam 1.2.3, Android 17",
            "Version: matroska,webm, hevc picture, unknown sound, 2160p",
            "Needs: 25.3 Mbit/s",
            "Link: 9.0 Mbit/s, metered",
            "First picture: 2.5 s",
            "Reads tried again: 9",
            "- at 10.0 s for 1.2 s: slow link",
            "- at 30.0 s for 60.0 s: server unreachable",
            "Stopped: server unreachable",
        ] {
            assert!(
                text.lines().any(|line| line == expected),
                "{expected} in\n{text}"
            );
        }
    }

    /// Whatever a client puts in the fields that hold text.
    #[test]
    fn the_report_cannot_carry_an_address_or_a_cookie() {
        let address = "https://films.example.test/v1/files/9f1?grant=abc";
        let cookie = "__Host-beam_session=c2VjcmV0; Path=/";
        let mut report = report();
        report.client = address.to_owned();
        report.container = Some(cookie.to_owned());
        report.video_codec = Some(address.to_owned());
        report.audio_codec = Some(cookie.to_owned());
        let text = describe_playback_report(&report);
        assert!(!text.contains('/') || text.matches('/').count() == text.matches("Mbit/s").count());
        assert!(
            !text.contains("://") && !text.contains('=') && !text.contains(';'),
            "{text}"
        );
    }
}
