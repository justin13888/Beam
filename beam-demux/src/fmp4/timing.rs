//! Giving samples the decode times and durations Matroska leaves out.
//!
//! Matroska stores samples in decode order and states only when each is shown.
//! MP4 needs both times, and how long each sample lasts. Everything here works
//! in [`TIMESCALE`] ticks.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// Ticks per second of every track written. A Matroska timestamp is a whole
/// number of milliseconds in practice, which this divides exactly, and a 32-bit
/// duration still holds thirteen hours.
pub(super) const TIMESCALE: u32 = 90_000;

/// How many frames a decoder may hold back to show in another order. H.264 and
/// HEVC both allow at most sixteen.
const MAX_REORDER_FRAMES: usize = 16;

/// A sample before it is placed on the decode timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sample {
    pub(super) data: Vec<u8>,
    pub(super) presented_at: u64,
    pub(super) is_keyframe: bool,
}

/// A sample with everything a fragment states about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TimedSample {
    pub(super) sample: Sample,
    pub(super) decoded_at: u64,
    pub(super) duration: u32,
}

/// Orders one track's samples on the decode timeline.
#[derive(Debug)]
pub(super) struct DecodeTimeline {
    order: Order,
    /// The last sample given a decode time, still waiting for the next one's to
    /// learn how long it lasts.
    undated: Option<(Sample, u64)>,
    last_duration: u32,
    dated: VecDeque<TimedSample>,
}

#[derive(Debug)]
enum Order {
    /// Video: shown in an order other than the one it is decoded in.
    Reordered {
        waiting: VecDeque<Sample>,
        times: BinaryHeap<Reverse<u64>>,
    },
    /// Audio: decoded as it is played, but several frames may share one
    /// timestamp, because Matroska packs them into one block and times only
    /// the first.
    Laced(Vec<Sample>),
}

impl DecodeTimeline {
    pub(super) fn reordered() -> Self {
        Self::new(Order::Reordered {
            waiting: VecDeque::new(),
            times: BinaryHeap::new(),
        })
    }

    pub(super) fn laced() -> Self {
        Self::new(Order::Laced(Vec::new()))
    }

    fn new(order: Order) -> Self {
        Self {
            order,
            undated: None,
            last_duration: 0,
            dated: VecDeque::new(),
        }
    }

    /// Add the next sample in decode order.
    ///
    /// The nth sample to be decoded gets the nth smallest presentation time.
    /// That is never decreasing, needs no guess at the frame rate, and is the
    /// sample's own presentation time wherever nothing is reordered. Only the
    /// next [`MAX_REORDER_FRAMES`] samples can hold a smaller one, so no more
    /// are waited for, however far apart the keyframes are.
    pub(super) fn push(&mut self, sample: Sample) {
        match &mut self.order {
            Order::Reordered { waiting, times } => {
                times.push(Reverse(sample.presented_at));
                waiting.push_back(sample);
                if times.len() > MAX_REORDER_FRAMES {
                    self.date_next();
                }
            }
            Order::Laced(lace) => {
                let next = sample.presented_at;
                match lace.first() {
                    Some(first) if next > first.presented_at => {
                        let lace = std::mem::replace(lace, vec![sample]);
                        self.date_lace(lace, next);
                    }
                    _ => lace.push(sample),
                }
            }
        }
    }

    /// Give every sample its time: nothing more is coming, at least not soon.
    /// The last one lasts until `until` where that is given, and as long as the
    /// one before it where not.
    pub(super) fn flush(&mut self, until: Option<u64>) {
        match &mut self.order {
            Order::Reordered { waiting, .. } => {
                for _ in 0..waiting.len() {
                    self.date_next();
                }
            }
            Order::Laced(lace) => {
                let lace = std::mem::take(lace);
                if let Some(first) = lace.first() {
                    let each = u64::from(self.last_duration);
                    let end = first.presented_at + each * lace.len() as u64;
                    self.date_lace(lace, end);
                }
            }
        }
        if let Some((sample, decoded_at)) = self.undated.take() {
            let duration = until.map_or(self.last_duration, |until| {
                saturate(until.saturating_sub(decoded_at))
            });
            self.dated.push_back(TimedSample {
                sample,
                decoded_at,
                duration,
            });
        }
    }

    /// The next sample whose times are settled.
    pub(super) fn pop(&mut self) -> Option<TimedSample> {
        self.dated.pop_front()
    }

    /// Give the oldest waiting video sample the smallest waiting time.
    fn date_next(&mut self) {
        let Order::Reordered { waiting, times } = &mut self.order else {
            return;
        };
        if let (Some(sample), Some(Reverse(time))) = (waiting.pop_front(), times.pop()) {
            self.date(sample, time);
        }
    }

    /// Spread the samples of one block evenly up to `end`.
    fn date_lace(&mut self, lace: Vec<Sample>, end: u64) {
        let count = lace.len() as u64;
        for (index, mut sample) in lace.into_iter().enumerate() {
            let start = sample.presented_at;
            sample.presented_at += end.saturating_sub(start) * index as u64 / count;
            let time = sample.presented_at;
            self.date(sample, time);
        }
    }

    fn date(&mut self, sample: Sample, time: u64) {
        let mut time = time;
        if let Some((previous, decoded_at)) = self.undated.take() {
            // Decode times must increase, and a file may repeat a timestamp.
            time = time.max(decoded_at + 1);
            self.last_duration = saturate(time - decoded_at);
            self.dated.push_back(TimedSample {
                sample: previous,
                decoded_at,
                duration: self.last_duration,
            });
        }
        self.undated = Some((sample, time));
    }
}

fn saturate(ticks: u64) -> u32 {
    u32::try_from(ticks).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sample(presented_at: u64) -> Sample {
        Sample {
            data: Vec::new(),
            presented_at,
            is_keyframe: false,
        }
    }

    fn drain(timeline: &mut DecodeTimeline) -> Vec<(u64, u64, u32)> {
        std::iter::from_fn(|| timeline.pop())
            .map(|timed| (timed.sample.presented_at, timed.decoded_at, timed.duration))
            .collect()
    }

    #[test]
    fn reordered_frames_keep_their_times_and_decode_in_order() {
        let mut timeline = DecodeTimeline::reordered();
        // I P B B P, a frame every ten ticks.
        for time in [0, 30, 10, 20, 40] {
            timeline.push(sample(time));
        }
        timeline.flush(None);

        assert_eq!(
            drain(&mut timeline),
            [
                (0, 0, 10),
                (30, 10, 10),
                (10, 20, 10),
                (20, 30, 10),
                (40, 40, 10),
            ]
        );
    }

    /// A file with one keyframe at its start must not be held in memory until
    /// its end.
    #[test]
    fn a_frame_waits_for_no_more_than_a_decoder_may_reorder() {
        let mut timeline = DecodeTimeline::reordered();
        for index in 0..100 {
            timeline.push(sample(index * 10));
        }

        // The last sixteen wait for their time, and one more for its duration.
        assert_eq!(drain(&mut timeline).len(), 100 - MAX_REORDER_FRAMES - 1);
    }

    #[test]
    fn frames_packed_into_one_block_are_spread_over_it() {
        let mut timeline = DecodeTimeline::laced();
        for time in [0, 0, 0, 0, 100, 100, 100, 100] {
            timeline.push(sample(time));
        }
        timeline.flush(None);

        let starts: Vec<u64> = drain(&mut timeline).iter().map(|&(at, ..)| at).collect();
        assert_eq!(starts, [0, 25, 50, 75, 100, 125, 150, 175]);
    }

    #[test]
    fn a_flushed_track_can_be_made_to_last_until_a_given_time() {
        let mut timeline = DecodeTimeline::laced();
        timeline.push(sample(0));
        timeline.push(sample(10));
        timeline.flush(Some(1_000));

        assert_eq!(drain(&mut timeline), [(0, 0, 10), (10, 10, 990)]);
    }

    proptest! {
        /// Whatever a file states, decode times increase and each sample ends
        /// where the next begins, so a player never sees a gap that is not
        /// there.
        #[test]
        fn decode_times_always_increase_without_gaps(
            times in proptest::collection::vec(0_u64..1_000_000, 1..200),
            is_video in any::<bool>(),
        ) {
            let mut timeline = if is_video {
                DecodeTimeline::reordered()
            } else {
                DecodeTimeline::laced()
            };
            for &time in &times {
                timeline.push(sample(time));
            }
            timeline.flush(None);

            let dated = drain(&mut timeline);
            prop_assert_eq!(dated.len(), times.len());
            for pair in dated.windows(2) {
                prop_assert!(pair[0].1 < pair[1].1);
                prop_assert_eq!(pair[0].1 + u64::from(pair[0].2), pair[1].1);
            }
        }
    }
}
