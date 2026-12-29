//! Wire types of the reports viewers file of titles (issue #753).

use beam_domain::models::title_report as domain;
use jiff::Timestamp;
use kynos::Schema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::search::{PageInfo, TitleKind};

/// What is wrong with a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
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

impl From<TitleReportReason> for domain::TitleReportReason {
    fn from(reason: TitleReportReason) -> Self {
        match reason {
            TitleReportReason::WrongTitle => Self::WrongTitle,
            TitleReportReason::WrongDetails => Self::WrongDetails,
            TitleReportReason::PlaybackProblem => Self::PlaybackProblem,
            TitleReportReason::AudioOrSubtitles => Self::AudioOrSubtitles,
            TitleReportReason::Other => Self::Other,
        }
    }
}

impl From<domain::TitleReportReason> for TitleReportReason {
    fn from(reason: domain::TitleReportReason) -> Self {
        match reason {
            domain::TitleReportReason::WrongTitle => Self::WrongTitle,
            domain::TitleReportReason::WrongDetails => Self::WrongDetails,
            domain::TitleReportReason::PlaybackProblem => Self::PlaybackProblem,
            domain::TitleReportReason::AudioOrSubtitles => Self::AudioOrSubtitles,
            domain::TitleReportReason::Other => Self::Other,
        }
    }
}

/// What a viewer reports of a title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct ReportTitleRequest {
    pub reason: TitleReportReason,
    /// More about it, in up to 1000 characters, none of them NUL.
    pub note: Option<String>,
}

/// A report no administrator has closed yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct TitleReport {
    /// Names the report to `DELETE /v1/admin/reports/{id}`.
    pub id: Uuid,
    pub media_id: Uuid,
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<u32>,
    pub reason: TitleReportReason,
    pub note: Option<String>,
    pub user_id: Uuid,
    /// The display name of who filed it; `null` when the account is gone.
    pub user_name: Option<String>,
    /// When it was filed, or last filed again.
    pub reported_at: Timestamp,
}

/// A page of the open reports, last filed first.
#[derive(Clone, Debug, Serialize, Deserialize, Schema)]
pub struct TitleReportConnection {
    pub items: Vec<TitleReport>,
    pub page_info: PageInfo,
    /// How many reports are open.
    pub total: u64,
}
