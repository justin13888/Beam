//! What an administrator should attend to (issue #692): each thing wrong with
//! this server now, why it matters, and where to read how to fix it.
//!
//! Every entry is worked out when asked for, from the configuration and what
//! the rest of the server already knows, so one goes away when its cause does.
//! None holds a path, an address or the value of a setting.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::fs::{Access, access};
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

/// How long the library folders may take to answer, all of them together. A network mount whose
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
    /// Not there, or not one Beam may list and look into.
    Missing,
    Writable,
    ReadOnly,
}

impl Folder {
    fn of(root: &Path) -> Self {
        let is_folder = std::fs::metadata(root).is_ok_and(|metadata| metadata.is_dir());
        if !is_folder || access(root, Access::READ_OK | Access::EXEC_OK).is_err() {
            Self::Missing
        } else if access(root, Access::WRITE_OK).is_ok() {
            Self::Writable
        } else {
            Self::ReadOnly
        }
    }
}

/// What `look` says of each of `roots`, in their order.
async fn look_at<F>(roots: Vec<PathBuf>, look: F) -> Vec<Folder>
where
    F: Fn(&Path) -> Folder + Copy + Send + 'static,
{
    // Every look starts, and its time with it, before the first is awaited, so
    // several folders on one dead mount cost one timeout and not one each.
    let looks: Vec<_> = roots
        .into_iter()
        .map(|root| {
            let look = tokio::task::spawn_blocking(move || look(&root));
            tokio::time::timeout(FOLDER_TIMEOUT, look)
        })
        .collect();
    let mut folders = Vec::with_capacity(looks.len());
    for look in looks {
        folders.push(match look.await {
            Ok(Ok(folder)) => folder,
            // It does not answer, which is as good as gone.
            Ok(Err(_)) | Err(_) => Folder::Missing,
        });
    }
    folders
}

async fn libraries(state: &AppState) -> Result<Vec<AdminProblem>, DbErr> {
    let libraries = state.services.library_repo.find_all().await?;
    let (names, roots): (Vec<_>, Vec<_>) = libraries
        .into_iter()
        .map(|library| (library.name, library.root_path))
        .unzip();
    let folders = look_at(roots, Folder::of).await;
    let mut found = Vec::new();
    for (name, folder) in names.into_iter().zip(folders) {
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
