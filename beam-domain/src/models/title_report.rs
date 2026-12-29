//! What a viewer says is wrong with a title, for an administrator to act on
//! (issue #753).

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::watch_state::TitleRef;

/// What is wrong with a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitleReportReason {
    /// It is another film or show than the one named.
    WrongTitle,
    /// It is the right one, with a wrong poster, description or episode.
    WrongDetails,
    /// It does not play, or plays badly.
    PlaybackProblem,
    /// The sound or the subtitles are wrong or missing.
    AudioOrSubtitles,
    Other,
}

impl TitleReportReason {
    pub const ALL: [Self; 5] = [
        Self::WrongTitle,
        Self::WrongDetails,
        Self::PlaybackProblem,
        Self::AudioOrSubtitles,
        Self::Other,
    ];

    /// The name it is stored by.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WrongTitle => "wrong_title",
            Self::WrongDetails => "wrong_details",
            Self::PlaybackProblem => "playback_problem",
            Self::AudioOrSubtitles => "audio_or_subtitles",
            Self::Other => "other",
        }
    }
}

/// The longest note a report carries, in characters.
pub const REPORT_NOTE_MAX_CHARS: usize = 1000;

/// One user's open report of one title, for one reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleReport {
    pub id: Uuid,
    pub user_id: Uuid,
    pub title: TitleRef,
    pub reason: TitleReportReason,
    pub note: Option<String>,
    /// When it was last filed.
    pub reported_at: DateTime<Utc>,
}

/// A report to file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTitleReport {
    pub user_id: Uuid,
    pub title: TitleRef,
    pub reason: TitleReportReason,
    /// At most [`REPORT_NOTE_MAX_CHARS`] characters.
    pub note: Option<String>,
}

/// Where a page of reports ended: the last one's place in the list's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleReportPosition {
    pub reported_at: DateTime<Utc>,
    pub id: Uuid,
}
