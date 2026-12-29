//! Wire types of the upload limits (issue #691).

use beam_domain::models::upload_limits::{UploadLimits, UploadRate};
use kynos::Schema;
use serde::{Deserialize, Serialize};

/// A limit in kilobits per second, where `null` is no limit.
// Not a bare `Option`, whose member serde and the schema both let a body leave
// out: a limit left out or misspelled would be a limit lifted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct UploadLimitKbps(#[schema(minimum = 500, maximum = 100000000)] pub Option<u32>);

/// How fast files may leave this server to people outside the networks its
/// operator exempted. Both limits are always named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct UploadLimitSettings {
    /// Every stream and download together.
    pub server_kbps: UploadLimitKbps,
    /// Each user's streams and downloads together.
    pub per_user_kbps: UploadLimitKbps,
}

impl From<UploadLimits> for UploadLimitSettings {
    fn from(limits: UploadLimits) -> Self {
        let UploadLimits { server, per_user } = limits;
        Self {
            server_kbps: UploadLimitKbps(server.map(UploadRate::kbps)),
            per_user_kbps: UploadLimitKbps(per_user.map(UploadRate::kbps)),
        }
    }
}
