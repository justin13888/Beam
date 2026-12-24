//! Asking a server whether it can be reached at all, and the TLS client
//! certificate some will not be reached without.

use super::BeamClient;
use crate::client_auth::prove;
use crate::clock::SystemClock;
use crate::error::BeamError;
use crate::ports::kv::KeyValueStore;
use crate::ports::platform_tls::{ClientKeyScheme, PlatformTls, PlatformTlsError};
use crate::servers::ServerRecord;
use crate::transport::{FailureKind, TransportFailure, with_problem};
use crate::trust::ClientCertificateProblem;
use std::sync::Arc;

/// How long [`BeamClient::probe_server`] waits for an answer.
///
/// The person is looking at "Connecting", and the shared HTTP client sets no
/// timeout of its own. Long enough for a server waking its disks behind a slow
/// uplink; far shorter than the minutes the OS takes to give up on an address
/// nothing answers at.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Follow a redirect only while it stays on the server's own origin.
///
/// This client's TLS answers whoever asks for a client certificate, and rustls
/// does not say who is asking. Never dialling anyone else is what keeps the
/// certificate from being shown to a host the person did not choose it for.
/// Nothing is lost: no operation redirects, and a session is bound to one
/// host.
pub(super) fn same_origin_redirects() -> reqwest::redirect::Policy {
    /// What reqwest's own policy allows.
    const MAX_HOPS: usize = 10;

    reqwest::redirect::Policy::custom(|attempt| {
        let leaves = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() != attempt.url().origin());
        if leaves {
            attempt.error("the server redirected to another address")
        } else if attempt.previous().len() > MAX_HOPS {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    })
}

#[uniffi::export(async_runtime = "tokio")]
impl BeamClient {
    /// A core over the platform's storage that also uses the certificates
    /// installed on the device: its authorities to recognise a server behind a
    /// private CA, and its client certificates for a server that asks for one.
    #[uniffi::constructor]
    #[must_use]
    pub fn with_platform_tls(
        storage: Arc<dyn KeyValueStore>,
        tls: Arc<dyn PlatformTls>,
    ) -> Arc<Self> {
        Self::over(storage, Arc::new(SystemClock), Some(tls))
    }

    /// Find out whether a server can be reached, before signing in to it.
    ///
    /// Whatever would stop every later request stops this one first, while
    /// the person is still at the address they typed: a certificate to trust,
    /// a client certificate to choose. Any answer of Beam's own is a yes, its
    /// `503` with a database down included.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::UnknownServer`] if the server is not registered,
    /// [`BeamError::Network`], retryable, when nothing answers within twenty
    /// seconds, and the [request failures](BeamClient#request-failures)
    /// otherwise -- [`BeamError::Protocol`] among them when what answered is
    /// not a Beam server.
    pub async fn probe_server(&self, server_id: String) -> Result<(), BeamError> {
        let client = self.client_for(&server_id)?;
        let asked = tokio::time::timeout(PROBE_TIMEOUT, with_problem(client.get_health())).await;
        let Ok((outcome, problem)) = asked else {
            return Err(BeamError::Network {
                detail: "the server did not answer in time".to_owned(),
                retryable: true,
            });
        };
        let failure = match outcome {
            Ok(_) | Err(crate::api::Error::Api(_)) => return Ok(()),
            Err(error) => TransportFailure::of(&error, problem),
        };
        if matches!(failure.kind, FailureKind::Answered(_)) && failure.problem.is_some() {
            return Ok(());
        }
        Err(self.fail(&server_id, &failure).await)
    }

    /// Use the client certificate the platform knows as `alias` for a server
    /// from now on, or none.
    ///
    /// The certificate is tried before it is kept: the platform is asked to
    /// sign with it every way TLS might ask for. Which worked is kept beside
    /// the alias, so a key that cannot sign for TLS 1.3 is offered over 1.2.
    /// The server's connections are remade, and its session kept.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::ClientCertificateRejected`] when the device cannot
    /// use the certificate, leaving the server as it was,
    /// [`BeamError::UnknownServer`] when it is not registered,
    /// [`BeamError::Storage`] when the choice cannot be persisted, and
    /// [`BeamError::Network`], not retryable, when the rebuilt HTTP client
    /// cannot be built.
    pub async fn set_client_certificate(
        &self,
        server_id: String,
        alias: Option<String>,
    ) -> Result<(), BeamError> {
        let host = self.with_context(&server_id, |context| context.record.host())?;
        let schemes = match &alias {
            Some(alias) => self.prove_client_certificate(alias.clone(), host).await?,
            None => Vec::new(),
        };
        self.reinstall(&server_id, |record: &mut ServerRecord| {
            record.client_certificate_alias = alias;
            record.client_certificate_schemes = schemes;
        })
        .await
    }

    /// The client certificate chosen for a server, by the platform's name for
    /// it.
    ///
    /// # Errors
    ///
    /// Returns [`BeamError::UnknownServer`] when the server is not registered.
    pub fn client_certificate_alias(&self, server_id: String) -> Result<Option<String>, BeamError> {
        self.with_context(&server_id, |context| {
            context.record.client_certificate_alias.clone()
        })
    }
}

impl BeamClient {
    /// [`prove`] on a thread that may block, as the platform's store does.
    async fn prove_client_certificate(
        &self,
        alias: String,
        host: String,
    ) -> Result<Vec<ClientKeyScheme>, BeamError> {
        let platform = self.platform_tls.clone();
        let proven = tokio::task::spawn_blocking(move || {
            let platform = platform.ok_or_else(|| PlatformTlsError::IdentityUnavailable {
                detail: "this platform has none".to_owned(),
            })?;
            prove(platform.as_ref(), &alias)
        })
        .await
        .map_err(|error| PlatformTlsError::Unexpected {
            detail: error.to_string(),
        })
        .flatten();
        proven.map_err(|error| {
            tracing::warn!(%error, "a chosen client certificate cannot be used");
            BeamError::ClientCertificateRejected {
                host,
                reason: ClientCertificateProblem::from(&error),
            }
        })
    }

    /// The error for `failure`, when a client certificate is what it was over.
    pub(super) fn client_certificate_error(
        &self,
        server_id: &str,
        failure: &TransportFailure,
    ) -> Option<BeamError> {
        let now_unix = self.clock.now_unix();
        self.with_context(server_id, |context| {
            let host = context.record.host();
            match failure.kind {
                FailureKind::Answered(status) => {
                    context
                        .auth
                        .refused_answer(&host, status, failure.problem.is_some(), now_unix)
                }
                FailureKind::Unreachable => {
                    context
                        .auth
                        .refused_connection(&host, failure.broken.as_ref(), now_unix)
                }
                FailureKind::NoCredential | FailureKind::Unbuildable | FailureKind::Malformed => {
                    None
                }
            }
        })
        .ok()
        .flatten()
    }
}
