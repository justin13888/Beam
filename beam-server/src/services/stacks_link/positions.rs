//! Resume positions as the peer protocol tells them (issue #727): into the
//! whole title and with its length, by which the other server knows whether it
//! has the same cut. Beam keeps one in a file, which for a movie in parts is
//! one part.

use std::sync::Arc;

use beam_domain::models::watch_state::WatchTarget;
use beam_domain::models::watch_sync::WatchPosition;
use beam_domain::repositories::WatchStateRepository;
use sea_orm::DbErr;
use stacks_link::wire::LinkPosition;
use uuid::Uuid;

use crate::services::sources::{PlayableFile, SourceCatalog};

/// Tells positions in files apart from positions in titles.
#[derive(Debug)]
pub(super) struct Positions {
    sources: Arc<SourceCatalog>,
    watch: Arc<dyn WatchStateRepository>,
}

/// One file of a cut, and its length when it is known.
#[derive(Clone, Copy, Debug)]
struct Part {
    file_id: Uuid,
    length_ms: Option<u64>,
}

impl From<PlayableFile> for Part {
    fn from(file: PlayableFile) -> Self {
        let length = file
            .duration_secs
            .map(|secs| (secs * 1000.0).round() as u64);
        Self {
            file_id: file.file_id,
            length_ms: length.filter(|ms| *ms > 0),
        }
    }
}

/// The length of a cut, if that of each of its parts is known.
fn length(cut: &[Part]) -> Option<u64> {
    cut.iter().map(|part| part.length_ms).sum()
}

fn is_of(cut: &[Part], file: Option<Uuid>) -> bool {
    cut.iter().any(|part| Some(part.file_id) == file)
}

/// Whether two lengths are of one cut: they differ by no more than 5% of the
/// longer.
fn is_same_cut(a: u64, b: u64) -> bool {
    u128::from(a.abs_diff(b)) * 20 <= u128::from(a.max(b))
}

/// The file and the place in it that `theirs` is, or `None` when it is from a
/// cut that is not among `cuts`. Of several it may be from, it is the one the
/// viewer played last, or else the one closest in length.
fn place(cuts: &[Vec<Part>], last: Option<Uuid>, theirs: LinkPosition) -> Option<WatchPosition> {
    let LinkPosition {
        position_ms,
        duration_ms,
    } = theirs;
    let known = cuts.iter().filter_map(|cut| Some((cut, length(cut)?)));
    let Some((cut, length)) = known
        .clone()
        .filter(|(_, length)| duration_ms.is_none_or(|theirs| is_same_cut(theirs, *length)))
        .min_by_key(|(cut, length)| {
            let distance = duration_ms.map_or(0, |theirs| theirs.abs_diff(*length));
            (!is_of(cut, last), distance)
        })
    else {
        // With no length to hold it to, it is taken as it is, except that it
        // cannot be found in parts.
        let is_comparable = known.count() > 0 || cuts.iter().any(|cut| cut.len() > 1);
        return (!is_comparable).then_some(WatchPosition {
            file_id: None,
            position_ms,
            duration_ms: duration_ms.filter(|ms| *ms > 0),
        });
    };
    let mut left = position_ms.min(length);
    for part in cut {
        let length = part.length_ms?;
        // The end of a part is not the start of the next, which would be no
        // position at all.
        if left <= length {
            return Some(WatchPosition {
                file_id: Some(part.file_id),
                position_ms: left,
                duration_ms: Some(length),
            });
        }
        left -= length;
    }
    None
}

/// `ours` as a position in the title, or `None` when that is not known: it is
/// in a part, and the length of one is missing.
fn whole(cuts: &[Vec<Part>], ours: WatchPosition) -> Option<LinkPosition> {
    let WatchPosition {
        file_id,
        position_ms,
        duration_ms,
    } = ours;
    let cut = cuts.iter().find(|cut| is_of(cut, file_id));
    let Some(cut) = cut.filter(|cut| cut.len() > 1) else {
        let of_file = cut.and_then(|cut| length(cut));
        return Some(LinkPosition {
            position_ms,
            duration_ms: duration_ms.or(of_file),
        });
    };
    let before = cut.iter().take_while(|part| Some(part.file_id) != file_id);
    let before: Option<u64> = before.map(|part| part.length_ms).sum();
    Some(LinkPosition {
        position_ms: before? + position_ms,
        duration_ms: Some(length(cut)?),
    })
}

impl Positions {
    pub(super) fn new(sources: Arc<SourceCatalog>, watch: Arc<dyn WatchStateRepository>) -> Self {
        Self { sources, watch }
    }

    async fn cuts(&self, target: WatchTarget) -> Result<Vec<Vec<Part>>, DbErr> {
        let cuts = self.sources.cuts(target).await?;
        let parts = |cut: Vec<PlayableFile>| cut.into_iter().map(Part::from).collect();
        Ok(cuts.into_iter().map(parts).collect())
    }

    /// Where `user_id` is to resume `target` when they stopped at `theirs`
    /// elsewhere. `None` when that was in a cut this server does not have.
    pub(super) async fn place(
        &self,
        user_id: Uuid,
        target: WatchTarget,
        theirs: LinkPosition,
    ) -> Result<Option<WatchPosition>, DbErr> {
        let row = self.watch.find(user_id, target).await?;
        let last = row.and_then(|row| row.last_file_id);
        Ok(place(&self.cuts(target).await?, last, theirs))
    }

    /// What to tell Stacks of `ours`, or `None` when it cannot be told.
    pub(super) async fn whole(
        &self,
        target: WatchTarget,
        ours: WatchPosition,
    ) -> Result<Option<LinkPosition>, DbErr> {
        Ok(whole(&self.cuts(target).await?, ours))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(parts: &[(u128, u64)]) -> Vec<Part> {
        let part = |&(id, length_ms): &(u128, u64)| Part {
            file_id: Uuid::from_u128(id),
            length_ms: (length_ms > 0).then_some(length_ms),
        };
        parts.iter().map(part).collect()
    }

    fn theirs(position_ms: u64, duration_ms: Option<u64>) -> LinkPosition {
        LinkPosition {
            position_ms,
            duration_ms,
        }
    }

    /// The file and the position of what [`place`] answers.
    fn placed(
        cuts: &[Vec<Part>],
        last: Option<u128>,
        position_ms: u64,
        duration_ms: Option<u64>,
    ) -> Option<(Option<u128>, u64)> {
        let last = last.map(Uuid::from_u128);
        let placed = place(cuts, last, theirs(position_ms, duration_ms))?;
        Some((placed.file_id.map(|id| id.as_u128()), placed.position_ms))
    }

    #[test]
    fn a_position_is_taken_from_a_cut_within_five_percent() {
        let cuts = [cut(&[(1, 1000)])];
        for (length, is_taken) in [
            (949, false),
            (950, true),
            (1000, true),
            (1052, true),
            (1053, false),
            (0, false),
        ] {
            let expected = is_taken.then_some((Some(1), 400));
            assert_eq!(placed(&cuts, None, 400, Some(length)), expected, "{length}");
        }
        assert_eq!(placed(&cuts, None, 400, None), Some((Some(1), 400)));
        assert_eq!(
            placed(&cuts, None, 1040, Some(1050)),
            Some((Some(1), 1000)),
            "no further than the end"
        );
    }

    #[test]
    fn of_the_cuts_that_fit_the_last_played_comes_first_and_then_the_closest() {
        let cuts = [cut(&[(1, 1030)]), cut(&[(2, 1000)]), cut(&[(3, 2000)])];
        let file = |last, length| placed(&cuts, last, 400, Some(length)).unwrap().0;
        assert_eq!(file(None, 1001), Some(2));
        assert_eq!(file(Some(1), 1001), Some(1));
        assert_eq!(file(Some(3), 1001), Some(2), "another cut");
        assert_eq!(file(Some(1), 1999), Some(3));
    }

    #[test]
    fn without_a_length_to_compare_a_position_is_taken_as_it_is() {
        for cuts in [vec![], vec![cut(&[(1, 0)])]] {
            assert_eq!(placed(&cuts, None, 400, Some(1000)), Some((None, 400)));
        }
        let in_parts = [cut(&[(1, 500), (2, 0)])];
        assert_eq!(placed(&in_parts, None, 400, Some(1000)), None);
    }

    #[test]
    fn a_position_in_parts_is_told_as_one_in_the_title_and_found_again() {
        let cuts = [cut(&[(9, 3000)]), cut(&[(1, 500), (2, 400), (3, 100)])];
        for (file, position_ms, in_title) in [
            (1, 20, 20),
            (1, 500, 500),
            (2, 1, 501),
            (2, 400, 900),
            (3, 100, 1000),
        ] {
            let ours = WatchPosition {
                file_id: Some(Uuid::from_u128(file)),
                position_ms,
                duration_ms: None,
            };
            let told = whole(&cuts, ours).unwrap();
            assert_eq!(told, theirs(in_title, Some(1000)));
            let back = placed(&cuts, None, told.position_ms, told.duration_ms);
            assert_eq!(back, Some((Some(file), position_ms)));
        }
    }

    #[test]
    fn a_position_is_told_with_the_length_it_was_measured_against() {
        let ours = |file: u128, duration_ms| WatchPosition {
            file_id: Some(Uuid::from_u128(file)),
            position_ms: 20,
            duration_ms,
        };
        let cuts = [cut(&[(1, 500)]), cut(&[(2, 500), (3, 0)])];
        for (ours, expected) in [
            (ours(1, Some(510)), Some(theirs(20, Some(510)))),
            (ours(1, None), Some(theirs(20, Some(500)))),
            // The file is gone.
            (ours(8, Some(510)), Some(theirs(20, Some(510)))),
            (ours(8, None), Some(theirs(20, None))),
            // A part, and the title's length is not known.
            (ours(2, Some(500)), None),
        ] {
            assert_eq!(whole(&cuts, ours), expected);
        }
    }
}
