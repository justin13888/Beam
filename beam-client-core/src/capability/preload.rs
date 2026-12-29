//! When to get the next episode ready.
//!
//! On a distant link its title, its versions and its first bytes are each a
//! wait of their own. So near the end of an episode the next one's version is
//! chosen, and once the current one is all here, a little of it is read.
//! Nothing is reported for an episode made ready: it was not played.

/// How long before the end the next episode's version is chosen, in
/// milliseconds: the credits, of most.
pub const CHOOSE_BEFORE_END_MS: u64 = 120_000;

/// How much of the next episode is read: its header and first seconds.
pub const OPENING_BYTES: u64 = 4 * 1024 * 1024;

/// An episode buffered to within this of its end is all here, in milliseconds:
/// a file's stated length and its last sample seldom agree exactly.
const END_MARGIN_MS: u64 = 1_000;

/// [`OPENING_BYTES`], for a platform.
#[uniffi::export]
#[must_use]
pub fn preload_opening_bytes() -> u64 {
    OPENING_BYTES
}

/// What the player knows as an episode plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PreloadFacts {
    /// Where the viewer is, in milliseconds.
    pub position_ms: u64,
    /// How long the episode is.
    pub duration_ms: u64,
    /// How far it is buffered, from its beginning.
    pub buffered_to_ms: u64,
    /// Whether another episode follows and plays by itself. False once the
    /// viewer dismissed the offer.
    pub autoplays_next: bool,
    /// Whether the connection is metered.
    pub is_metered: bool,
    /// Whether the current episode has stalled or is recovering.
    pub is_struggling: bool,
}

/// How ready the next episode should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, uniffi::Enum)]
pub enum PreloadStep {
    /// Not at all: drop what was begun.
    Nothing,
    /// Know its versions, and which of them to play.
    ChooseVersion,
    /// Have its first bytes too.
    ReadOpening,
}

/// How ready the next episode should be just now.
#[uniffi::export]
#[must_use]
pub fn preload_step(facts: PreloadFacts) -> PreloadStep {
    let PreloadFacts {
        position_ms,
        duration_ms,
        buffered_to_ms,
        autoplays_next,
        is_metered,
        is_struggling,
    } = facts;
    if duration_ms == 0 || !autoplays_next || is_metered || is_struggling {
        return PreloadStep::Nothing;
    }
    if duration_ms.saturating_sub(position_ms) > CHOOSE_BEFORE_END_MS {
        return PreloadStep::Nothing;
    }
    if buffered_to_ms.saturating_add(END_MARGIN_MS) >= duration_ms {
        PreloadStep::ReadOpening
    } else {
        PreloadStep::ChooseVersion
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twenty minutes, a minute from its end and all here.
    const ENDING: PreloadFacts = PreloadFacts {
        position_ms: 1_140_000,
        duration_ms: 1_200_000,
        buffered_to_ms: 1_200_000,
        autoplays_next: true,
        is_metered: false,
        is_struggling: false,
    };

    #[test]
    fn the_next_episode_is_chosen_near_the_end_and_read_once_this_one_is_here() {
        for (position_ms, buffered_to_ms, expected) in [
            (0, 60_000, PreloadStep::Nothing),
            (1_079_999, 1_139_999, PreloadStep::Nothing),
            (1_080_000, 1_140_000, PreloadStep::ChooseVersion),
            (1_080_000, 1_198_999, PreloadStep::ChooseVersion),
            (1_080_000, 1_199_000, PreloadStep::ReadOpening),
            (1_200_000, 1_200_000, PreloadStep::ReadOpening),
            // Seeking back drops it.
            (600_000, 1_200_000, PreloadStep::Nothing),
        ] {
            let facts = PreloadFacts {
                position_ms,
                buffered_to_ms,
                ..ENDING
            };
            assert_eq!(preload_step(facts), expected, "{facts:?}");
        }
    }

    #[test]
    fn a_short_episode_is_near_its_end_from_the_start() {
        let facts = PreloadFacts {
            position_ms: 0,
            duration_ms: 90_000,
            buffered_to_ms: 30_000,
            ..ENDING
        };
        assert_eq!(preload_step(facts), PreloadStep::ChooseVersion);
    }

    #[test]
    fn nothing_is_read_where_it_is_unwanted_costs_money_or_takes_from_this_one() {
        for facts in [
            PreloadFacts {
                autoplays_next: false,
                ..ENDING
            },
            PreloadFacts {
                is_metered: true,
                ..ENDING
            },
            PreloadFacts {
                is_struggling: true,
                ..ENDING
            },
            PreloadFacts {
                duration_ms: 0,
                ..ENDING
            },
        ] {
            assert_eq!(preload_step(facts), PreloadStep::Nothing, "{facts:?}");
        }
    }
}
