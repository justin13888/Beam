//! How fast the link to a server is, and what that says about a version.
//!
//! Beam makes no smaller copies ([ADR-0014]), so on a slow link the only good
//! start is on a file that fits it. The link is measured by timing random
//! bytes the server sends for the purpose (`GET /v1/link-probe`), before the
//! first play and not during it, and the result is remembered for a while.
//! What it does to the choice is [`super::select_source`]'s.
//!
//! [ADR-0014]: ../../../docs/architecture/decisions/ADR-0014-adaptive-streaming-rejected.md

use std::collections::HashMap;
use std::sync::Mutex;

/// How many bytes a measurement asks for, one request after another until one
/// has taken [`ENOUGH_MS`]. Just under 4 MiB, if it takes them all.
///
/// Asking for that at once would cost a slow link all of it: a proxy has sent
/// most of an answer on before the client can call it off, and the film's first
/// bytes wait behind it.
pub const PROBE_STEPS: [u32; 3] = [256 * 1024, 1024 * 1024, 2560 * 1024];

/// How long an answer has to have been arriving, in milliseconds, for its speed
/// to be the link's.
const ENOUGH_MS: u64 = 400;

/// When a measurement stops, in milliseconds, whatever has arrived by then. It
/// holds up the first play, so it is short; a slow link has shown its speed
/// long before.
pub const PROBE_MS: u64 = 2_500;

/// The least that has to arrive for a speed to be read from it.
const LEAST_BYTES: u64 = 16 * 1024;

/// How long a measured speed is believed before a first play, in seconds. The
/// link can be measured again then, so it is short: a train journey should not
/// begin at the station's speed.
pub const REMEMBERED_SECS: i64 = 600;

/// How long it is believed while films play, in seconds. Nothing is measured
/// then, as that would take from the film, so the next episode goes by the last
/// speed its network showed. An evening of episodes fits, and yesterday's
/// speed does not.
pub const REMEMBERED_PLAYING_SECS: i64 = 12 * 60 * 60;

/// What a version needs of a link, for each four bits a second it averages.
///
/// A film's scenes differ, and a link that only just carries the average falls
/// behind in every busy one.
const NEEDED_PER_FOUR: u64 = 5;

/// The speed, in bits per second, a link needs to play a file without waiting:
/// its average rate and a quarter more.
///
/// The average is the whole file's, sound included. `bit_rate`, which describes
/// the picture alone, stands in where the length is unknown. `None` where
/// neither says.
#[must_use]
pub fn required_bps(
    size_bytes: u64,
    duration_secs: Option<f64>,
    bit_rate: Option<u64>,
) -> Option<u64> {
    let average = duration_secs
        .filter(|secs| *secs >= 1.0 && size_bytes > 0)
        .map(|secs| u128::from(size_bytes) * 8_000 / (secs * 1_000.0) as u128)
        .and_then(|average| u64::try_from(average).ok())
        .or(bit_rate)
        .filter(|average| *average > 0)?;
    Some(average.saturating_mul(NEEDED_PER_FOUR) / 4)
}

/// What a client timed of a probe's answer: how much had arrived, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    /// The monotonic clock, in milliseconds.
    pub at_ms: u64,
    /// Everything that had arrived by then.
    pub bytes: u64,
}

/// Whether an answer that arrived like this took long enough to go by.
#[must_use]
pub fn is_timed(arrivals: &[Arrival]) -> bool {
    match (arrivals.first(), arrivals.last()) {
        (Some(first), Some(last)) => last.at_ms.saturating_sub(first.at_ms) >= ENOUGH_MS,
        _ => false,
    }
}

/// The speed `arrivals` show, in bits per second.
///
/// Read from the second half of the time alone: the first is TCP finding out
/// how fast it may go. `None` where too little arrived to say.
#[must_use]
pub fn measured_bps(arrivals: &[Arrival]) -> Option<u64> {
    let (first, last) = (arrivals.first()?, arrivals.last()?);
    if last.bytes.saturating_sub(first.bytes) < LEAST_BYTES {
        return None;
    }
    let half = first.at_ms + last.at_ms.saturating_sub(first.at_ms) / 2;
    // The last arrival at or before the half, so that bytes that came in one
    // lump across it are counted with the time they took.
    let from = arrivals
        .iter()
        .rev()
        .find(|arrival| arrival.at_ms <= half && arrival.at_ms < last.at_ms)
        .unwrap_or(first);
    let took_ms = last.at_ms.saturating_sub(from.at_ms).max(1);
    Some(last.bytes.saturating_sub(from.bytes).saturating_mul(8_000) / took_ms)
}

/// The speeds measured lately, by server and network.
#[derive(Debug, Default)]
pub struct LinkSpeeds {
    /// By server id and the platform's name for the network: the speed, and
    /// when it was measured in Unix seconds.
    by_link: Mutex<HashMap<(String, String), (u64, i64)>>,
}

impl LinkSpeeds {
    /// The speed of the link from `network` to `server_id`, if it was measured
    /// within `believed_secs`: [`REMEMBERED_SECS`] or
    /// [`REMEMBERED_PLAYING_SECS`].
    #[must_use]
    pub fn find(
        &self,
        server_id: &str,
        network: &str,
        now_unix: i64,
        believed_secs: i64,
    ) -> Option<u64> {
        let by_link = self.by_link.lock().expect("link speeds lock");
        by_link
            .get(&(server_id.to_owned(), network.to_owned()))
            .filter(|(_, at)| (0..believed_secs).contains(&(now_unix - at)))
            .map(|(bps, _)| *bps)
    }

    /// Remember a measurement, and forget those too old to be believed.
    pub fn remember(&self, server_id: &str, network: &str, bps: u64, now_unix: i64) {
        let mut by_link = self.by_link.lock().expect("link speeds lock");
        by_link.retain(|_, (_, at)| (0..REMEMBERED_PLAYING_SECS).contains(&(now_unix - *at)));
        by_link.insert((server_id.to_owned(), network.to_owned()), (bps, now_unix));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrivals(of: &[(u64, u64)]) -> Vec<Arrival> {
        of.iter()
            .map(|(at_ms, bytes)| Arrival {
                at_ms: *at_ms,
                bytes: *bytes,
            })
            .collect()
    }

    #[test]
    fn a_version_needs_a_quarter_more_than_the_whole_file_averages() {
        for (size, duration, bit_rate, expected) in [
            // 8 Mbit/s over 1000 s, whatever the picture alone is said to be.
            (
                1_000_000_000,
                Some(1_000.0),
                Some(7_000_000),
                Some(10_000_000),
            ),
            (1_000_000_000, None, Some(8_000_000), Some(10_000_000)),
            (1_000_000_000, Some(0.0), Some(8_000_000), Some(10_000_000)),
            (1_000_000_000, Some(f64::NAN), Some(4), Some(5)),
            (0, Some(1_000.0), Some(8_000_000), Some(10_000_000)),
            (1_000_000_000, None, None, None),
            (1_000_000_000, None, Some(0), None),
        ] {
            assert_eq!(
                required_bps(size, duration, bit_rate),
                expected,
                "{size} bytes, {duration:?} s, {bit_rate:?} bit/s"
            );
        }
    }

    #[test]
    fn the_speed_is_the_second_halfs_and_not_the_slow_starts() {
        // A quarter of the speed for the first half second.
        let slow_start = arrivals(&[
            (100, 1_000),
            (600, 126_000),
            (1_100, 626_000),
            (1_600, 1_126_000),
        ]);
        assert_eq!(measured_bps(&slow_start), Some(8_000_000));
    }

    #[test]
    fn a_lump_across_the_half_counts_with_the_time_it_took() {
        let lumps = arrivals(&[(0, 0), (400, 100_000), (1_000, 700_000)]);
        assert_eq!(measured_bps(&lumps), Some(8_000_000));
    }

    #[test]
    fn too_little_to_time_is_no_speed() {
        for few in [
            &[][..],
            &[(100, 4_000_000)],
            &[(100, 1_000), (2_500, 10_000)],
        ] {
            assert_eq!(measured_bps(&arrivals(few)), None, "{few:?}");
        }
    }

    /// Everything can arrive within one reading of the clock at home.
    #[test]
    fn a_link_too_fast_to_time_is_fast_and_not_an_error() {
        let at_once = arrivals(&[(100, 0), (100, 4_194_304)]);
        assert!(measured_bps(&at_once).is_some_and(|bps| bps > 1_000_000_000));
    }

    #[test]
    fn a_speed_is_remembered_for_its_server_and_network_and_for_a_while() {
        let speeds = LinkSpeeds::default();
        speeds.remember("home", "wifi", 5_000_000, 1_000);
        for believed in [REMEMBERED_SECS, REMEMBERED_PLAYING_SECS] {
            let find = |server, network, now| speeds.find(server, network, now, believed);
            assert_eq!(find("home", "wifi", 1_000), Some(5_000_000));
            assert_eq!(find("home", "wifi", 1_000 + believed - 1), Some(5_000_000));
            assert_eq!(find("home", "wifi", 1_000 + believed), None);
            assert_eq!(find("home", "mobile", 1_000), None);
            assert_eq!(find("cabin", "wifi", 1_000), None);
            // A clock set back must not make a speed last for ever.
            assert_eq!(find("home", "wifi", 999), None);
        }

        let playing = |server, now| speeds.find(server, "wifi", now, REMEMBERED_PLAYING_SECS);
        speeds.remember("home", "wifi", 9_000_000, 1_010);
        assert_eq!(playing("home", 1_010), Some(9_000_000));
        speeds.remember("cabin", "wifi", 1, 1_010 + REMEMBERED_SECS);
        assert_eq!(playing("home", 1_010 + REMEMBERED_SECS), Some(9_000_000));
        speeds.remember("cabin", "wifi", 1, 1_010 + REMEMBERED_PLAYING_SECS);
        assert_eq!(
            speeds.by_link.lock().unwrap().len(),
            1,
            "old ones are let go"
        );
    }
}
