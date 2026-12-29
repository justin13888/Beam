//! `/v1/link-probe` -- bytes a client times to learn how fast its link to this
//! server is, before it chooses a version to play (issue #695).
//!
//! They are random, so that nothing on the way can compress them and make a
//! slow link look fast, and forbidden to any cache for the same reason. They
//! go through the same upload limits as playback ([`crate::services::bandwidth`]):
//! what a viewer may be sent is what a version has to fit, whatever the line
//! could carry.

use std::convert::Infallible;

use bytes::Bytes;
use kynos::http::media::OctetStream;
use kynos::prelude::*;
use kynos::response::stream::Stream;
use kynos::response::stream::binary::BinaryStream;
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::routes::session_auth::{SessionAuth, SessionCaller};
use crate::routes::tags::Playback;
use crate::services::bandwidth::{Origin, UploadShare};
use crate::services::stream_registry::StreamKind;
use crate::state::AppState;

/// The most one probe is answered with: a second and a third of 25 Mbit/s,
/// which is more than any version but a remux needs.
pub const MAX_PROBE_BYTES: u32 = 4 * 1024 * 1024;

/// What a probe that names no size is answered with.
pub const DEFAULT_PROBE_BYTES: u32 = 1024 * 1024;

/// How much is made, and claimed from the upload limits, at a time. The size a
/// file body is read in.
const PIECE_BYTES: u32 = 64 * 1024;

/// How much to send.
#[derive(Debug, Serialize, Deserialize, Schema, QueryParams)]
pub struct LinkProbeQuery {
    /// How many bytes to answer with: 1048576 where none is named, and never
    /// more than 4194304. A larger number is answered with the largest.
    #[schema(minimum = 1)]
    pub bytes: Option<u32>,
}

/// What keeps a probe's bytes from being answered by anything but the server:
/// no cache may store them, and no proxy may recode them.
#[derive(Schema, HeaderParams)]
pub struct ProbeHeaders {
    #[header(rename = "Cache-Control")]
    cache_control: String,
}

/// `total` random bytes, a piece at a time as `share` allows.
fn random_bytes(
    total: u32,
    share: UploadShare,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    async_stream::stream! {
        let mut left = total;
        while left > 0 {
            let piece = left.min(PIECE_BYTES);
            share.take(u64::from(piece)).await;
            let mut bytes = vec![0; piece as usize];
            rand::rng().fill_bytes(&mut bytes);
            left -= piece;
            yield Ok(Bytes::from(bytes));
        }
    }
}

/// Random bytes, for a client to measure its link to this server with.
///
/// Time the bytes as they arrive and leave the first of them out: the answer
/// starts slowly on a distant link. They are sent as playback is, under the
/// administrator's upload limits, so the speed measured is the one a stream
/// would get. Limited per client, a refusal being `429`; a client that cannot
/// measure plays as one that never asked.
#[kynos::get("/link-probe", tag = Playback, operation_id = "probeLink")]
pub async fn probe_link(
    auth: SessionAuth,
    origin: Origin,
    Query(query): Query<LinkProbeQuery>,
    Inject(state): Inject<AppState>,
) -> WithHeaders<
    BinaryStream<impl Stream<Item = Result<Bytes, Infallible>> + Send, OctetStream>,
    ProbeHeaders,
> {
    let total = query.bytes.unwrap_or(DEFAULT_PROBE_BYTES);
    let user_id = auth.user_id();
    let share = state
        .live
        .uploads
        .share(user_id, StreamKind::Playback, &origin);
    WithHeaders::new(
        BinaryStream::new(random_bytes(total.min(MAX_PROBE_BYTES), share)),
        ProbeHeaders {
            cache_control: "no-store, no-transform".to_owned(),
        },
    )
}

#[cfg(test)]
#[path = "link_probe_tests.rs"]
mod link_probe_tests;
