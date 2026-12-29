//! How much of a film to hold ahead of the viewer.
//!
//! In seconds, for what the wait is about; and in bytes, because a minute of a
//! 4K remux is hundreds of megabytes and a player that runs out of memory plays
//! nothing. What the long-distance bench said of them is in `docs/testing.md`,
//! "Player buffers".

/// How far ahead to read, in milliseconds: how long the picture goes on after
/// the connection drops.
pub const AHEAD_MS: u64 = 60_000;

/// How far ahead to read on a connection somebody pays for by the byte. What a
/// viewer who stops has bought and not seen.
pub const METERED_AHEAD_MS: u64 = 20_000;

/// The most to hold, in bytes, whatever the device has.
pub const MOST_BYTES: u64 = 128 * 1024 * 1024;

/// The least to hold, in bytes: a player needs the end of one read while it
/// waits for the next.
pub const LEAST_BYTES: u64 = 16 * 1024 * 1024;

/// How far ahead a player reads: as long as neither figure is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct BufferGoal {
    /// Film ahead of the viewer, in milliseconds.
    pub ahead_ms: u64,
    /// Bytes held.
    pub ahead_bytes: u64,
}

/// How far ahead to read a file that averages `average_bps`, on a device that
/// lets the app have `memory_bytes`.
///
/// The seconds come down with the bytes, so a player that counts only one of
/// them is held by both. A file of unknown rate is held by the bytes alone.
#[uniffi::export]
#[must_use]
pub fn buffer_goal(average_bps: Option<u64>, memory_bytes: u64, is_metered: bool) -> BufferGoal {
    let ahead_bytes = (memory_bytes / 4).clamp(LEAST_BYTES, MOST_BYTES);
    let wanted_ms = if is_metered {
        METERED_AHEAD_MS
    } else {
        AHEAD_MS
    };
    let fits_ms = average_bps
        .filter(|bps| *bps > 0)
        .map_or(u64::MAX, |bps| ahead_bytes * 8_000 / bps);
    BufferGoal {
        ahead_ms: wanted_ms.min(fits_ms),
        ahead_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn the_buffer_is_held_by_time_memory_and_what_the_connection_costs() {
        for (bps, memory, is_metered, ahead_ms, ahead_bytes) in [
            // A film that fits is held by time alone.
            (Some(8_000_000), 512 * MIB, false, 60_000, 128 * MIB),
            (Some(8_000_000), 512 * MIB, true, 20_000, 128 * MIB),
            // A 4K remux is not: 128 MiB of it is thirteen seconds.
            (Some(80_000_000), 4_096 * MIB, false, 13_421, 128 * MIB),
            (Some(80_000_000), 4_096 * MIB, true, 13_421, 128 * MIB),
            // A small device holds a quarter of what it may use, and never too
            // little to play from.
            (Some(8_000_000), 192 * MIB, false, 50_331, 48 * MIB),
            (Some(8_000_000), MIB, false, 16_777, 16 * MIB),
            (None, 512 * MIB, false, 60_000, 128 * MIB),
            (Some(0), 512 * MIB, false, 60_000, 128 * MIB),
        ] {
            assert_eq!(
                buffer_goal(bps, memory, is_metered),
                BufferGoal {
                    ahead_ms,
                    ahead_bytes
                },
                "{bps:?} bit/s, {memory} bytes, metered: {is_metered}"
            );
        }
    }
}
