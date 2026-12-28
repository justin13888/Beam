//! What an administrator should attend to (issue #692): each thing wrong with
//! this server now, why it matters, and where to read how to fix it.
//!
//! Every entry is worked out when asked for, from the configuration and what
//! the rest of the server already knows, so one goes away when its cause does.
//! None says more than an administrator may be shown: no path, address,
//! address of a provider, or value of a setting.

use std::path::PathBuf;
use std::time::Duration;

use sea_orm::DbErr;

use crate::config::CookieSecurityVerdict;
use crate::models::enrichment::EnrichmentProviderState;
use crate::models::problems::{AdminProblem, AdminProblemCode, AdminProblemSeverity};
use crate::services::provider_status::provider_statuses;
use crate::state::AppState;

use AdminProblemCode as Code;
use AdminProblemSeverity as Severity;

/// The page every problem links to; each has a section named by its code.
const HELP_BASE: &str = "https://beam.justinchung.net/operate/problems/#";

/// How long the library folders may take to answer. A network mount whose
/// server is gone blocks whoever touches it.
const FOLDER_TIMEOUT: Duration = Duration::from_secs(5);

/// Everything wrong now, the most severe first.
///
/// # Errors
///
/// When the database cannot be read.
pub async fn current(state: &AppState) -> Result<Vec<AdminProblem>, DbErr> {
    let mut found = settings(state);
    found.extend(libraries(state).await?);
    found.extend(metadata(state).await?);
    if state.services.trickplay.is_held_back_by_space() {
        found.push(problem(
            Code::PreviewSpaceLow,
            Severity::Caution,
            None,
            "The disk holding Beam's data is nearly full, so no more scrubbing previews are \
             made. When it fills up, artwork stops being kept too.",
        ));
    }
    if let Some(version) = state.services.release_check.newer() {
        found.push(problem(
            Code::NewerRelease,
            Severity::Notice,
            Some(version.to_string()),
            "A newer release of Beam is out. Releases fix security faults as well as adding \
             features.",
        ));
    }
    found.sort_by_key(|problem| problem.severity);
    Ok(found)
}

fn problem(
    code: Code,
    severity: Severity,
    subject: Option<String>,
    explanation: &str,
) -> AdminProblem {
    AdminProblem {
        code,
        severity,
        subject,
        explanation: explanation.to_owned(),
        help_url: format!("{HELP_BASE}{}", help_section(code)),
    }
}

/// The heading on the help page that describes `code`: its wire name, in the
/// spelling an anchor has.
fn help_section(code: Code) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|name| name.as_str().map(|name| name.replace('_', "-")))
        .unwrap_or_default()
}

/// What the configuration, and the requests that arrive under it, show.
fn settings(state: &AppState) -> Vec<AdminProblem> {
    let config = &state.config;
    let now = state.clock().monotonic();
    let mut found = Vec::new();
    // The same two questions startup asks: a server whose sites are HTTPS
    // refuses to start with these cookies unless it was told to accept them.
    if !config.resolved_cookie_secure() {
        let severity = match config.cookie_security_verdict() {
            CookieSecurityVerdict::Ok => Severity::Caution,
            CookieSecurityVerdict::WarnExplicitInsecure
            | CookieSecurityVerdict::ErrLikelyMisconfigured => Severity::Critical,
        };
        found.push(problem(
            Code::CookiesNotSecure,
            severity,
            None,
            "Session cookies are sent over plain HTTP. Anybody on the network between a \
             browser and Beam can take one and be signed in as its owner.",
        ));
    }
    if state.live.untrusted_proxy.is_recent(now) {
        found.push(problem(
            Code::ProxyNotTrusted,
            Severity::Caution,
            None,
            "Requests arrive through a proxy Beam was not told to trust, so everybody appears \
             to have the proxy's address. They share one sign-in limit, and session and stream \
             lists show the wrong address.",
        ));
    }
    if config.oidc_admin_claim.as_deref().is_none_or(str::is_empty) {
        found.push(problem(
            Code::NoAdminClaim,
            Severity::Critical,
            None,
            "No claim says who is an administrator. You stop being one the next time you sign \
             in, and nobody can become one.",
        ));
    }
    if config.enable_metrics && state.live.public_metrics.is_recent(now) {
        found.push(problem(
            Code::MetricsExposed,
            Severity::Critical,
            None,
            "Somebody read the metrics page from outside your network, or through a proxy, in \
             the last day. It asks for no sign-in and shows what this server is doing.",
        ));
    }
    found
}

/// What a library's folder is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Missing,
    Writable,
    ReadOnly,
}

impl Folder {
    fn of(root: &std::path::Path) -> Self {
        if !std::fs::metadata(root).is_ok_and(|metadata| metadata.is_dir()) {
            Self::Missing
        } else if rustix::fs::access(root, rustix::fs::Access::WRITE_OK).is_ok() {
            Self::Writable
        } else {
            Self::ReadOnly
        }
    }
}

async fn libraries(state: &AppState) -> Result<Vec<AdminProblem>, DbErr> {
    let libraries = state.services.library_repo.find_all().await?;
    let looks = libraries.into_iter().map(|library| async move {
        let root: PathBuf = library.root_path;
        let look = tokio::task::spawn_blocking(move || Folder::of(&root));
        let folder = match tokio::time::timeout(FOLDER_TIMEOUT, look).await {
            Ok(Ok(folder)) => folder,
            // It does not answer, which is as good as gone.
            Ok(Err(_)) | Err(_) => Folder::Missing,
        };
        (library.name, folder)
    });
    let mut found = Vec::new();
    for look in looks {
        let (name, folder) = look.await;
        found.extend(match folder {
            Folder::Missing => Some(problem(
                Code::LibraryMissing,
                Severity::Critical,
                Some(name),
                "This library's folder cannot be read, so nothing in it plays. If it does not \
                 come back, a scan removes its titles after the grace period.",
            )),
            Folder::Writable => Some(problem(
                Code::LibraryWritable,
                Severity::Notice,
                Some(name),
                "Beam can write to this library's folder and never needs to. Read-only, a fault \
                 in Beam could not change or delete your files.",
            )),
            Folder::ReadOnly => None,
        });
    }
    Ok(found)
}

async fn metadata(state: &AppState) -> Result<Vec<AdminProblem>, DbErr> {
    let available = state.services.enrichment_control.available_providers();
    let mut found: Vec<AdminProblem> = provider_statuses(&state.config, &available)
        .into_iter()
        .filter(|status| status.state == EnrichmentProviderState::Unavailable)
        .map(|status| {
            problem(
                Code::MetadataProviderUnavailable,
                Severity::Caution,
                Some(status.provider),
                "This metadata provider is set up but could not be started, so no title is \
                 looked up there. The server's log says why.",
            )
        })
        .collect();
    let failed = state
        .services
        .enrichment_repo
        .count_by_status()
        .await?
        .failed;
    if failed > 0 {
        found.push(problem(
            Code::MetadataFailing,
            Severity::Caution,
            None,
            &format!(
                "Looking up metadata failed for {failed} {}. Artwork and descriptions are \
                 missing until it works.",
                if failed == 1 { "title" } else { "titles" }
            ),
        ));
    }
    Ok(found)
}

#[cfg(test)]
#[path = "problems_tests.rs"]
mod problems_tests;
