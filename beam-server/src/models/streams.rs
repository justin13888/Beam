//! Wire types of the administrators' list of running streams.

use jiff::Timestamp;
use kynos::Schema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::playback_telemetry::PlaybackHeightClass;
use crate::models::search::PageInfo;

/// Every stream running now: what `GET /v1/admin/streams` returns, always as
/// one complete page.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminStreamConnection {
    pub items: Vec<AdminStream>,
    /// Always a single, complete page.
    pub page_info: PageInfo,
}

/// One session fetching one file.
///
/// It does not say which: what somebody watches is theirs, and no setting shows
/// it to an administrator.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminStream {
    /// Names the stream to `DELETE /v1/admin/streams/{id}`.
    pub id: Uuid,
    pub user_id: Uuid,
    /// The user's display name; `null` when the account is gone.
    pub user_name: Option<String>,
    /// The name of the session it plays on.
    pub device: String,
    /// The address the file is being sent to, as far as the server's trusted
    /// proxies let it be known.
    pub address: String,
    pub kind: AdminStreamKind,
    /// Which sort of file; `null` when it left the library since.
    pub version: Option<AdminStreamVersion>,
    pub started_at: Timestamp,
}

/// Whether the file is being played or saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum AdminStreamKind {
    Playback,
    Download,
}

/// What tells one version of a title from another, without naming the title.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct AdminStreamVersion {
    pub height_class: PlaybackHeightClass,
    /// The container's format name, or `unknown`.
    pub container: String,
}
