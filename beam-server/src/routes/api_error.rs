//! Shared v1 REST conventions: one machine-readable error shape.
//!
//! Before the Kynos migration this module held one of *four* error enums
//! rendering *three* different body shapes (issue #123). Kynos renders every
//! failure -- its own extractor rejections included -- as an RFC 9457 problem
//! document and offers no hook to render a second envelope, so the four
//! collapse into the family below and a client gets one type it can
//! deserialise for any status.
//!
//! The cookie session scheme, and the 401/403/503 it answers with, is
//! [`crate::routes::session_auth`]'s.

use kynos::prelude::*;

/// The base every `type` URI shares.
///
/// Published rather than internal: the whole point of a stable identifier is
/// that a client branches on it, so it belongs to the contract. The trailing
/// `#` is load-bearing -- each code is a fragment on the one error-reference
/// page, so `type` dereferences to the section describing it. Before that it
/// pointed at `/reference/errors/<code>`, a path that has never existed, so
/// every identifier Beam published resolved to a 404.
///
/// Every error enum names it in `#[problem(base = ERROR_BASE)]`, which Kynos
/// accepts as the path to a `const` and joins with each variant's kebab-cased
/// name, so `MediaNotFound` publishes `...#media-not-found`. A variant whose
/// code is not its name declares its own `type`, which wins over the base; that
/// literal still has to start with this constant, and `taxonomy_tests` asserts
/// that every `type` the exported document declares does.
pub const ERROR_BASE: &str = "https://beam.justinchung.net/reference/errors/#";

// ── Server faults ────────────────────────────────────────────────────────────

/// The `detail` of every `500 #internal` problem, whatever caused it.
///
/// Kynos takes `detail` from the error's `Display`, so a variant whose
/// `#[error]` printed its cause put a database driver's message, or a provider's
/// response, on the wire to any signed-in viewer (NFR-108). The cause belongs
/// to the operator, and reaches them through [`ServerFault`]; the client gets
/// the status and the `type`, which is everything it can act on.
pub const INTERNAL_DETAIL: &str = "An internal error occurred.";

/// The `detail` of a `502 #enrichment-provider-error`.
pub const PROVIDER_FAILED_DETAIL: &str = "The metadata provider did not answer.";

/// The `detail` of a `502 #artwork-upstream-failed`.
pub const ARTWORK_UPSTREAM_FAILED_DETAIL: &str = "Failed to fetch artwork";

/// The `detail` of a `503 #oidc-unavailable`.
pub const OIDC_UNAVAILABLE_DETAIL: &str = "The identity provider is unavailable.";

/// The cause of a 5xx problem: recorded for the operator, never sent.
///
/// Every variant holding one names it `#[source]`, and it emits no event of its
/// own: Kynos logs each derived 5xx it sends as one `kynos::error` "operation
/// failed" event carrying the status, the problem `type`, and the error's
/// `source()` chain (getkono/kynos#1179), so this fault's `Display` -- the
/// cause, then where it was built -- reaches the operator in that one event.
/// An event here as well logged every fault twice, the second time with only
/// the fixed sentence.
///
/// The `Display` never reaches `detail`: Kynos takes `detail` from the
/// variant's own `#[error]`, which every holder fixes to a constant sentence
/// rather than formatting its field.
#[derive(Debug)]
pub struct ServerFault {
    cause: String,
    at: &'static std::panic::Location<'static>,
}

impl ServerFault {
    /// A fault caused by `cause`, at the caller's location.
    ///
    /// `#[track_caller]` so the report names the handler that failed rather
    /// than this constructor, which every server fault shares.
    #[track_caller]
    pub fn new(cause: impl std::fmt::Display) -> Self {
        Self {
            cause: cause.to_string(),
            at: std::panic::Location::caller(),
        }
    }

    /// What went wrong, for a caller that converts it into another error type
    /// or a test asserting what was recorded.
    pub fn cause(&self) -> &str {
        &self.cause
    }
}

impl std::fmt::Display for ServerFault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { cause, at } = self;
        write!(formatter, "{cause} (at {at})")
    }
}

impl std::error::Error for ServerFault {}

// ── Errors ───────────────────────────────────────────────────────────────────
//
// Not one enum but a family, one per distinct set of reachable failures. Kynos
// derives an operation's `responses` from its return type, so a shared union
// makes every endpoint advertise every status any of them can produce -- `GET
// /v1/genres` would claim a 416 it cannot reach, and a generated client turns
// that into dead retry logic.
//
// Sharpening the codes made the split load-bearing rather than merely tidy.
// Kynos describes a status by every variant declaring it -- the titles joined,
// the `type` narrowed to their codes -- so a `MutationError` holding both
// `MediaNotFound` and `LibraryNotFound` would tell a client that
// `deleteLibrary` can answer "Media not found". One enum per operation shape is
// what keeps each description true.
//
// The `type` URI is derived, not written out: every enum carries
// `#[problem(base = ERROR_BASE)]`, so a variant's code is its kebab-cased name,
// and the same name in several enums (`Internal` in nearly every one of them)
// is the same code by construction. Renaming a variant therefore renames a
// published identifier, and two guards make that a visible act rather than a
// silent one: the committed `openapi.json` changes, which
// `mise run codegen:openapi:check` refuses until the diff is committed, and
// `taxonomy_tests` fails until the new code has a section on the error
// reference. A variant whose code carries a qualifier its enum already
// supplies -- `LibraryCreateError::PathNotFound` is `library-path-not-found`,
// because codes share one page while variant names are scoped by their enum
// -- keeps an explicit `type`, which wins over the base.
//
// 401 and 403 are almost always absent here: they arrive from `SessionAuth`
// and `AdminAuth` (`session_auth`), which is what makes taking the extractor and documenting the
// requirement one act. The 401 is `about:blank`, which is the right reading of
// RFC 9457 where the status is the whole story. The admin 403 is the one
// refusal with a next step of its own, so it is named: see `session_auth::ADMIN_REQUIRED`.

/// A read whose only failure is infrastructural.
///
/// `GET /v1/genres`, `GET /v1/libraries`, the admin read endpoints, and the
/// three session operations that only ever fail on the store.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum InternalError {
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/media/{id}`. A malformed id is the `Path` extractor's 400: every
/// path id is a `Uuid`, so no route owes a typed problem for one.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaLookupError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/media`: browse and search (issue #187).
///
/// A database failure is a 500, never an empty page: an empty page says the
/// library has nothing matching, which a failed read does not know.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaBrowseError {
    /// `after` or `before` is not a cursor this server issued for the
    /// requested sort.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),

    /// The page parameters mix directions: `first` or `after` with `last` or
    /// `before`. A page size outside 1-100 never reaches this: the query's
    /// schema bounds are refused first, as a `400` with `about:blank`.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),

    /// `query` holds a NUL character, which no title can contain, or
    /// `sort_by=relevance` was asked for with no `query` to rank by.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid search query")]
    InvalidSearchQuery(String),

    /// A filter value no title can match by: a year beyond what the catalogue
    /// stores, a `min_rating` outside 0-10, or a language that is none. Refused
    /// rather than narrowed, so an out-of-range bound can never wrap into one
    /// that matches everything.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid filter")]
    InvalidFilter(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/media/{id}/sources`.
///
/// The 400 below shares one declared response with the `Path` extractor's
/// own, which answers a malformed id.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaSourcesError {
    /// A show has no files of its own; the caller wants an episode id.
    #[error("{0}")]
    #[problem(status = 400, title = "Sources are not available at the show level")]
    SourcesNotAvailableForShow(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/admin/media/{id}/refresh`. A malformed id is the `Path`
/// extractor's 400.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaRefreshError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/enrichment`: the titles by enrichment status (issue #185).
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum EnrichmentListError {
    /// `after` is not a cursor this list issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),

    /// `first` is outside 1-100. Kynos refuses that from the query's schema
    /// bounds first, as a `400` with `about:blank`, so this is the handler's
    /// second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/media/{id}/enrichment` and `DELETE /v1/admin/media/{id}/match`.
/// A malformed id is the `Path` extractor's 400.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaEnrichmentError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/media/{id}/match-candidates`: a live search of the
/// configured providers.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MatchCandidatesError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    /// No metadata provider is configured to search.
    #[error("{0}")]
    #[problem(status = 409, title = "Metadata provider not configured")]
    ProviderNotConfigured(String),

    /// The provider failed to answer: down, rate-limited, or erroring.
    #[error("{}", PROVIDER_FAILED_DETAIL)]
    #[problem(
        status = 502,
        type = "https://beam.justinchung.net/reference/errors/#enrichment-provider-error",
        title = "Metadata provider failed"
    )]
    ProviderError(#[source] ServerFault),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/admin/media/{id}/match`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum FixMatchError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    /// The id is from a provider that is not configured, so no pass could
    /// fetch the title by it.
    #[error("{0}")]
    #[problem(status = 409, title = "Metadata provider not configured")]
    ProviderNotConfigured(String),

    /// Another title is already pinned to the id.
    #[error("{0}")]
    #[problem(status = 409, title = "External id already pinned")]
    ExternalRefTaken(String),

    /// `external_ref` is not a `"provider:id"` any provider issues.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/admin/media/{id}/enrichment/locks`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum FieldLocksError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    /// A listed field is one enrichment never writes on this kind of title
    /// (a show's release date or runtime).
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/admin/libraries/{id}/refresh`. A malformed id is the `Path`
/// extractor's 400.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryRefreshError {
    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// An operation naming one library by id: `GET /v1/libraries/{id}`, its
/// `/files` subresource, and `DELETE /v1/admin/libraries/{id}`. A malformed id
/// is the `Path` extractor's 400.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryRefError {
    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `DELETE /v1/admin/libraries/{id}`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryDeleteError {
    /// The administrator signed in too long ago for this change.
    #[error("{0}")]
    #[problem(status = 403, title = "Recent sign-in required")]
    RecentSignInRequired(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/admin/libraries`. No 404: nothing is looked up by id.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryCreateError {
    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#library-path-not-found",
        title = "Library path not found"
    )]
    PathNotFound(String),

    /// The root escapes the directory Beam is allowed to serve from.
    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#library-path-outside-root",
        title = "Library path is outside the permitted root"
    )]
    PathOutsideRoot(String),

    /// The root is, contains, or lies inside the server's data directory.
    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#library-path-overlaps-data-dir",
        title = "Library path overlaps the data directory"
    )]
    PathOverlapsDataDir(String),

    /// The root is, contains, or lies inside an existing library's root: the
    /// request conflicts with a library that already exists.
    #[error("{0}")]
    #[problem(
        status = 409,
        type = "https://beam.justinchung.net/reference/errors/#library-path-overlaps-library",
        title = "Library path overlaps an existing library"
    )]
    PathOverlapsLibrary(String),

    /// The name is blank or longer than 200 characters, or the root path is
    /// blank: one entry per broken rule, each naming its field.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/admin/libraries/{id}/scan`.
///
/// The path captures a `Uuid`, so a malformed id is the `Path` extractor's
/// own 400 and never reaches the handler.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryScanError {
    /// A library is scanned by one job at a time; the running one can be
    /// followed at `GET /v1/admin/libraries/{id}/scan`.
    #[error("{0}")]
    #[problem(
        status = 409,
        type = "https://beam.justinchung.net/reference/errors/#library-scan-in-progress",
        title = "A scan of this library is already queued or running"
    )]
    ScanInProgress(String),

    #[error("{0}")]
    #[problem(
        status = 400,
        type = "https://beam.justinchung.net/reference/errors/#library-path-not-found",
        title = "Library path not found"
    )]
    PathNotFound(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/libraries/{id}/scan`. A malformed id is the `Path`
/// extractor's 400, as for `scanLibrary`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryScanReadError {
    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),

    /// The library exists but has not been scanned since the server started:
    /// scan jobs are kept in memory only.
    #[error("{0}")]
    #[problem(
        status = 404,
        title = "No scan of this library since the server started"
    )]
    ScanNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PATCH /v1/admin/users/{id}`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum AdminUserError {
    /// An administrator cannot lock themselves out.
    #[error("{0}")]
    #[problem(
        status = 400,
        title = "An administrator cannot disable their own account"
    )]
    CannotDisableSelf(String),

    /// The administrator signed in too long ago for this change.
    #[error("{0}")]
    #[problem(status = 403, title = "Recent sign-in required")]
    RecentSignInRequired(String),

    #[error("{0}")]
    #[problem(status = 404, title = "User not found")]
    UserNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/me/language-preferences` (issue #264).
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LanguagePreferencesUpdateError {
    /// A language names no language Beam can match a track against: one
    /// entry per such language, each naming its place in its list.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/users/{id}/access`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum UserAccessReadError {
    #[error("{0}")]
    #[problem(status = 404, title = "User not found")]
    UserNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/admin/users/{id}/access`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum UserAccessUpdateError {
    /// The administrator signed in too long ago for this change.
    #[error("{0}")]
    #[problem(status = 403, title = "Recent sign-in required")]
    RecentSignInRequired(String),
    #[error("{0}")]
    #[problem(status = 404, title = "User not found")]
    UserNotFound(String),

    /// `library_ids` names a library that does not exist, or is not empty
    /// while `all_libraries` is `true`: one entry per broken rule, each
    /// naming its field.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/files/{file_id}/progress`.
///
/// The path parameter is typed `Uuid`, so a malformed id is Kynos's
/// `PathRejection` rather than anything this type carries.
///
/// A file that belongs to no movie or episode is the same 404 as one that
/// does not exist: there is no title to keep the progress for, and the detail
/// says which.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum ProgressError {
    #[error("{0}")]
    #[problem(status = 404, title = "File not found")]
    FileNotFound(String),
    /// The position is negative or past the end, or the duration is not
    /// positive (issue #188): each broken rule is one entry of `errors`.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET` and `DELETE /v1/media/{id}/progress` (issue #188).
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum TitleProgressError {
    /// A show or a season has no resume position of its own; the caller
    /// wants an episode id.
    #[error("{0}")]
    #[problem(status = 400, title = "Progress is not available at the show level")]
    ProgressNotAvailableForShow(String),
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT` and `DELETE /v1/media/{id}/watched`, `DELETE
/// /v1/continue-watching/{id}`, `GET /v1/episodes/{id}` and `GET
/// /v1/seasons/{id}` (issue #188): an id that names nothing, or a store
/// that failed.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum MediaRefLookupError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/people` (issue #261). A store failure is a 500, never an empty
/// page, as on `GET /v1/media`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum PeopleSearchError {
    /// `after` is not a cursor people search issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),
    /// `first` is outside 1-100. Kynos refuses that from the query's schema
    /// bounds first, as a `400` with `about:blank`, so this is the handler's
    /// second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    /// `query` holds a NUL character, which no name can contain.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid search query")]
    InvalidSearchQuery(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/people/{id}` (issue #261): an id that names no person, or a store
/// that failed.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum PersonLookupError {
    #[error("{0}")]
    #[problem(status = 404, title = "Person not found")]
    PersonNotFound(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/continue-watching`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum ContinueWatchingError {
    /// `first` is outside 1-50. Kynos refuses that from the query's schema
    /// bounds first, as a `400` with `about:blank`, so this is the handler's
    /// second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/history`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum HistoryError {
    /// `after` is not a cursor the history list issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),
    /// `first` is outside 1-100. Kynos refuses that from the query's schema
    /// bounds first, as a `400` with `about:blank`, so this is the handler's
    /// second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/collections` (issue #262). A store failure is a 500, never an
/// empty page.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum CollectionListError {
    /// `after` is not a cursor the collection listing issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),
    /// `first` is outside 1-100: as on `HistoryError`, Kynos's query check
    /// answers first.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/collections/{id}` (issue #262): an id that names no collection
/// any movie is in, or a store that failed.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum CollectionLookupError {
    #[error("{0}")]
    #[problem(status = 404, title = "Collection not found")]
    CollectionNotFound(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/users` and `GET /v1/admin/logs`: the lists paged by an
/// offset inside an opaque cursor (issue #190).
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum AdminListError {
    /// `after` is not a cursor this list issued -- another list's included.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),
    /// `first` is outside the list's bounds. Kynos refuses that from the
    /// query's schema bounds first, as a `400` with `about:blank`, so this is
    /// the handler's second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/libraries/{id}/files` (issue #190). A malformed id is the `Path`
/// extractor's 400.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LibraryFilesError {
    /// `after` is not a cursor this library's file list issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),
    /// `first` is outside 1-500. Kynos refuses that from the query's schema
    /// bounds first, as a `400` with `about:blank`, so this is the handler's
    /// second guard and no request answers it.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),
    #[error("{0}")]
    #[problem(status = 404, title = "Library not found")]
    LibraryNotFound(String),
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/telemetry/playback` (issue #143).
///
/// The 409 is how a client learns to stop reporting: collection is off, and
/// retrying will not turn it on. It is not a 5xx precisely so that a client's
/// transport does not retry it.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum PlaybackTelemetryError {
    #[error("{0}")]
    #[problem(
        status = 409,
        type = "https://beam.justinchung.net/reference/errors/#playback-telemetry-disabled",
        title = "Playback telemetry disabled"
    )]
    Disabled(String),

    /// The body deserialised but broke a rule the server enforces: each
    /// broken rule is one entry of `errors`, at the JSON Pointer of what broke
    /// it -- the shape of RFC 9457's own validation example, and of the 422
    /// Kynos answers when a body does not fit its type.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `GET /v1/admin/telemetry/playback` (issue #143).
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum PlaybackTelemetryReportError {
    /// `from` is after `to`, or the range spans more days than one report
    /// covers.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid date range")]
    InvalidDateRange(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// Byte-range file delivery.
///
/// Three of the statuses these operations answer with are not here, and each
/// absence is deliberate. The 401 and 403 arrive from `SessionAuth` and
/// `EnforceSameOrigin`. The 416 is declared on
/// [`Delivery`](kynos::response::range::served::Delivery) -- the
/// generic delivery type file delivery shares with artwork -- because
/// `Served::deliver` resolves an unsatisfiable range into a problem document
/// and hands it back as an `Ok` delivery -- the handler never sees an error to
/// convert. Variants for all three existed here and nothing constructed them.
///
/// Issue #123 recorded that the Salvo implementation reported a *forbidden*
/// file as 401 on `/v1/files/{id}/stream` and `/download`. That collapse is
/// gone, and so is the case it described: a file resolving outside its library
/// root is refused at registration (`services::library`), not at delivery, so
/// there is no 403 for this type to carry.
///
/// `FileNotFound` is written before `SourceFileMissing` because both are 404s
/// sharing one declared response, and "File not found" is the description that
/// covers the pair. They are separate codes because the operator response
/// differs: one means the catalogue never had the file, the other that the
/// catalogue and the disk have diverged.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum DeliveryError {
    /// An administrator stopped this session on this file. It is refused the
    /// file for ten minutes, since a player asks again the moment its response
    /// breaks.
    ///
    /// Not a 403: Kynos declares one of any `type` for every guarded
    /// operation, which would leave this code out of the document.
    #[error("{0}")]
    #[problem(status = 409, title = "Stream stopped")]
    StreamStopped(String),
    #[error("{0}")]
    #[problem(status = 404, title = "File not found")]
    FileNotFound(String),

    /// The catalogue has the file; the path it names is not on disk.
    ///
    /// Its own code because it is the one 404 here an operator can act on: a
    /// bind mount is missing, the library moved, or the file was deleted
    /// outside Beam.
    #[error("{0}")]
    #[problem(status = 404, title = "Source file missing from disk")]
    SourceFileMissing(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// What `/v1/files/{file_id}/subtitles/{subtitle_id}` and its `/webvtt`
/// rendition can fail with (issue #189).
///
/// No 400 for a malformed id: both path parameters are typed `Uuid`, so the
/// `Path` extractor answers that before the handler runs. The 416 of an
/// unsatisfiable range is declared on
/// [`Delivery`](kynos::response::range::served::Delivery), as for file
/// delivery.
///
/// The three 404s share one declared response. `file-not-found` and
/// `source-file-missing` mean what they mean for the video itself;
/// `subtitle-not-found` is its own code because the video exists and the
/// fault is in the subtitle id; `subtitle-rendition-unavailable` because the
/// subtitle exists and a client should fetch it as stored instead.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum SubtitleDeliveryError {
    #[error("{0}")]
    #[problem(status = 404, title = "File not found")]
    FileNotFound(String),

    /// The video file has no subtitle with this id -- including a subtitle
    /// that belongs to another file.
    #[error("{0}")]
    #[problem(status = 404, title = "Subtitle not found")]
    SubtitleNotFound(String),

    /// The catalogue has the subtitle; the path it names is not on disk.
    #[error("{0}")]
    #[problem(status = 404, title = "Source file missing from disk")]
    SourceFileMissing(String),

    /// The subtitle is not offered as WebVTT: an ASS or SSA file, whose
    /// styling WebVTT cannot carry, or one too large to convert.
    #[error("{0}")]
    #[problem(
        status = 404,
        type = "https://beam.justinchung.net/reference/errors/#subtitle-rendition-unavailable",
        title = "Subtitle rendition unavailable"
    )]
    RenditionUnavailable(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// What `/v1/files/{file_id}/trickplay/{sheet}` can fail with (issue #265).
///
/// The two 404s share one declared response. `file-not-found` means what it
/// means for the video itself; `trickplay-not-found` is its own code because
/// the file exists and has no such sheet -- not yet made for the file as it
/// is now, never made because the file gives none, or past its last sheet --
/// which a client renders as a scrub bar with no previews.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum TrickplayDeliveryError {
    #[error("{0}")]
    #[problem(status = 404, title = "File not found")]
    FileNotFound(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Trickplay sheet not found")]
    TrickplayNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// What `/v1/artwork/{kind}/{id}/{variant}` can fail with.
///
/// Separate from [`DeliveryError`] even though both deliver bytes through
/// kynos's `Delivery`, because the conditions do not mean the same thing to a
/// client. `file-not-found` and `source-file-missing` are about an indexed file
/// a viewer asked to play; a title with no poster is neither -- it is the
/// ordinary case a client renders as a placeholder. Reusing the delivery codes
/// would tell a viewer to ask an administrator to rescan the library because a
/// show has no backdrop.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum ArtworkError {
    /// No image for this title: the row carries no stored URL, the variant does
    /// not apply to that kind, or the provider no longer serves it.
    ///
    /// One code for all three because a client acts identically on each -- it
    /// draws the placeholder. Splitting them would publish a distinction no
    /// caller can use.
    #[error("{0}")]
    #[problem(
        status = 404,
        type = "https://beam.justinchung.net/reference/errors/#artwork-not-found",
        title = "Artwork not found"
    )]
    NotFound(String),

    /// The provider answered unusably: a non-image content type, a body over
    /// the ceiling, an unhappy upstream status, or nothing at all.
    ///
    /// A 502 rather than a 500 because the fault is not Beam's, and `internal`
    /// is documented as meaning that it is. A provider CDN timing out reported
    /// as a Beam 500 is the mislabelling issue #123 was opened on. A stored
    /// URL the fetcher *refuses* is deliberately not here: no request was ever
    /// made, so nothing upstream can have failed -- see [`Self::Internal`].
    #[error("{}", ARTWORK_UPSTREAM_FAILED_DETAIL)]
    #[problem(
        status = 502,
        type = "https://beam.justinchung.net/reference/errors/#artwork-upstream-failed",
        title = "Artwork provider failed"
    )]
    UpstreamFailed(#[source] ServerFault),

    /// Beam's own fault: the title lookup failed, the cached file could not be
    /// read back, or enrichment stored a URL Beam itself will not fetch (not
    /// `https`, or unparseable) -- bad data Beam wrote, not a provider that
    /// misbehaved.
    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

// ── Watch together (ADR-0028) ────────────────────────────────────────────────
//
// A room the caller may not see, one they are not in and one that never existed
// share a `404` and its `detail`, so that an invitation says nothing about its
// title to somebody who may not see it.

/// `POST /v1/watch-rooms`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum WatchRoomCreateError {
    /// Nothing playable has this id, or the caller may not see it.
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    #[error("{0}")]
    #[problem(status = 409, title = "Too many watch rooms")]
    TooManyWatchRooms(String),

    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `POST /v1/watch-rooms/{id}/participants`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum WatchRoomJoinError {
    #[error("{0}")]
    #[problem(status = 404, title = "Watch room not found")]
    WatchRoomNotFound(String),

    #[error("{0}")]
    #[problem(status = 409, title = "Watch room full")]
    WatchRoomFull(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT` and `DELETE /v1/watch-rooms/{id}/participants/{participant_id}`, and
/// its `/events`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum WatchRoomError {
    #[error("{0}")]
    #[problem(status = 404, title = "Watch room not found")]
    WatchRoomNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/watch-rooms/{id}/settings`.
///
/// Not being the host is a `409` and not a `403`: it is how the room stands
/// now, and Kynos leaves the `403` of an operation taking `SessionAuth` open,
/// so a client could not tell it from a cross-origin refusal by the document.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum WatchRoomSettingsError {
    #[error("{0}")]
    #[problem(status = 409, title = "Watch room host required")]
    WatchHostRequired(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Watch room not found")]
    WatchRoomNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `PUT /v1/watch-rooms/{id}/playback`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum WatchPlaybackError {
    /// The host kept playing, pausing and seeking to themselves.
    #[error("{0}")]
    #[problem(status = 409, title = "Watch room host required")]
    WatchHostRequired(String),

    #[error("{0}")]
    #[problem(status = 404, title = "Watch room not found")]
    WatchRoomNotFound(String),

    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<crate::models::FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

// Widening conversions. Each is total and each maps like to like; there is no
// arm here that sends a not-found to a 500 to satisfy the compiler.
//
// These move the fault an `InternalError` carries across rather than wrapping
// it in a second `ServerFault`, whose cause would be only the fixed
// `INTERNAL_DETAIL` sentence and whose location would be this macro's.

/// Implements `From<InternalError>` for each listed error, moving the
/// [`ServerFault`] into that error's own `Internal` variant.
macro_rules! widen_internal {
    ($($target:ty),+ $(,)?) => {
        $(
            impl From<InternalError> for $target {
                fn from(e: InternalError) -> Self {
                    let InternalError::Internal(m) = e;
                    Self::Internal(m)
                }
            }
        )+
    };
}

widen_internal! {
    LanguagePreferencesUpdateError,
    MediaLookupError,
    MediaSourcesError,
    MediaRefreshError,
    LibraryRefError,
    LibraryCreateError,
    LibraryScanError,
    AdminUserError,
    ProgressError,
    MediaBrowseError,
    LibraryFilesError,
    CollectionListError,
    CollectionLookupError,
    PeopleSearchError,
    PersonLookupError,
    ArtworkError,
    DeliveryError,
    WatchRoomCreateError,
    WatchRoomJoinError,
    WatchRoomError,
    WatchRoomSettingsError,
    WatchPlaybackError,
}
