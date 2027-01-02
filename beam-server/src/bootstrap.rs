//! The decisions the process entry point makes before it starts serving.
//!
//! `main.rs` used to hold these inline, which made them unreachable from any
//! test: the cookie-security gate that refuses to start, and the CORS handler
//! every response passes through. Both are policy, and both are the kind of
//! thing that is only noticed when it is wrong in production.

use std::collections::HashSet;
use std::sync::Arc;

use beam_auth::utils::repository::UserRepository;
use beam_domain::repositories::{MovieRepository, ShowRepository};
use beam_index::repositories::{
    SqlLinkNonceRepository, SqlStacksLinkRepository, SqlWatchStateRepository,
    SqlWatchSyncRepository,
};
use kynos::middleware::cors::Cors;
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use thiserror::Error;
use tracing::{error, info, warn};

use crate::config::{ConfigError, CookieSecurityVerdict, ServerConfig};
use crate::services::library::{LibraryDeclared, LibraryError, LibraryService};
use crate::services::sources::SourceCatalog;
use crate::services::stacks_link::StacksRepositories;

/// What the startup cookie-security gate decided.
#[derive(Debug, PartialEq, Eq)]
pub enum StartupGate {
    /// Start normally.
    Proceed,
    /// Start, but log this warning first.
    ProceedWithWarning(String),
}

/// Refuse to start on a cookie configuration that would ship a session cookie
/// without `Secure` on what looks like an HTTPS deployment.
///
/// An explicit `BEAM_COOKIE_SECURE=false` is honoured (with a warning) --
/// somebody who set it deliberately may have a topology that needs it. An
/// *implicit* insecure resolution alongside HTTPS-looking origins is a
/// misconfiguration and stops the process, because on a headless server a
/// warning in a log nobody reads is not a control.
pub fn check_cookie_security(config: &ServerConfig) -> Result<StartupGate, String> {
    match config.cookie_security_verdict() {
        CookieSecurityVerdict::Ok => Ok(StartupGate::Proceed),
        CookieSecurityVerdict::WarnExplicitInsecure => Ok(StartupGate::ProceedWithWarning(
            "BEAM_COOKIE_SECURE=false was set explicitly while BEAM_WEB_URL/\
             BEAM_EXTRA_ALLOWED_ORIGINS suggest an HTTPS deployment -- the session \
             cookie will be issued without the Secure flag. Only keep this override \
             if you understand why your topology needs it."
                .to_string(),
        )),
        CookieSecurityVerdict::ErrLikelyMisconfigured => Err(format!(
            "cookie security misconfiguration: cookies resolved to Secure=false (from \
             BEAM_SERVER_URL={:?}) while BEAM_WEB_URL/BEAM_EXTRA_ALLOWED_ORIGINS suggest an \
             HTTPS deployment. The session cookie would ship without the Secure flag on \
             what looks like a production HTTPS site. Set BEAM_SERVER_URL to the \
             externally-visible HTTPS URL, or set BEAM_COOKIE_SECURE=true (or =false to \
             explicitly accept insecure cookies).",
            config.server_url
        )),
    }
}

/// `scheme://host[:port]` of an `http`/`https` URL with a host, or `None`
/// for anything else. The one parse both validation and redaction use, so a
/// URL the server accepts is always one it can print safely.
pub(crate) fn url_origin(raw: &str) -> Option<String> {
    let uri: http::Uri = raw.parse().ok()?;
    let scheme = uri.scheme_str()?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = uri.host().filter(|host| !host.is_empty())?;
    Some(match uri.port_u16() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// The origin the setting `name` holds, without a trailing `/`.
///
/// The OIDC redirect URI, the post-login redirect and the allowed-origin list
/// are each this value with a path appended or compared to an `Origin` header.
/// A trailing slash would register `https://host//v1/auth/callback`, which an
/// IdP refuses, so it is dropped. A path is refused rather than dropped: the
/// server and the web client are served at the root of their origin, and
/// ignoring the path would only move the failure to the first sign-in.
pub(crate) fn origin_setting(name: &str, raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim().trim_end_matches('/');
    url_origin(trimmed)
        // Anything beyond the origin -- a path, query, fragment or user --
        // is what makes the two differ.
        .filter(|origin| origin.eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| {
            ConfigError::InvalidValue(
                name.to_owned(),
                "must be an http or https origin with no path, such as https://beam.example.com"
                    .to_owned(),
            )
        })
}

/// What the two telemetry services are configured with.
impl ServerConfig {
    /// What the anonymous library report is scheduled with (issue #93): the
    /// collector, its printable origin, and where deliveries are recorded --
    /// `BEAM_DATA_DIR/telemetry/library-report.json`.
    pub fn library_report_config(&self) -> crate::services::telemetry::LibraryReportConfig {
        crate::services::telemetry::LibraryReportConfig {
            destination: self.telemetry_url.clone(),
            destination_origin: self.telemetry_url.as_deref().and_then(url_origin),
            state_path: self.data_dir.join("telemetry").join("library-report.json"),
            server_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// What the playback telemetry service is configured with (issue #143).
    pub fn playback_telemetry_config(
        &self,
    ) -> crate::services::playback_telemetry::PlaybackTelemetryConfig {
        crate::services::playback_telemetry::PlaybackTelemetryConfig {
            enabled: self.playback_telemetry_enabled,
            retention_days: self.playback_telemetry_retention_days,
        }
    }
}

/// Environment variables Beam no longer reads, and what replaced each.
const RETIRED_ENV_VARS: &[(&str, &str)] = &[(
    "BEAM_HASH_UNKNOWN_FILES",
    "only video files are indexed now, and every one of them is hashed; \
     subtitles, artwork and other files are no longer given rows (issue #182)",
)];

/// A warning for each retired variable `is_set` reports as still set, so an
/// operator whose deployment still sets one learns it does nothing rather than
/// assuming it still takes effect. Never fatal: the variable is harmless.
pub fn retired_env_warnings(is_set: impl Fn(&str) -> bool) -> Vec<String> {
    RETIRED_ENV_VARS
        .iter()
        .filter(|(name, _)| is_set(name))
        .map(|(name, replacement)| {
            format!("{name} is set but no longer has any effect: {replacement}")
        })
        .collect()
}

/// The browser origins Beam trusts: `BEAM_WEB_URL`, `BEAM_SERVER_URL`, and
/// each entry of `BEAM_EXTRA_ALLOWED_ORIGINS`.
///
/// One list for both halves of the cross-origin control. The CORS policy lets
/// these origins *read* a credentialed response, and
/// `middleware::EnforceSameOrigin` lets them *write*; deriving both from this
/// type is what keeps an origin from being trusted for one and not the other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowedOrigins(Vec<String>);

impl AllowedOrigins {
    /// No origin at all: every cross-origin browser request is refused.
    ///
    /// What a router built without a configuration gets -- the OpenAPI export
    /// and the route-level tests, none of which send an `Origin`.
    pub fn none() -> Self {
        Self::default()
    }

    /// The origins `config` names, each with any trailing `/` removed, since
    /// an `Origin` header never carries one.
    pub fn from_config(config: &ServerConfig) -> Self {
        let extra = config.extra_allowed_origins.as_deref().unwrap_or_default();
        let origins = [config.web_url.as_str(), config.server_url.as_str()]
            .into_iter()
            .chain(extra.split(','))
            .map(|origin| origin.trim().trim_end_matches('/').to_owned())
            // An unset `web_url` is empty until the configuration is
            // normalised, as is a stray comma's entry.
            .filter(|origin| !origin.is_empty())
            .collect();
        Self(origins)
    }

    /// Whether `origin` (`scheme://host[:port]`) is one of these.
    ///
    /// Compares ASCII case-insensitively, exactly as Kynos's CORS policy does
    /// when it decides a read: scheme and host are case-insensitive, and a
    /// stricter comparison here would let a configured origin with an
    /// uppercase letter read with credentials but be refused every write.
    pub fn contains(&self, origin: &str) -> bool {
        self.0
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(origin))
    }
}

/// The CORS policy every `/v1` response passes through.
///
/// Credentials are allowed, because the web client authenticates with the
/// session cookie, so the origins are an allow-list: only the ones
/// `origins` names get `Access-Control-Allow-Origin` back, and a browser on
/// any other origin cannot read the response. This used to mirror every
/// origin on the grounds that `EnforceSameOrigin` rejects cross-origin
/// writes -- but that check never looks at a safe method, so any site whose
/// requests carry the cookie (a same-site sibling, under `SameSite=Lax`) could
/// read `GET /v1/me`, `/v1/sessions` and the library (issue #348).
///
/// A request with no `Origin` -- a native client, curl, a same-origin `GET` --
/// is not a CORS request and is unaffected.
///
/// The advertised methods are not listed here. Kynos derives them from the
/// operations declared on the matched path, so preflight and the description
/// cannot disagree. The hand-written list this replaced was already wrong: it
/// named GET, POST, PUT, DELETE and OPTIONS but not PATCH, which
/// `/v1/admin/users/{id}` has used since issue #85.
pub fn cors_policy(origins: &AllowedOrigins) -> Cors {
    Cors::new()
        .allow_origins(origins.0.clone())
        .allow_headers([
            "authorization",
            "content-type",
            "accept",
            "x-requested-with",
            // Range requests are how the player seeks; without this the
            // browser drops the header and every seek re-downloads.
            "range",
        ])
        .expose_headers(["accept-ranges", "content-length", "content-range"])
        .allow_credentials()
        // Cache the preflight for 1 hour to reduce noise.
        .max_age(std::time::Duration::from_secs(3600))
}

/// The response headers an operator may have Beam send itself rather than
/// leave to the reverse proxy (issue #526). Both are off by default: a proxy
/// that already sends them is the usual deployment, and a second copy of a
/// policy is one more to keep in agreement.
///
/// Nested in [`ServerConfig`] as `response_headers`; read on every request by
/// `middleware::ResponseHeaders`. Neither changes the OpenAPI document, which
/// may not depend on configuration (ADR-0010).
#[derive(Clone, Debug, confique::Config)]
pub struct ResponseHeaderConfig {
    /// `Strict-Transport-Security`'s `max-age`, in seconds. Unset -- the
    /// default -- sends no such header; `0` tells a browser to forget an
    /// earlier policy (RFC 6797 section 6.1.1).
    #[config(env = "BEAM_HSTS_MAX_AGE_SECS")]
    pub hsts_max_age_secs: Option<u64>,

    /// Whether the policy covers every subdomain too (`includeSubDomains`).
    /// Needs `BEAM_HSTS_MAX_AGE_SECS`.
    #[config(env = "BEAM_HSTS_INCLUDE_SUBDOMAINS", default = false)]
    pub hsts_include_subdomains: bool,

    /// A `Content-Security-Policy` for every response the server sends, as
    /// one header value. Empty -- the default -- sends none.
    #[config(
        env = "BEAM_CONTENT_SECURITY_POLICY",
        parse_env = parse_content_security_policy,
        default = ""
    )]
    pub content_security_policy: ContentSecurityPolicy,
}

impl ResponseHeaderConfig {
    /// Refuses `BEAM_HSTS_INCLUDE_SUBDOMAINS` without a `max-age` to apply it
    /// to: an operator who set it meant to send a policy, and none is sent.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.hsts_include_subdomains && self.hsts_max_age_secs.is_none() {
            return Err(ConfigError::InvalidValue(
                "BEAM_HSTS_INCLUDE_SUBDOMAINS".to_owned(),
                "requires BEAM_HSTS_MAX_AGE_SECS to also be set".to_owned(),
            ));
        }
        Ok(())
    }

    /// The `Strict-Transport-Security` value configured, if any, with its
    /// directives in the order RFC 6797 section 6.2 writes them.
    pub fn strict_transport_security(&self) -> Option<String> {
        let max_age = self.hsts_max_age_secs?;
        Some(if self.hsts_include_subdomains {
            format!("max-age={max_age}; includeSubDomains")
        } else {
            format!("max-age={max_age}")
        })
    }
}

/// A configured `Content-Security-Policy`, or none.
///
/// Checked at startup to be something a header can carry -- no line break or
/// other control character -- so a policy that could never be sent stops the
/// server instead of failing every response.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct ContentSecurityPolicy(Option<String>);

impl ContentSecurityPolicy {
    /// The policy to send, or `None` when none is configured.
    pub fn value(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

/// Why `BEAM_CONTENT_SECURITY_POLICY` cannot be sent.
#[derive(Debug, Error)]
#[error("must be a single header value, with no line break or other control character")]
pub struct InvalidContentSecurityPolicy;

impl TryFrom<String> for ContentSecurityPolicy {
    type Error = InvalidContentSecurityPolicy;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        parse_content_security_policy(&raw)
    }
}

/// Parse `BEAM_CONTENT_SECURITY_POLICY`: blank is none, as for every other
/// optional setting; anything else is sent as written, trimmed.
pub fn parse_content_security_policy(
    raw: &str,
) -> Result<ContentSecurityPolicy, InvalidContentSecurityPolicy> {
    let policy = raw.trim();
    if policy.is_empty() {
        return Ok(ContentSecurityPolicy(None));
    }
    // A header value is visible ASCII, spaces and tabs (RFC 9110 section 5.5).
    if !policy
        .bytes()
        .all(|byte| byte == b' ' || byte == b'\t' || byte.is_ascii_graphic())
    {
        return Err(InvalidContentSecurityPolicy);
    }
    Ok(ContentSecurityPolicy(Some(policy.to_owned())))
}

/// One library the deployment declares in `BEAM_LIBRARIES` (issue #455): a
/// name, and a root that is absolute or relative to `BEAM_VIDEO_DIR`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryDeclaration {
    pub name: String,
    pub path: String,
}

/// Why `BEAM_LIBRARIES` cannot be read.
#[derive(Debug, Error)]
pub enum LibraryDeclarationError {
    #[error("must be a JSON array of {{\"name\", \"path\"}} objects: {0}")]
    Json(#[from] serde_json::Error),
    #[error("library {0} has an empty name")]
    EmptyName(usize),
    #[error("library {0:?} has an empty path")]
    EmptyPath(String),
    #[error("library {0:?} is declared twice")]
    DuplicateName(String),
    #[error("path {0:?} is declared for two libraries")]
    DuplicatePath(String),
}

/// Parse `BEAM_LIBRARIES`: a JSON array of `{"name", "path"}` objects, or
/// nothing at all when the value is blank.
///
/// Names are trimmed. Two declarations may not share a name or a path string:
/// the second could only ever be skipped, which is a mistake in the
/// declaration rather than something to apply.
///
/// Paths are compared as written, not as resolved: `BEAM_VIDEO_DIR` is not
/// known here, and only the filesystem can say whether two spellings
/// (`movies` and `/videos/movies`, or a symlink) name one root. Two spellings
/// of one root are therefore caught at boot instead, where
/// [`LibraryService::declare_library`] resolves each root: the second is
/// reported already stored under the first's name and changes nothing.
pub fn parse_library_declarations(
    raw: &str,
) -> Result<Vec<LibraryDeclaration>, LibraryDeclarationError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let declared: Vec<LibraryDeclaration> = serde_json::from_str(raw)?;
    let mut names = HashSet::new();
    let mut paths = HashSet::new();
    declared
        .into_iter()
        .enumerate()
        .map(|(index, LibraryDeclaration { name, path })| {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err(LibraryDeclarationError::EmptyName(index));
            }
            if path.trim().is_empty() {
                return Err(LibraryDeclarationError::EmptyPath(name));
            }
            if !names.insert(name.clone()) {
                return Err(LibraryDeclarationError::DuplicateName(name));
            }
            if !paths.insert(path.clone()) {
                return Err(LibraryDeclarationError::DuplicatePath(path));
            }
            Ok(LibraryDeclaration { name, path })
        })
        .collect()
}

/// What became of one declared library at boot.
#[derive(Debug)]
pub struct DeclarationReport {
    pub name: String,
    pub outcome: Result<LibraryDeclared, LibraryError>,
}

/// Create every declared library that is not stored yet, in order, through
/// the same validation an administrator's request goes through.
///
/// Runs before the background indexer starts, whose startup pass then
/// watches and scans each library created here. A declaration that cannot be
/// applied -- its root missing, outside `BEAM_VIDEO_DIR`, or overlapping a
/// library or the data directory -- is logged as an error and the boot goes
/// on: the stored libraries are unaffected, and a server refusing to start
/// over one mount would take every other library down with it.
pub async fn declare_libraries(
    service: &dyn LibraryService,
    declarations: &[LibraryDeclaration],
) -> Vec<DeclarationReport> {
    let mut reports = Vec::with_capacity(declarations.len());
    for LibraryDeclaration { name, path } in declarations {
        let outcome = service.declare_library(name.clone(), path.clone()).await;
        match &outcome {
            Ok(LibraryDeclared::Created(library)) => {
                info!(library_id = %library.id, "Created declared library '{name}'");
            }
            Ok(LibraryDeclared::AlreadyStored { stored_name }) => {
                info!("Declared library '{name}' is already stored as '{stored_name}'");
            }
            Ok(LibraryDeclared::NameTaken) => warn!(
                "Declared library '{name}' was not created: a library at another root \
                 already has that name, and Beam never moves a stored library"
            ),
            Err(e) => error!(path = %path, "Declared library '{name}' was not created: {e}"),
        }
        reports.push(DeclarationReport {
            name: name.clone(),
            outcome,
        });
    }
    reports
}

/// The stores behind the link to a Stacks server.
pub(crate) fn stacks_repositories(
    db: &Arc<DatabaseConnection>,
    users: &Arc<dyn UserRepository>,
    movies: &Arc<dyn MovieRepository>,
    shows: &Arc<dyn ShowRepository>,
    sources: &Arc<SourceCatalog>,
) -> StacksRepositories {
    StacksRepositories {
        nonces: Arc::new(SqlLinkNonceRepository::new(db.clone())),
        links: Arc::new(SqlStacksLinkRepository::new(db.clone())),
        sync: Arc::new(SqlWatchSyncRepository::new(db.clone())),
        users: users.clone(),
        movies: movies.clone(),
        shows: shows.clone(),
        watch: Arc::new(SqlWatchStateRepository::new(db.clone())),
        sources: sources.clone(),
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod bootstrap_tests;
