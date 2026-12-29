//! What a file carries besides its tracks: chapters, spans worth skipping and
//! scrub-preview sheets, and the rules for showing them.
//!
//! Every time here is on the file's own timeline, in milliseconds. A
//! multi-part movie has one of each per part, as its server sends them.

use crate::api::types as wire;
use crate::error::BeamError;
use crate::servers::ServerRecord;
use std::sync::{Arc, Mutex};

/// One chapter of a file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Chapter {
    /// Where it starts.
    pub start_ms: i64,
    /// Where it ends.
    pub end_ms: i64,
    /// Its own title, where the file names one.
    pub title: Option<String>,
}

/// What a [`PlaybackMarker`] marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MarkerKind {
    /// A recap of earlier episodes.
    Recap,
    /// The opening titles.
    Intro,
    /// The closing credits.
    Credits,
    /// A preview of the next episode.
    Preview,
}

/// A span of a file worth skipping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PlaybackMarker {
    /// What the span is.
    pub kind: MarkerKind,
    /// Where it starts.
    pub start_ms: i64,
    /// Where it ends.
    pub end_ms: i64,
}

/// A file's scrub-preview sheets: grids of tiles, one tile every
/// `interval_ms`, left to right and then top to bottom.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Trickplay {
    /// The time between two tiles.
    pub interval_ms: u32,
    /// One tile's width in pixels.
    pub tile_width: u32,
    /// One tile's height in pixels.
    pub tile_height: u32,
    /// Tiles across one sheet.
    pub columns: u32,
    /// Tiles down one sheet.
    pub rows: u32,
    /// Tiles in every sheet together.
    pub tile_count: u32,
    /// Absolute URL of each sheet, in order. Each needs the session, as
    /// artwork does.
    pub sheet_urls: Vec<String>,
}

/// Where the picture of one moment is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TrickplayTile {
    /// The sheet that holds it.
    pub sheet_url: String,
    /// Its column on that sheet, from 0.
    pub column: u32,
    /// Its row on that sheet, from 0.
    pub row: u32,
}

fn signed(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

pub(crate) fn chapters_from(chapters: Vec<wire::Chapter>) -> Vec<Chapter> {
    chapters
        .into_iter()
        .map(|chapter| {
            let wire::Chapter {
                start_ms,
                end_ms,
                title,
            } = chapter;
            Chapter {
                start_ms: signed(start_ms),
                end_ms: signed(end_ms),
                title: title.into_option(),
            }
        })
        .collect()
}

pub(crate) fn markers_from(markers: Vec<wire::PlaybackMarker>) -> Vec<PlaybackMarker> {
    markers
        .into_iter()
        .filter_map(|marker| {
            let wire::PlaybackMarker {
                kind,
                start_ms,
                end_ms,
            } = marker;
            Some(PlaybackMarker {
                kind: match kind {
                    wire::PlaybackMarkerKind::Recap => MarkerKind::Recap,
                    wire::PlaybackMarkerKind::Intro => MarkerKind::Intro,
                    wire::PlaybackMarkerKind::Credits => MarkerKind::Credits,
                    wire::PlaybackMarkerKind::Preview => MarkerKind::Preview,
                    // A kind this build cannot name is one it cannot offer to
                    // skip (ADR-0021). The file plays as if it had none.
                    wire::PlaybackMarkerKind::Unknown(_) => return None,
                },
                start_ms: signed(start_ms),
                end_ms: signed(end_ms),
            })
        })
        .collect()
}

/// # Errors
///
/// [`BeamError::InvalidServerUrl`] when a sheet is off the server's origin.
pub(crate) fn trickplay_from(
    trickplay: wire::SourcePartTrickplay,
    record: &ServerRecord,
) -> Result<Trickplay, BeamError> {
    let wire::SourcePartTrickplay {
        interval_ms,
        tile_width,
        tile_height,
        columns,
        rows,
        tile_count,
        sheet_urls,
    } = trickplay;
    Ok(Trickplay {
        interval_ms,
        tile_width,
        tile_height,
        columns,
        rows,
        tile_count,
        sheet_urls: sheet_urls
            .iter()
            .map(|path| record.absolute_url(path))
            .collect::<Result<_, _>>()?,
    })
}

/// The tile picturing `position_ms`, or `None` where there is none: a moment
/// the sheets do not reach, or a sheet the server did not list.
///
/// The very end of the file is pictured by its last tile.
#[uniffi::export]
#[must_use]
#[expect(
    clippy::needless_pass_by_value,
    reason = "an exported function receives its arguments owned from the foreign side"
)]
pub fn trickplay_tile(trickplay: Trickplay, position_ms: i64) -> Option<TrickplayTile> {
    let per_sheet = trickplay.columns.checked_mul(trickplay.rows)?;
    let tile = u64::try_from(position_ms.max(0))
        .ok()?
        .checked_div(u64::from(trickplay.interval_ms))?;
    let tile = match u32::try_from(tile).ok()? {
        tile if tile < trickplay.tile_count => tile,
        tile if tile == trickplay.tile_count => tile.checked_sub(1)?,
        _ => return None,
    };
    let on_sheet = tile.checked_rem(per_sheet)?;
    Some(TrickplayTile {
        sheet_url: trickplay
            .sheet_urls
            .get((tile / per_sheet) as usize)?
            .clone(),
        column: on_sheet % trickplay.columns,
        row: on_sheet / trickplay.columns,
    })
}

/// The chapter `position_ms` is in: the last to have started, as an index
/// into `chapters`. `None` before the first.
#[uniffi::export]
#[must_use]
#[expect(
    clippy::needless_pass_by_value,
    reason = "an exported function receives its arguments owned from the foreign side"
)]
pub fn current_chapter(chapters: Vec<Chapter>, position_ms: i64) -> Option<u32> {
    chapters
        .iter()
        .rposition(|chapter| chapter.start_ms <= position_ms)
        .and_then(|index| u32::try_from(index).ok())
}

/// What to do about one kind of span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum SkipMode {
    /// Offer a button.
    #[default]
    Button,
    /// Skip it without asking.
    Automatic,
    /// Nothing.
    Off,
}

/// The viewer's choice for every kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Record)]
pub struct SkipModes {
    /// For a recap.
    pub recap: SkipMode,
    /// For the opening titles.
    pub intro: SkipMode,
    /// For the closing credits.
    pub credits: SkipMode,
    /// For a preview of the next episode.
    pub preview: SkipMode,
}

impl SkipModes {
    fn of(self, kind: MarkerKind) -> SkipMode {
        match kind {
            MarkerKind::Recap => self.recap,
            MarkerKind::Intro => self.intro,
            MarkerKind::Credits => self.credits,
            MarkerKind::Preview => self.preview,
        }
    }
}

/// A skip to offer, or to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SkipOffer {
    /// What is playing now, which names the button.
    pub kind: MarkerKind,
    /// Where skipping lands.
    pub end_ms: i64,
    /// Nothing worth staying for follows, so where there is a next episode it
    /// is what to offer.
    pub reaches_end: bool,
    /// The viewer asked for this to be skipped without being asked.
    pub is_automatic: bool,
}

/// Spans this close together are one skip: a chapter list and a detected span
/// rarely meet to the millisecond.
const TOUCHING_MS: i64 = 1_000;

/// A span ending this close to the end of the file runs to the end: a few
/// seconds of black are not a scene after the credits.
const END_MARGIN_MS: i64 = 5_000;

/// Spans joined into one skip.
struct Joined {
    mode: SkipMode,
    markers: Vec<PlaybackMarker>,
    start_ms: i64,
    end_ms: i64,
}

impl Joined {
    fn contains(&self, position_ms: i64) -> bool {
        (self.start_ms..self.end_ms).contains(&position_ms)
    }
}

/// `markers` in order, without the kinds the viewer wants left alone, and with
/// those that touch joined. Spans treated differently are never joined: a
/// button must not skip what the viewer wants to be asked about separately.
fn join(markers: &[PlaybackMarker], modes: SkipModes) -> Vec<Joined> {
    let mut wanted: Vec<PlaybackMarker> = markers
        .iter()
        .copied()
        .filter(|marker| modes.of(marker.kind) != SkipMode::Off)
        .collect();
    wanted.sort_by_key(|marker| marker.start_ms);
    let mut joined: Vec<Joined> = Vec::new();
    for marker in wanted {
        let mode = modes.of(marker.kind);
        match joined.last_mut() {
            Some(last)
                if last.mode == mode
                    && marker.start_ms <= last.end_ms.saturating_add(TOUCHING_MS) =>
            {
                last.end_ms = last.end_ms.max(marker.end_ms);
                last.markers.push(marker);
            }
            _ => joined.push(Joined {
                mode,
                markers: vec![marker],
                start_ms: marker.start_ms,
                end_ms: marker.end_ms,
            }),
        }
    }
    joined
}

#[derive(Debug, Default)]
struct SkipState {
    markers: Vec<PlaybackMarker>,
    modes: SkipModes,
    /// Where the span the viewer moved into starts. They chose to be there, so
    /// it is offered and not skipped for them.
    entered_by_seek: Option<i64>,
}

/// Decides which skip to offer as a file plays.
///
/// One per player. The platform tells it each position it sees and whether a
/// seek brought it there, and shows what it answers.
#[derive(Debug, Default, uniffi::Object)]
pub struct SkipMonitor {
    state: Mutex<SkipState>,
}

#[uniffi::export]
impl SkipMonitor {
    /// A monitor with nothing to skip.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Another file is playing, which has `markers`.
    pub fn load(&self, markers: Vec<PlaybackMarker>) {
        let mut state = self.state.lock().expect("skip lock");
        state.markers = markers;
        state.entered_by_seek = None;
    }

    /// The viewer's choices, now or from the start.
    pub fn set_modes(&self, modes: SkipModes) {
        self.state.lock().expect("skip lock").modes = modes;
    }

    /// The skip to offer at `position_ms`, if any.
    ///
    /// `is_seek` says a seek or a resume landed there, rather than playback
    /// reaching it. A skip that is automatic is only for playback that reached
    /// the span: whoever moved into one gets the button.
    pub fn offer(
        &self,
        position_ms: i64,
        duration_ms: Option<i64>,
        is_seek: bool,
    ) -> Option<SkipOffer> {
        let mut state = self.state.lock().expect("skip lock");
        let joined = join(&state.markers, state.modes);
        let mut here = joined.iter().filter(|span| span.contains(position_ms));
        let span = here
            .clone()
            .find(|span| span.mode == SkipMode::Automatic)
            .or_else(|| here.next());
        let Some(span) = span else {
            state.entered_by_seek = None;
            return None;
        };
        if is_seek {
            state.entered_by_seek = Some(span.start_ms);
        } else if state.entered_by_seek != Some(span.start_ms) {
            state.entered_by_seek = None;
        }
        Some(SkipOffer {
            kind: span
                .markers
                .iter()
                .rfind(|marker| marker.start_ms <= position_ms)?
                .kind,
            end_ms: span.end_ms,
            reaches_end: duration_ms
                .is_some_and(|duration| span.end_ms >= duration.saturating_sub(END_MARGIN_MS)),
            is_automatic: span.mode == SkipMode::Automatic && state.entered_by_seek.is_none(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MarkerKind::{Credits, Intro, Preview, Recap};

    fn marker(kind: MarkerKind, start_ms: i64, end_ms: i64) -> PlaybackMarker {
        PlaybackMarker {
            kind,
            start_ms,
            end_ms,
        }
    }

    fn sheets(tile_count: u32, sheet_count: usize) -> Trickplay {
        Trickplay {
            interval_ms: 10_000,
            tile_width: 320,
            tile_height: 180,
            columns: 3,
            rows: 2,
            tile_count,
            sheet_urls: (0..sheet_count).map(|n| format!("sheet-{n}")).collect(),
        }
    }

    #[test]
    fn a_moment_is_pictured_by_the_tile_at_or_before_it() {
        let cases = [
            (-5, Some(("sheet-0", 0, 0))),
            (0, Some(("sheet-0", 0, 0))),
            (9_999, Some(("sheet-0", 0, 0))),
            (10_000, Some(("sheet-0", 1, 0))),
            (59_999, Some(("sheet-0", 2, 1))),
            (60_000, Some(("sheet-1", 0, 0))),
            // The last of eight, and the end of the file it pictures.
            (79_999, Some(("sheet-1", 1, 0))),
            (80_000, Some(("sheet-1", 1, 0))),
            (90_000, None),
        ];
        for (position, expected) in cases {
            let tile = trickplay_tile(sheets(8, 2), position);
            assert_eq!(
                tile.as_ref()
                    .map(|t| (t.sheet_url.as_str(), t.column, t.row)),
                expected,
                "at {position}"
            );
        }
    }

    #[test]
    fn a_layout_that_cannot_be_read_pictures_nothing() {
        // The second sheet was not listed.
        assert_eq!(trickplay_tile(sheets(8, 1), 60_000), None);
        assert_eq!(trickplay_tile(sheets(0, 0), 0), None);
        for broken in [
            Trickplay {
                interval_ms: 0,
                ..sheets(8, 2)
            },
            Trickplay {
                columns: 0,
                ..sheets(8, 2)
            },
            Trickplay {
                columns: u32::MAX,
                rows: u32::MAX,
                ..sheets(8, 2)
            },
        ] {
            assert_eq!(trickplay_tile(broken, 0), None);
        }
    }

    #[test]
    fn a_chapter_lasts_until_the_next_one_starts() {
        let chapter = |start_ms, end_ms| Chapter {
            start_ms,
            end_ms,
            title: None,
        };
        // A gap after the first, which is still the first.
        let chapters = vec![chapter(1_000, 2_000), chapter(5_000, 9_000)];
        for (position, expected) in [
            (0, None),
            (1_000, Some(0)),
            (3_000, Some(0)),
            (5_000, Some(1)),
            (99_000, Some(1)),
        ] {
            assert_eq!(current_chapter(chapters.clone(), position), expected);
        }
    }

    /// The `(kind, end, reaches_end, is_automatic)` offered while playing at
    /// `position` in a file 100 seconds long.
    fn offered(
        markers: &[PlaybackMarker],
        modes: SkipModes,
        position: i64,
    ) -> Option<(MarkerKind, i64, bool, bool)> {
        let monitor = SkipMonitor::new();
        monitor.load(markers.to_vec());
        monitor.set_modes(modes);
        monitor
            .offer(position, Some(100_000), false)
            .map(|o| (o.kind, o.end_ms, o.reaches_end, o.is_automatic))
    }

    #[test]
    fn a_button_shows_exactly_while_its_span_plays() {
        let markers = [marker(Intro, 10_000, 20_000)];
        let buttons = SkipModes::default();
        for (position, expected) in [
            (9_999, None),
            (10_000, Some((Intro, 20_000, false, false))),
            (15_000, Some((Intro, 20_000, false, false))),
            (19_999, Some((Intro, 20_000, false, false))),
            (20_000, None),
        ] {
            assert_eq!(
                offered(&markers, buttons, position),
                expected,
                "at {position}"
            );
        }
    }

    #[test]
    fn touching_spans_are_one_skip_named_for_what_is_playing() {
        let buttons = SkipModes::default();
        // Out of order, and a second apart.
        let markers = [marker(Intro, 11_000, 20_000), marker(Recap, 0, 10_000)];
        assert_eq!(
            offered(&markers, buttons, 5_000),
            Some((Recap, 20_000, false, false))
        );
        assert_eq!(
            offered(&markers, buttons, 10_500),
            Some((Recap, 20_000, false, false))
        );
        assert_eq!(
            offered(&markers, buttons, 11_000),
            Some((Intro, 20_000, false, false))
        );
        // Further apart they are two.
        let apart = [marker(Recap, 0, 10_000), marker(Intro, 11_001, 20_000)];
        assert_eq!(
            offered(&apart, buttons, 5_000),
            Some((Recap, 10_000, false, false))
        );
        // One inside another does not shorten it.
        let nested = [marker(Recap, 0, 20_000), marker(Intro, 5_000, 10_000)];
        assert_eq!(
            offered(&nested, buttons, 6_000),
            Some((Intro, 20_000, false, false))
        );
    }

    #[test]
    fn spans_treated_differently_are_skipped_separately() {
        let markers = [marker(Recap, 0, 10_000), marker(Intro, 10_000, 20_000)];
        let recap_alone = SkipModes {
            recap: SkipMode::Automatic,
            ..SkipModes::default()
        };
        assert_eq!(
            offered(&markers, recap_alone, 0),
            Some((Recap, 10_000, false, true))
        );
        assert_eq!(
            offered(&markers, recap_alone, 10_000),
            Some((Intro, 20_000, false, false))
        );
        let no_intro = SkipModes {
            intro: SkipMode::Off,
            ..SkipModes::default()
        };
        assert_eq!(
            offered(&markers, no_intro, 0),
            Some((Recap, 10_000, false, false))
        );
        assert_eq!(offered(&markers, no_intro, 15_000), None);
        // Where they overlap, the one the viewer wants gone goes.
        let overlapping = [marker(Intro, 0, 20_000), marker(Recap, 5_000, 10_000)];
        assert_eq!(
            offered(&overlapping, recap_alone, 6_000),
            Some((Recap, 10_000, false, true))
        );
    }

    #[test]
    fn credits_reach_the_end_unless_a_scene_follows_them() {
        let buttons = SkipModes::default();
        assert_eq!(
            offered(&[marker(Credits, 90_000, 95_000)], buttons, 90_000),
            Some((Credits, 95_000, true, false))
        );
        assert_eq!(
            offered(&[marker(Credits, 90_000, 94_999)], buttons, 90_000),
            Some((Credits, 94_999, false, false))
        );
        // The preview after them is part of what is skipped.
        let markers = [
            marker(Credits, 80_000, 90_000),
            marker(Preview, 90_000, 100_000),
        ];
        assert_eq!(
            offered(&markers, buttons, 80_000),
            Some((Credits, 100_000, true, false))
        );

        let monitor = SkipMonitor::new();
        monitor.load(markers.to_vec());
        let unknown_length = monitor.offer(85_000, None, false).expect("offered");
        assert!(!unknown_length.reaches_end);
    }

    #[test]
    fn whoever_moves_into_a_span_is_asked_until_they_leave_it() {
        let monitor = SkipMonitor::new();
        monitor.load(vec![marker(Intro, 10_000, 20_000)]);
        monitor.set_modes(SkipModes {
            intro: SkipMode::Automatic,
            ..SkipModes::default()
        });
        let is_automatic = |position, is_seek| {
            monitor
                .offer(position, None, is_seek)
                .map(|offer| offer.is_automatic)
        };
        assert_eq!(is_automatic(10_000, false), Some(true));
        assert_eq!(is_automatic(15_000, true), Some(false));
        assert_eq!(is_automatic(15_500, false), Some(false));
        assert_eq!(is_automatic(20_000, false), None);
        // Reached by playing, after going back to before it.
        assert_eq!(is_automatic(9_000, true), None);
        assert_eq!(is_automatic(10_100, false), Some(true));

        // Another file forgets where the viewer moved to in the last.
        assert_eq!(is_automatic(15_000, true), Some(false));
        monitor.load(vec![marker(Intro, 10_000, 20_000)]);
        assert_eq!(is_automatic(15_000, false), Some(true));
    }
}
