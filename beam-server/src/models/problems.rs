//! Wire types of the administrators' list of problems.

use kynos::Schema;
use serde::{Deserialize, Serialize};

use crate::models::search::PageInfo;

/// Everything wrong now: what `GET /v1/admin/problems` returns, the most
/// severe first, always as one complete page.
#[derive(Debug, Serialize, Deserialize, Schema)]
pub struct AdminProblemConnection {
    pub items: Vec<AdminProblem>,
    /// Always a single, complete page.
    pub page_info: PageInfo,
}

/// One thing about this server that is insecure or broken, or could be better.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct AdminProblem {
    pub code: AdminProblemCode,
    pub severity: AdminProblemSeverity,
    /// What it is about where there can be several: a library's or a metadata
    /// provider's name, or a version.
    pub subject: Option<String>,
    /// What is wrong and what it leads to, in a sentence or two.
    pub explanation: String,
    /// The page that says how to fix it.
    pub help_url: String,
}

/// Which problem it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum AdminProblemCode {
    CookiesNotSecure,
    ProxyNotTrusted,
    NoAdminClaim,
    MetricsExposed,
    LibraryMissing,
    LibraryWritable,
    MetadataProviderUnavailable,
    MetadataFailing,
    PreviewSpaceLow,
    NewerRelease,
}

/// How much it matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum AdminProblemSeverity {
    /// Something is unsafe or does not work.
    Critical,
    /// Something is weaker or worse than it should be.
    Caution,
    /// Worth knowing.
    Notice,
}
