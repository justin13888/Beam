//! Wire types of the upload limits (issue #691).

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use kynos::Schema;
use serde::{Deserialize, Serialize};

/// How fast files may leave this server to people outside the networks its
/// operator exempted. `null` is no limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct UploadLimitSettings {
    /// Every stream and download together, in kilobits per second.
    #[schema(minimum = 500, maximum = 100000000)]
    pub server_kbps: Option<u32>,
    /// Each user's streams and downloads together, in kilobits per second.
    #[schema(minimum = 500, maximum = 100000000)]
    pub per_user_kbps: Option<u32>,
}

impl From<UploadLimits> for UploadLimitSettings {
    fn from(limits: UploadLimits) -> Self {
        let UploadLimits { server, per_user } = limits;
        Self {
            server_kbps: server.map(UploadRate::kbps),
            per_user_kbps: per_user.map(UploadRate::kbps),
        }
    }
}
