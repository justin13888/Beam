//! CSRF defense-in-depth for cookie-authenticated requests (see ADR-0003).
//!
//! `SameSite=Lax` on the session cookie is the primary defense: it already
//! blocks the browser from attaching the cookie to a cross-site POST/PUT/
//! DELETE at all. This interceptor is a second layer for the cases that aren't
//! airtight (older browsers, a misconfigured intermediary) -- state-changing
//! requests must present an `Origin` (or `Referer`, as a fallback) matching
//! an allowed origin. A request with neither header is let through: some
//! legitimate non-browser clients (curl, mobile apps) send neither, and
//! those never carry the cookie in the first place -- SameSite is what
//! actually stops a browser-based attack.
//!
//! Under Salvo this was a `#[handler]` hoop, and its 403 existed only at run
//! time -- issue #123 recorded it as one of the statuses missing from the
//! emitted spec entirely. A Kynos `Interceptor` declares what it answers with
//! and what it reads, so both now appear on every operation it covers.

use kynos::extract::connection::{Connection, TransportAddress};
use kynos::http::Request;
use kynos::http::forwarded::Forwarded;
use kynos::middleware::{Continued, Interceptor, Next};
use kynos::prelude::*;

use crate::bootstrap::AllowedOrigins;
use crate::services::live::Arrival;
use crate::state::AppState;

/// Extracts `scheme://host[:port]` from an Origin or Referer header value,
/// discarding any path/query (Referer includes them; Origin never does).
fn extract_origin(value: &str) -> Option<String> {
    let scheme_end = value.find("://")? + 3;
    let authority_end = value[scheme_end..]
        .find('/')
        .map_or(value.len(), |i| scheme_end + i);
    Some(value[..authority_end].to_owned())
}

/// The two headers this check reads.
///
/// Declaring them is how it gets them: `Reads` arrives already extracted, so an
/// interceptor cannot claim a parameter it never looks at, nor read one it did
/// not declare.
///
/// Declared but not *described*: a browser sets both on its own, so they are
/// transport, not an input any client chooses, and describing them would put
/// `Origin` and `Referer` on every operation this interceptor covers and in
/// every generated client's parameters (issue #200).
#[derive(Debug, HeaderParams)]
#[header(described = false)]
pub struct OriginHeaders {
    #[header(rename = "Origin")]
    pub origin: Option<String>,
    #[header(rename = "Referer")]
    pub referer: Option<String>,
}

/// The 403 a cross-origin state-changing request gets.
///
/// A named type because `Short` is the only way an interceptor can answer
/// without reaching the handler, and its `Responses` is what the document
/// prints.
///
/// `NotAllowed` is written first. Kynos describes a status by joining the
/// title of every declaration of it in the order it meets them, so on every
/// operation this interceptor covers the 403 reads "Forbidden; Cross-origin
/// request rejected; Malformed Origin/Referer header", and the broader of the
/// two refusals comes before the narrower one.
#[derive(Debug, thiserror::Error, kynos::ApiError)]
pub enum CrossOriginRejected {
    #[error("Cross-origin request rejected")]
    #[problem(
        status = 403,
        type = "https://beam.justinchung.net/reference/errors/#cross-origin-rejected",
        title = "Cross-origin request rejected"
    )]
    NotAllowed,

    #[error("Malformed Origin/Referer header")]
    #[problem(
        status = 403,
        type = "https://beam.justinchung.net/reference/errors/#malformed-origin",
        title = "Malformed Origin/Referer header"
    )]
    Malformed,
}

/// CSRF defense-in-depth for cookie-authenticated state-changing requests.
///
/// It checks every request it runs on: which requests those are is the
/// mount's to say. `routes::v1_group` mounts it with
/// `intercept_when(UnsafeMethods, ..)`, so a safe method -- which changes no
/// state, so has nothing to forge -- neither runs it nor declares its 403.
pub struct EnforceSameOrigin;

impl Interceptor<AppState> for EnforceSameOrigin {
    type Reads = OriginHeaders;
    type Adds = ();
    type Short = CrossOriginRejected;

    async fn intercept(
        &self,
        request: Request,
        reads: OriginHeaders,
        context: &AppState,
        next: Next<'_, AppState>,
    ) -> Result<Continued<()>, CrossOriginRejected> {
        let OriginHeaders { origin, referer } = reads;
        let Some(raw_origin) = origin.or(referer) else {
            // No Origin/Referer at all -- allow. SameSite=Lax already stops the
            // browser cross-site case; this header is only ever absent for
            // non-browser clients that don't carry the cookie anyway.
            return Ok(next.run(request).await);
        };

        let origin = extract_origin(&raw_origin).ok_or(CrossOriginRejected::Malformed)?;

        if AllowedOrigins::from_config(&context.config).contains(&origin) {
            Ok(next.run(request).await)
        } else {
            Err(CrossOriginRejected::NotAllowed)
        }
    }
}

/// Tells the problems list what a request shows about how the server is
/// reached: through a proxy it does not trust, or at `/metrics` from outside.
fn note_arrival(request: &Request, next: &Next<'_, AppState>, context: &AppState) {
    let peer = request
        .extensions()
        .get::<Connection>()
        .and_then(|connection| match connection.peer() {
            TransportAddress::Ip(address) => Some(address.ip().to_canonical()),
            _ => None,
        });
    let Some(peer) = peer else {
        return;
    };
    let arrival = Arrival {
        peer,
        client: Forwarded::of(request).and_then(Forwarded::client),
        was_forwarded: request.headers().contains_key("x-forwarded-for"),
        is_for_metrics: next
            .route()
            .is_some_and(|route| route.operation_id() == "renderMetrics"),
    };
    context.live.observe(arrival, context.clock().monotonic());
}

/// The two transport-policy headers [`ResponseHeaders`] may send.
///
/// Not described, for the reason CORS headers are not: whether either is sent
/// is deployment configuration, and the document may not depend on that
/// (ADR-0010). Both describe how a browser treats the origin, not anything an
/// operation answers, and no client reads them.
#[derive(Debug, HeaderParams)]
#[header(described = false)]
pub struct ResponseHeaderFields {
    #[header(rename = "Strict-Transport-Security")]
    pub strict_transport_security: Option<String>,
    #[header(rename = "Content-Security-Policy")]
    pub content_security_policy: Option<String>,
}

/// Sends the `Strict-Transport-Security` and `Content-Security-Policy` an
/// operator configured (issue #526), on every response the router sends.
///
/// `Strict-Transport-Security` goes only on a response the client received
/// over HTTPS, as RFC 6797 section 7.2 requires. Beam itself never terminates
/// TLS, so that is what a trusted proxy's `X-Forwarded-Proto` says
/// (`BEAM_TRUSTED_PROXIES`); where no trusted hop says, it is
/// [`ServerConfig::resolved_cookie_secure`](crate::config::ServerConfig::resolved_cookie_secure):
/// `BEAM_COOKIE_SECURE` where the operator set it, and `BEAM_SERVER_URL`'s
/// scheme where not -- the very rule the session cookie's `Secure` follows, so
/// an operator who told Beam its clients arrive over TLS gets both.
pub struct ResponseHeaders;

impl Interceptor<AppState> for ResponseHeaders {
    type Reads = ();
    type Adds = ResponseHeaderFields;
    type Short = std::convert::Infallible;

    async fn intercept(
        &self,
        request: Request,
        _reads: (),
        context: &AppState,
        next: Next<'_, AppState>,
    ) -> Result<Continued<ResponseHeaderFields>, std::convert::Infallible> {
        let is_sign_in_callback = next
            .route()
            .is_some_and(|route| route.operation_id() == "oidcCallback");
        note_arrival(&request, &next, context);
        let policy = &context.config.response_headers;
        let secure = Forwarded::of(&request)
            .and_then(Forwarded::client_is_secure)
            .unwrap_or_else(|| context.config.resolved_cookie_secure());
        let response = next.run(request).await;
        // The sign-in callback's one page is served with a policy written for
        // it, which this would replace (`app_login::ConfirmationHeaders`); its
        // other answers carry none and get the operator's. Asked of that
        // operation alone, because Kynos's `/openapi` page also carries a
        // policy, and the operator's does replace that one.
        let keeps_its_own_policy =
            is_sign_in_callback && response.headers().contains_key("content-security-policy");
        let fields = ResponseHeaderFields {
            strict_transport_security: policy.strict_transport_security().filter(|_| secure),
            content_security_policy: policy
                .content_security_policy
                .value()
                .filter(|_| !keeps_its_own_policy)
                .map(str::to_owned),
        };

        Ok(response.with_headers(fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_origin_from_bare_origin_header() {
        assert_eq!(
            extract_origin("http://localhost:5173"),
            Some("http://localhost:5173".to_owned())
        );
    }

    #[test]
    fn extracts_origin_from_referer_with_path() {
        assert_eq!(
            extract_origin("http://localhost:5173/library/some/deep/path?x=1"),
            Some("http://localhost:5173".to_owned())
        );
    }

    #[test]
    fn rejects_malformed_value_without_scheme_separator() {
        assert_eq!(extract_origin("not-a-url"), None);
    }

    #[test]
    fn does_not_prefix_match_a_lookalike_host() {
        // A naive `starts_with` check would let this slip through; exact
        // equality on the extracted origin must not.
        let evil = extract_origin("http://localhost:5173.evil.example/path").unwrap();
        assert_ne!(evil, "http://localhost:5173");
    }
}

#[cfg(test)]
#[path = "middleware_tests.rs"]
mod enforcement_tests;
