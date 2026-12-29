//! `/v1/admin/upload-limits`: the upload limits, changed while the server runs
//! (issue #691).

use beam_domain::models::upload_limits::{UploadLimits, UploadRate, UploadRateOutOfRange};
use kynos::prelude::*;

use crate::models::{UploadLimitKbps, UploadLimitSettings};
use crate::routes::admin::record_change;
use crate::routes::api_error::{InternalError, ServerFault};
use crate::routes::session_auth::AdminAuth;
use crate::routes::tags::Admin;
use crate::state::AppState;

/// The upload limits in force.
#[kynos::get("/admin/upload-limits", tag = Admin, operation_id = "getUploadLimits")]
pub async fn get_upload_limits(
    _auth: AdminAuth,
    Inject(state): Inject<AppState>,
) -> Json<UploadLimitSettings> {
    Json(state.live.uploads.limits().into())
}

/// Replace the upload limits.
///
/// They hold at once, for streams and downloads already running too, and they
/// replace the ones the server was configured with until they are cleared. Both
/// are named, `null` for no limit; a body that leaves one out is refused.
#[kynos::put("/admin/upload-limits", tag = Admin, operation_id = "setUploadLimits")]
pub async fn set_upload_limits(
    auth: AdminAuth,
    Inject(state): Inject<AppState>,
    Json(body): Json<UploadLimitSettings>,
) -> Result<Json<UploadLimitSettings>, InternalError> {
    let UploadLimitSettings {
        server_kbps,
        per_user_kbps,
    } = body;
    // The schema's bounds are the domain's, so what is out of them was refused
    // before it got here.
    let rate = |UploadLimitKbps(kbps)| kbps.map(UploadRate::from_kbps).transpose();
    let out_of_range = |err: UploadRateOutOfRange| InternalError::Internal(ServerFault::new(err));
    let limits = UploadLimits {
        server: rate(server_kbps).map_err(out_of_range)?,
        per_user: rate(per_user_kbps).map_err(out_of_range)?,
    };
    change(&state, &auth, Some(limits), "Set the upload limits").await
}

/// Forget the limits set here, and return to the ones the server was configured
/// with. Answers those.
#[kynos::delete("/admin/upload-limits", tag = Admin, operation_id = "clearUploadLimits")]
pub async fn clear_upload_limits(
    auth: AdminAuth,
    Inject(state): Inject<AppState>,
) -> Result<Json<UploadLimitSettings>, InternalError> {
    change(&state, &auth, None, "Cleared the upload limits").await
}

async fn change(
    state: &AppState,
    auth: &AdminAuth,
    limits: Option<UploadLimits>,
    message: &str,
) -> Result<Json<UploadLimitSettings>, InternalError> {
    let uploads = &state.live.uploads;
    uploads
        .change(state.services.upload_limits.as_ref(), limits)
        .await
        .map_err(|err| InternalError::Internal(ServerFault::new(err)))?;
    let now = UploadLimitSettings::from(uploads.limits());
    record_change(
        state,
        auth,
        message.to_owned(),
        serde_json::json!({
            "server_kbps": now.server_kbps,
            "per_user_kbps": now.per_user_kbps,
        }),
    )
    .await;
    Ok(Json(now))
}

#[cfg(test)]
#[path = "upload_limits_tests.rs"]
mod upload_limits_tests;
