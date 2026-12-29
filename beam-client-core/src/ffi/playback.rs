//! What the platform player is handed: the sources a title can play, the one
//! chosen for this device, and the URL, headers and trust decision it streams
//! with.

use super::{BeamClient, parse_uuid};
use crate::capability::link_speed::{
    Arrival, PROBE_MS, PROBE_STEPS, REMEMBERED_PLAYING_SECS, REMEMBERED_SECS, is_timed,
    measured_bps,
};
use crate::capability::recovery::{ASK_SERVER_MS, ReadFailure, Recovery, RecoveryStep};
use crate::capability::select::{PlaybackPart, plan_parts};
use crate::capability::{
    DeviceProfile, MediaSourceView, QualityPolicy, RebufferDetector, SourceSelection,
};
use crate::error::{BeamError, StorageError};
use crate::transport::ABOUT_BLANK;
use secrecy::ExposeSecret;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// How long [`BeamClient::playback_plan`] waits for a title's sources before
/// it plans without them.
///
/// The lookup runs before every start, a downloaded file's included, and the
/// shared HTTP client sets no timeout of its own: on a network that drops
/// packets, an unbounded lookup would hold a download that plays offline for
/// as long as the OS takes to give up on the connection. Three seconds is
/// several round trips on any connection that could stream, and short enough
/// that a start without one still feels like a start.
pub(super) const PLAYBACK_PLAN_LOOKUP_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(3);

/// How the platform reaches one server, independent of any single file.
///
/// Downloads need this and cannot use [`PlaybackHttpConfig`]: Media3's
/// `DownloadManager` is built with one `DataSource.Factory` for every download
/// it will ever perform, so a config carrying one specific file's URL is the
/// wrong shape entirely. The credential and the trust decision are per-server;
/// only the URL is per-file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerHttpConfig {
    /// The server's normalised origin.
    pub base_url: String,
    /// Headers to attach, including the session cookie.
    pub headers: HashMap<String, String>,
    /// Certificates the user has explicitly accepted for this server, as
    /// whole-certificate SHA-256 digests in colon-grouped uppercase hex.
    pub trusted_fingerprints: Vec<String>,
    /// The host those fingerprints apply to.
    pub host: String,
    /// The client certificate to offer this server, by its name in the
    /// platform's store, when one is chosen. For [`Self::base_url`]'s host and
    /// port alone: a redirect elsewhere must not be offered it.
    #[uniffi(default = None)]
    pub client_certificate_alias: Option<String>,
    /// Whether that certificate's key can only sign for TLS 1.2, so that
    /// offering 1.3 would leave it unused.
    #[uniffi(default = false)]
    pub client_certificate_needs_tls12: bool,
}

/// Everything the platform player needs to fetch bytes itself.
///
/// Media3 does its own buffering and range requests, so the core must not sit
/// in that path -- it would mean proxying the whole stream through the FFI
/// boundary for no benefit. Instead the core hands over the URL and the
/// credential, and the platform's own HTTP stack does the transfer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlaybackHttpConfig {
    /// Absolute URL to stream from.
    pub url: String,
    /// Headers to attach, including the session cookie.
    pub headers: HashMap<String, String>,
    /// Certificates the user has explicitly accepted for this server, as
    /// whole-certificate SHA-256 digests in colon-grouped uppercase hex.
    /// Empty when public trust already suffices.
    ///
    /// Deliberately *not* OkHttp `CertificatePinner` values. `CertificatePinner`
    /// runs after the platform trust manager has already accepted the chain,
    /// so it can only narrow trust, never widen it -- it cannot rescue the
    /// self-signed certificate a LAN server presents. The platform player
    /// needs a trust manager that admits these exact certificates, which is
    /// what the whole-certificate digest identifies. It is also the digest the
    /// user was shown when they accepted it.
    pub trusted_fingerprints: Vec<String>,
    /// The host those fingerprints apply to. A fingerprint is permission to
    /// trust one certificate for one server, never a wildcard.
    pub pinned_host: String,
    /// The client certificate to offer the server; see
    /// [`ServerHttpConfig::client_certificate_alias`].
    #[uniffi(default = None)]
    pub client_certificate_alias: Option<String>,
    /// See [`ServerHttpConfig::client_certificate_needs_tls12`].
    #[uniffi(default = false)]
    pub client_certificate_needs_tls12: bool,
}

/// Everything the platform player needs to play one source, part by part.
///
/// A multi-part movie (issue #233) is one source whose parts the player queues
/// as consecutive items; a whole file is a plan of one part. Every part is a
/// direct play of one file -- the server never joins them (ADR-0004) -- and
/// progress is reported against the part that is playing, at the position
/// within it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaybackPlan {
    /// The files to queue, in order. Never empty.
    pub parts: Vec<PlaybackPart>,
    /// Which part to start in: the one the request named, which for a resume
    /// is the part the viewer was last in.
    pub start_part_index: u32,
    /// Headers every part's request carries, including the session cookie.
    pub headers: HashMap<String, String>,
    /// Certificates the user has accepted for this server; see
    /// [`PlaybackHttpConfig::trusted_fingerprints`].
    pub trusted_fingerprints: Vec<String>,
    /// The host those fingerprints apply to.
    pub pinned_host: String,
    /// The server's normalised origin, which every part's URL is on. The
    /// player attaches [`Self::headers`] only to requests for this origin, so
    /// a redirect elsewhere loses the session at the hop that leaves.
    pub base_url: String,
    /// The client certificate to offer the server; see
    /// [`ServerHttpConfig::client_certificate_alias`].
    #[uniffi(default = None)]
    pub client_certificate_alias: Option<String>,
    /// See [`ServerHttpConfig::client_certificate_needs_tls12`].
    #[uniffi(default = false)]
    pub client_certificate_needs_tls12: bool,
}

/// A media grant (ADR-0022): URLs that fetch one file with no session
/// cookie, for a player Beam does not drive -- an AirPlay or Cast receiver,
/// or an external player such as VLC.
///
/// Unlike [`PlaybackHttpConfig`], it carries no headers and no pins: the URL
/// is the whole credential, so a platform hands it over and attaches nothing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MediaGrant {
    /// Absolute URL streaming the file inline.
    pub stream_url: String,
    /// Absolute URL downloading the file as an attachment.
    pub download_url: String,
    /// When both URLs stop working, as a Unix timestamp. A player still
    /// playing then is refused its next range, so restart from a fresh grant.
    pub expires_at_unix: i64,
}

impl MediaGrant {
    /// Normalise a generated grant, resolving both URLs against the server
    /// that issued it.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::InvalidServerUrl`] when a URL is off the server's
    /// origin. Unlike artwork, a grant whose URL cannot be used is no grant,
    /// so it fails rather than dropping the URL.
    fn from_generated(
        grant: crate::api::types::MediaGrantUrls,
        record: &crate::servers::ServerRecord,
    ) -> Result<Self, BeamError> {
        let crate::api::types::MediaGrantUrls {
            download_url,
            expires_at,
            stream_url,
        } = grant;
        Ok(Self {
            stream_url: record.absolute_url(&stream_url)?,
            download_url: record.absolute_url(&download_url)?,
            expires_at_unix: expires_at.0.unix_timestamp(),
        })
    }
}

/// The sustained-rebuffer detector, as the platform player holds it.
///
/// One per player. Every timestamp is the platform's monotonic clock in
/// milliseconds (Android's `elapsedRealtime`), never wall-clock time, which
/// can jump. Each call returns whether rebuffering on the current file is
/// sustained; the rule itself is [`RebufferDetector`]'s.
#[derive(Debug, Default, uniffi::Object)]
pub struct RebufferMonitor {
    detector: Mutex<RebufferDetector>,
}

#[uniffi::export]
impl RebufferMonitor {
    /// A monitor that has seen nothing.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Playback stalled mid-stream. Never called for the buffering that
    /// starts a file or follows a seek.
    pub fn stall_started(&self, now_ms: u64) -> bool {
        self.detector
            .lock()
            .expect("detector lock")
            .stall_started(now_ms)
    }

    /// Playback resumed after a stall.
    pub fn stall_ended(&self, now_ms: u64) -> bool {
        self.detector
            .lock()
            .expect("detector lock")
            .stall_ended(now_ms)
    }

    /// Re-judge without a new event, so a stall that never ends still trips.
    pub fn poll(&self, now_ms: u64) -> bool {
        self.detector.lock().expect("detector lock").poll(now_ms)
    }

    /// The latest stall was an outage or a slow decoder: forget it, and the
    /// verdict it may have caused.
    pub fn excuse_stall(&self) {
        self.detector.lock().expect("detector lock").excuse_stall();
    }

    /// Forget everything, because a different file is now playing.
    pub fn reset(&self) {
        self.detector.lock().expect("detector lock").reset();
    }
}

/// What to do about failed reads, as the platform player holds it: one per
/// player, on the same clock as [`RebufferMonitor`]. The rule is
/// [`Recovery`]'s.
#[derive(Debug, Default, uniffi::Object)]
pub struct RecoveryMonitor {
    recovery: Mutex<Recovery>,
}

#[uniffi::export]
impl RecoveryMonitor {
    /// A monitor that has seen nothing.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// A read failed with `buffered_ms` of film left to play. Says whether to
    /// try again, and when.
    pub fn read_failed(&self, now_ms: u64, buffered_ms: u64, failure: ReadFailure) -> RecoveryStep {
        self.recovery
            .lock()
            .expect("recovery lock")
            .read_failed(now_ms, buffered_ms, failure)
    }

    /// The device has a network again. Whether a read is waiting to be tried
    /// again, which it should be at once.
    pub fn network_returned(&self) -> bool {
        self.recovery
            .lock()
            .expect("recovery lock")
            .network_returned()
    }

    /// The film is being read again, or something else is playing.
    pub fn recovered(&self) {
        self.recovery.lock().expect("recovery lock").recovered();
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl BeamClient {
    /// Tell the core what this device can decode.
    ///
    /// Assembled on the foreign side, where `MediaCodecList` lives.
    pub fn set_device_profile(&self, profile: DeviceProfile) {
        *self.device_profile.write().expect("profile lock") = Some(profile);
    }

    /// The playable sources for a movie or episode.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::NoActiveServer`] when no server is selected,
    /// [`BeamError::BadRequest`] when `media_id` is not a UUID,
    /// [`BeamError::InvalidServerUrl`] when a source names a URL off the
    /// server's origin, and the [request failures](BeamClient#request-failures).
    pub async fn media_sources(&self, media_id: String) -> Result<Vec<MediaSourceView>, BeamError> {
        let server_id = self.require_active()?;
        let client = self.client_for(&server_id)?;
        let record = self.record_for(&server_id)?;

        let response = self
            .send(
                &server_id,
                client.get_media_sources(parse_uuid("media_id", &media_id)?),
            )
            .await?;

        response
            .into_inner()
            .items
            .into_iter()
            .map(|source| MediaSourceView::from_generated(source, &record))
            .collect()
    }

    /// A media grant for one file (ADR-0022): absolute URLs a player that
    /// holds no session cookie -- an AirPlay or Cast receiver, an external
    /// player -- fetches the file with, valid until `expires_at_unix`.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::NoActiveServer`] when no server is selected,
    /// [`BeamError::BadRequest`] when `file_id` is not a UUID,
    /// [`BeamError::NotFound`] when the file is unknown or hidden from the
    /// viewer, [`BeamError::InvalidServerUrl`] when a URL names another
    /// origin, and the [request failures](BeamClient#request-failures).
    pub async fn media_grant(&self, file_id: String) -> Result<MediaGrant, BeamError> {
        let server_id = self.require_active()?;
        let client = self.client_for(&server_id)?;
        let record = self.record_for(&server_id)?;

        let response = self
            .send(
                &server_id,
                client.grant_file(parse_uuid("file_id", &file_id)?),
            )
            .await?;

        MediaGrant::from_generated(response.into_inner(), &record)
    }

    /// The speed of the link to the active server, in bits per second: the one
    /// measured on `network` within the last ten minutes, or else, where
    /// `may_measure` allows it, one measured now by timing up to 4 MiB for up
    /// to two and a half seconds.
    ///
    /// `network` is whatever the platform tells one network from another by.
    /// `may_measure` is false on a metered connection, unless the viewer
    /// allows it: the bytes are theirs to pay for.
    ///
    /// `None` where nothing was measured or could be. It is never an error: a
    /// version can be chosen without it.
    pub async fn link_speed(&self, network: String, may_measure: bool) -> Option<u64> {
        let server_id = self.require_active().ok()?;
        let now = self.clock.now_unix();
        let recent = self
            .link_speeds
            .find(&server_id, &network, now, REMEMBERED_SECS);
        if let Some(bps) = recent {
            return Some(bps);
        }
        if !may_measure {
            return None;
        }
        let bps = self.probe_link_speed(&server_id).await?;
        let now = self.clock.now_unix();
        self.link_speeds.remember(&server_id, &network, bps, now);
        Some(bps)
    }

    /// The speed to choose the next episode by while one plays: the last one
    /// [`Self::link_speed`] measured on `network`, up to twelve hours ago.
    ///
    /// Measures nothing, which would take from the film playing. `None` where
    /// that network was not measured.
    #[must_use]
    pub fn link_speed_while_playing(&self, network: String) -> Option<u64> {
        let server_id = self.require_active().ok()?;
        let now = self.clock.now_unix();
        self.link_speeds
            .find(&server_id, &network, now, REMEMBERED_PLAYING_SECS)
    }

    /// Whether the active server answers at all, whatever it answers: asked
    /// when a player has waited long enough to wonder, to tell a server that
    /// is gone from a link that is slow. Given five seconds.
    pub async fn is_server_reachable(&self) -> bool {
        let limit = std::time::Duration::from_millis(ASK_SERVER_MS);
        match tokio::time::timeout(limit, self.health()).await {
            Ok(Ok(_)) => true,
            Ok(Err(error)) => !matches!(error, BeamError::Network { .. }),
            Err(_elapsed) => false,
        }
    }

    /// Choose a source for a title, given the device profile, a policy and the
    /// speed of the link ([`Self::link_speed`]), where it is known.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::NotFound`] when nothing can play here, its detail
    /// the first rejected source's reason, and [`BeamError::BadRequest`]
    /// before the device profile has been set. Otherwise it fails as
    /// [`Self::media_sources`] does.
    pub async fn select_playback_source(
        &self,
        media_id: String,
        policy: QualityPolicy,
        link_bps: Option<u64>,
    ) -> Result<SourceSelection, BeamError> {
        let sources = self.media_sources(media_id).await?;
        let profile = self.require_device_profile()?;

        crate::capability::select_source(&sources, &profile, &policy, link_bps).map_err(
            |rejections| {
                let detail = rejections.first().map_or_else(
                    || "This title has no playable files".to_owned(),
                    |first| first.detail.clone(),
                );
                BeamError::NotFound {
                    detail,
                    code: ABOUT_BLANK.to_owned(),
                }
            },
        )
    }

    /// A smaller file of the same title to fall back to, after the platform's
    /// [`RebufferMonitor`] judged rebuffering on `current_file_id` sustained.
    ///
    /// `None` means there is nothing smaller this device can play, which is
    /// an answer rather than a failure: playback continues on the current
    /// file. See [`crate::capability::select_downgrade`] for how it chooses.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::BadRequest`] before the device profile has been
    /// set. Otherwise it fails as [`Self::media_sources`] does.
    pub async fn select_downgrade_source(
        &self,
        media_id: String,
        current_file_id: String,
    ) -> Result<Option<SourceSelection>, BeamError> {
        let sources = self.media_sources(media_id).await?;
        let profile = self.require_device_profile()?;
        Ok(crate::capability::select_downgrade(
            &sources,
            &current_file_id,
            &profile,
        ))
    }

    /// Everything the platform player needs to stream a file itself.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::NoActiveServer`] when no server is selected,
    /// [`BeamError::Unauthenticated`] when there is no session,
    /// [`BeamError::BadRequest`] when `file_id` is not a UUID, and
    /// [`BeamError::InvalidServerUrl`] when the stream URL cannot be built on
    /// the server's origin.
    pub fn playback_config(&self, file_id: String) -> Result<PlaybackHttpConfig, BeamError> {
        let server = self.server_http_config()?;
        let ServerHttpConfig {
            base_url: _,
            headers,
            trusted_fingerprints,
            host,
            client_certificate_alias,
            client_certificate_needs_tls12,
        } = server;

        // Built by hand, because `build.rs` omits the delivery operations from
        // the generated client -- the platform player sends this one itself
        // -- so there is no URL accessor to name it with. Where the title's sources
        // are known, `playback_plan` takes each part's `stream_url` from them
        // instead.
        //
        // Validated first, like every other path identifier: interpolated
        // unchecked, an id holding `/`, `?` or `..` would name some other
        // resource on the server's origin and hand it the session cookie.
        let file_id = parse_uuid("file_id", &file_id)?;
        let server_id = self.require_active()?;
        let url = self.with_context(&server_id, |context| {
            context
                .record
                .absolute_url(&format!("/v1/files/{file_id}/stream"))
        })??;

        Ok(PlaybackHttpConfig {
            url,
            headers,
            trusted_fingerprints,
            pinned_host: host,
            client_certificate_alias,
            client_certificate_needs_tls12,
        })
    }

    /// Everything the platform player needs to play `file_id` with the rest
    /// of its source: every part, in order, and which to start in.
    ///
    /// `title_id` is the movie or episode the file belongs to, which is where
    /// its source -- and so its parts -- are listed. Without one, when the
    /// lookup fails or takes longer than three seconds, or when it does not
    /// list the file, the plan is the download that holds the file: every
    /// part it was given when it was queued, with their subtitle files, and
    /// the credential of the server it came from. Where nothing downloaded
    /// holds the file, the plan is the file alone. A failed lookup must not
    /// stop a file that would play from playing.
    ///
    /// # Errors
    ///
    /// As [`Self::playback_config`]; without a session, a download is planned
    /// by [`Self::downloaded_playback_plan`]. A failed or slow source lookup
    /// is not an error.
    pub async fn playback_plan(
        &self,
        title_id: Option<String>,
        file_id: String,
    ) -> Result<PlaybackPlan, BeamError> {
        let single_url = self.playback_config(file_id.clone())?.url;
        let server = self.server_http_config()?;
        let server_id = self.require_active()?;

        let sources = match title_id {
            Some(title_id) => {
                let lookup = self.media_sources(title_id);
                match tokio::time::timeout(PLAYBACK_PLAN_LOOKUP_TIMEOUT, lookup).await {
                    Ok(Ok(sources)) => sources,
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "planning without the server: the source could not be listed");
                        Vec::new()
                    }
                    Err(_elapsed) => {
                        tracing::warn!(
                            timeout_secs = PLAYBACK_PLAN_LOOKUP_TIMEOUT.as_secs(),
                            "planning without the server: listing the source timed out"
                        );
                        Vec::new()
                    }
                }
            }
            None => Vec::new(),
        };

        let held = if sources.iter().any(|source| source.contains_file(&file_id)) {
            None
        } else {
            // Records that cannot be read plan nothing, as if there were none.
            self.download_parts(&file_id).await.unwrap_or_else(|error| {
                tracing::warn!(%error, "planning without the downloads: they could not be read");
                None
            })
        };
        Ok(match held {
            // The lookup may have withdrawn this server's session. The one it
            // was asked with is kept, so a part that is not on the device is
            // refused as expired rather than as untrusted.
            Some((from, parts, start)) if from == server_id => plan_over(server, parts, start),
            Some((from, parts, start)) => plan_over(self.download_http_config(&from), parts, start),
            None => {
                let (parts, start) = plan_parts(&sources, &file_id, single_url);
                plan_over(server, parts, start)
            }
        })
    }

    /// The plan of the download holding `file_id`, from its record alone:
    /// every part in order, starting in `file_id`, each with its downloaded
    /// subtitle files. `None` when no download holds the file.
    ///
    /// For when [`Self::playback_plan`] cannot answer: signed out, the
    /// session expired, or no server. It asks nothing of a server and needs
    /// no session. The credential is that of the server the download came
    /// from where there is one, and otherwise empty.
    ///
    /// The record says what the download is made of. Whether each item is on
    /// the device is the platform's to check, since it holds the bytes.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::Storage`] when the records cannot be read.
    pub async fn downloaded_playback_plan(
        &self,
        file_id: String,
    ) -> Result<Option<PlaybackPlan>, BeamError> {
        Ok(self
            .download_parts(&file_id)
            .await?
            .map(|(from, parts, start)| plan_over(self.download_http_config(&from), parts, start)))
    }

    /// The credential and trust decision for the active server.
    ///
    /// Separate from [`Self::playback_config`] because Media3's download
    /// manager is constructed once with a single data-source factory, long
    /// before any particular file is chosen.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::NoActiveServer`] when no server is selected, and
    /// [`BeamError::Unauthenticated`] when there is no session.
    pub fn server_http_config(&self) -> Result<ServerHttpConfig, BeamError> {
        let server_id = self.require_active()?;
        self.server_http_config_for(server_id)
    }

    /// The credential and trust decision for one known server, active or not.
    ///
    /// A download outlives the moment it was queued: the viewer can switch
    /// to another server while it is still transferring, and its remaining
    /// requests still go to the server it came from, so they need that
    /// server's own session and pins rather than the active server's.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::UnknownServer`] when `server_id` is not
    /// registered, and [`BeamError::Unauthenticated`] when that server has no
    /// session.
    pub fn server_http_config_for(&self, server_id: String) -> Result<ServerHttpConfig, BeamError> {
        let servers = self.servers.read().expect("servers lock");
        let context = servers.get(&server_id).ok_or(BeamError::UnknownServer {
            server_id: server_id.clone(),
        })?;

        let cookie = context.cookie.get().ok_or(BeamError::Unauthenticated)?;
        let cookie = cookie.expose_secret();

        let mut headers = HashMap::new();
        headers.insert(
            "Cookie".to_owned(),
            format!("{}={cookie}", crate::transport::SESSION_COOKIE),
        );

        Ok(ServerHttpConfig {
            base_url: context.record.base_url.clone(),
            headers,
            trusted_fingerprints: context.record.trusted_fingerprints.clone(),
            host: context.record.host(),
            client_certificate_alias: context.record.client_certificate_alias.clone(),
            client_certificate_needs_tls12: context.record.client_certificate_needs_tls12(),
        })
    }
}

/// `parts` as a plan, fetched with what `server` asks for.
fn plan_over(
    server: ServerHttpConfig,
    parts: Vec<PlaybackPart>,
    start_part_index: u32,
) -> PlaybackPlan {
    let ServerHttpConfig {
        base_url,
        headers,
        trusted_fingerprints,
        host,
        client_certificate_alias,
        client_certificate_needs_tls12,
    } = server;
    PlaybackPlan {
        parts,
        start_part_index,
        headers,
        trusted_fingerprints,
        pinned_host: host,
        base_url,
        client_certificate_alias,
        client_certificate_needs_tls12,
    }
}

impl BeamClient {
    /// The speed of the link, by link probes that grow until one can be timed.
    async fn probe_link_speed(&self, server_id: &str) -> Option<u64> {
        let client = self.client_for(server_id).ok()?;
        let mut speed = None;
        let mut arrivals = Vec::new();
        let read = async {
            for bytes in PROBE_STEPS {
                arrivals.clear();
                let params = crate::api::ProbeLinkParams { bytes: Some(bytes) };
                let answer = self.send(server_id, client.probe_link_stream(params)).await;
                let mut body = match answer {
                    Ok(answer) => answer.into_inner(),
                    Err(error) => {
                        tracing::info!(%error, "the link could not be measured");
                        return;
                    }
                };
                let mut bytes = 0;
                // A link that breaks has shown its speed up to there.
                while let Some(Ok(piece)) = body.next().await {
                    bytes += piece.len() as u64;
                    arrivals.push(Arrival {
                        at_ms: self.clock.monotonic_ms(),
                        bytes,
                    });
                }
                if is_timed(&arrivals) {
                    return;
                }
                speed = measured_bps(&arrivals).or(speed);
            }
        };
        let limit = std::time::Duration::from_millis(PROBE_MS);
        // Running out of time is how a slow link is measured.
        let _ = tokio::time::timeout(limit, read).await;
        measured_bps(&arrivals).or(speed)
    }

    /// The download with `file_id` among its parts, from whichever server:
    /// that server, the parts to queue, and which of them `file_id` is.
    async fn download_parts(
        &self,
        file_id: &str,
    ) -> Result<Option<(String, Vec<PlaybackPart>, u32)>, StorageError> {
        Ok(self.downloads.all().await?.into_iter().find_map(|held| {
            let (parts, start) = held.plan.playback_parts(file_id)?;
            Some((held.plan.server_id, parts, start))
        }))
    }

    /// The credential for the server a download came from, or an empty one
    /// where it has no session: a complete download asks nothing of it.
    fn download_http_config(&self, server_id: &str) -> ServerHttpConfig {
        self.server_http_config_for(server_id.to_owned())
            .unwrap_or_else(|_signed_out| ServerHttpConfig {
                base_url: String::new(),
                headers: HashMap::new(),
                trusted_fingerprints: Vec::new(),
                host: String::new(),
                client_certificate_alias: None,
                client_certificate_needs_tls12: false,
            })
    }

    fn require_device_profile(&self) -> Result<DeviceProfile, BeamError> {
        self.device_profile
            .read()
            .expect("profile lock")
            .clone()
            .ok_or_else(|| BeamError::BadRequest {
                detail: "the device profile has not been set".to_owned(),
                // Refused here, so there is no server type to carry.
                code: ABOUT_BLANK.to_owned(),
            })
    }
}
