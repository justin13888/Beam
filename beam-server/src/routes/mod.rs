//! The `/v1` route table, and the router the process serves.

pub mod access;
pub mod admin;
pub mod admin_sessions;
pub mod api_error;
pub mod app_login;
pub mod artwork;
pub mod auth;
pub mod backchannel_logout;
pub mod collections;
pub mod enrichment;
pub mod genres;
pub mod health;
pub mod library_changes;
pub mod link_probe;
pub mod markers;
pub mod me;
pub mod media;
pub mod metrics_mw;
pub mod middleware;
mod origin;
pub mod peers;
pub mod people;
pub mod playback;
pub mod rate_limit;
pub mod reports;
pub mod session_auth;
pub mod stacks_link;
pub mod stream;
pub mod subtitle;
pub mod tags;
pub mod trickplay;
pub mod upload_limits;
pub mod watch_together;

// No `pub use <module>::*`. Two modules declare a `FilePath` -- `playback` for
// progress reporting and `stream` for delivery -- and glob re-exporting both
// made the name ambiguous at this level. Nothing outside this module used the
// globs, and Kynos's own convention is that every item has one canonical path,
// so they are gone rather than disambiguated.

use kynos::middleware::catch_panic::Propagate;
use kynos::middleware::cors::Cors;
use kynos::middleware::stack::{Cons, When};
use kynos::openapi::Info;
use kynos::prelude::*;
use kynos::router::docs::Docs;
use kynos::router::group::UnsafeMethods;

use crate::bootstrap;
use crate::routes::rate_limit::{BeamLimiter, BeamRateLimit, Class};
use crate::state::AppState;

#[cfg(test)]
#[path = "test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[path = "peer_sync_tests.rs"]
mod peer_sync_tests;
#[cfg(test)]
#[path = "stacks_test_support.rs"]
pub(crate) mod stacks_test_support;

#[cfg(test)]
#[path = "log_capture.rs"]
pub(crate) mod log_capture;

#[cfg(test)]
#[path = "contract_tests.rs"]
mod contract_tests;

#[cfg(test)]
#[path = "access_tests.rs"]
mod access_tests;

#[cfg(test)]
#[path = "taxonomy_tests.rs"]
mod taxonomy_tests;

#[cfg(test)]
#[path = "conventions_tests.rs"]
mod conventions_tests;

/// The same-origin check as every `/v1` group carries it: on writes only.
///
/// [`v1_group`] is where it is attached; this is its type, so the scopes below
/// can name it.
pub type SameOriginOnWrites = When<UnsafeMethods, middleware::EnforceSameOrigin>;

/// The interceptors the groups inside [`rest_routes`] carry, innermost last.
///
/// Kynos carries every scope's interceptors in the router's type, so that
/// mounting one that collides with another covering the same operation fails
/// to compile rather than at startup. Written out rather than inferred: a new
/// group is then a compile error here, next to the list it joins, instead of a
/// return type that silently widens. The last group mounted comes first, and
/// within a group its last interceptor does.
pub type RestScopes = Cons<
    // What the Stacks server signs.
    BeamLimiter,
    Cons<
        peers::Signatures,
        Cons<
            SameOriginOnWrites,
            Cons<
                // The link key.
                BeamLimiter,
                Cons<SameOriginOnWrites, LinkProbeScopes>,
            >,
        >,
    >,
>;

/// [`RestScopes`] beneath the peer operations.
type LinkProbeScopes = Cons<
    // The link probe.
    BeamLimiter,
    Cons<SameOriginOnWrites, SignInScopes>,
>;

/// [`LinkProbeScopes`] beneath its last group.
type SignInScopes = Cons<
    // The identity provider's logouts.
    BeamLimiter,
    Cons<
        SameOriginOnWrites,
        Cons<
            // Device-login polls.
            BeamLimiter,
            Cons<
                SameOriginOnWrites,
                Cons<
                    // The operations a sign-in is made of.
                    BeamLimiter,
                    Cons<
                        SameOriginOnWrites,
                        Cons<
                            // `member_routes`.
                            SameOriginOnWrites,
                            Cons<
                                // Search.
                                BeamLimiter,
                                Cons<
                                    SameOriginOnWrites,
                                    // `catalogue_routes`.
                                    Cons<SameOriginOnWrites, ()>,
                                >,
                            >,
                        >,
                    >,
                >,
            >,
        >,
    >,
>;

/// [`RestScopes`] beneath the CORS policy [`create_router`] wraps `/v1` in.
pub type ServedScopes = Cons<Cors, RestScopes>;

/// The group every `/v1` operation is mounted in.
///
/// It carries [`middleware::EnforceSameOrigin`] on the unsafe methods alone,
/// so a `GET` or `HEAD` neither runs the check nor declares its 403: a safe
/// method changes no state, so there is nothing to forge. Kynos settles which
/// operations it covers from each one's declared method when the group is
/// mounted, so the description and the behaviour come from this one call.
///
/// Kynos scopes an interceptor to a method set only on a `Group`, and groups do
/// not nest, so every group in [`rest_routes`] starts here rather than the
/// check being attached once around `/v1`. `contract_tests` fails a write that
/// does not declare the check, so a group built some other way is caught.
pub(crate) fn v1_group() -> Group<AppState, Propagate, Cons<SameOriginOnWrites, ()>> {
    Group::new("/").intercept_when(UnsafeMethods, middleware::EnforceSameOrigin)
}

/// Every `/v1` operation, as one table.
///
/// Each route names its own tag in its attribute, and Kynos applies it there
/// and registers the tag's metadata with it. Every operation sits in a
/// [`v1_group`], for the same-origin check on writes; a further group exists
/// only where a set of operations shares a rate limit, and the groups are
/// ordered to keep the document's operation order.
///
/// One `mount` per module rather than one list: `routes!` builds a tuple, and
/// the arity runs out well before Beam's operation count. Grouping by module is
/// what the split would have been anyway.
pub fn rest_routes() -> Router<AppState, Propagate, (), RestScopes> {
    Router::new()
        .group(catalogue_routes())
        // `browse_media` fans out into metadata queries, so it is the most
        // expensive read path and the one worth a budget; people search is a
        // search too, and shares it. Their own group: two `RateLimit`s on one
        // operation would both declare a 429 and both add `X-RateLimit-*`,
        // which Kynos refuses at build time.
        .group(
            v1_group()
                .mount(kynos::routes![media::browse_media, people::search_people])
                .intercept(BeamRateLimit::interceptor(Class::Search)),
        )
        .group(member_routes())
        // The operations a sign-in is made of, sharing one budget -- which is
        // what makes the auth class a class. Keyed by client only, so spending
        // the budget on `login` also spends it for `callback`, for starting a
        // device login, and for an app confirming and exchanging its code.
        .group(
            v1_group()
                .mount(kynos::routes![
                    auth::oidc_login,
                    auth::oidc_callback,
                    auth::start_device_login,
                    app_login::confirm_app_login,
                    app_login::exchange_app_login,
                ])
                .intercept(BeamRateLimit::interceptor(Class::Auth)),
        )
        // Device-login polls: frequent by design, so a budget of their own
        // rather than the auth one (see `rate_limit`).
        .group(
            v1_group()
                .mount(kynos::routes![auth::poll_device_login])
                .intercept(BeamRateLimit::interceptor(Class::DevicePoll)),
        )
        // The identity provider's logouts, which must not be refused because
        // people behind the same proxy are signing in. A server's request
        // carries no `Origin`, so the same-origin check lets it through.
        .group(
            v1_group()
                .mount(kynos::routes![backchannel_logout::backchannel_logout])
                .intercept(BeamRateLimit::interceptor(Class::BackchannelLogout)),
        )
        // Megabytes for each request, unlike anything else here but a file.
        .group(
            v1_group()
                .mount(kynos::routes![link_probe::probe_link])
                .intercept(BeamRateLimit::interceptor(Class::LinkProbe)),
        )
        // What the connected Stacks server calls (ADR-0030): its own rate
        // limit, and its own credential where it signs.
        .group(peers::key_group())
        .group(peers::signed_group())
}

/// The catalogue reads, mounted ahead of the search group.
fn catalogue_routes() -> Group<AppState, Propagate, Cons<SameOriginOnWrites, ()>> {
    v1_group()
        .mount(kynos::routes![health::health_check])
        .mount(kynos::routes![genres::list_genres, media::list_languages])
        .mount(kynos::routes![artwork::get_artwork, artwork::head_artwork])
        .mount(kynos::routes![
            media::get_media_detail,
            media::get_media_sources,
            media::get_episode_detail,
            media::get_season_detail,
        ])
        .mount(kynos::routes![people::get_person])
        .mount(kynos::routes![
            collections::list_collections,
            collections::get_collection,
        ])
}

/// Everything past browsing a signed-in user or an administrator does, mounted
/// between the search and auth groups.
fn member_routes() -> Group<AppState, Propagate, Cons<SameOriginOnWrites, ()>> {
    v1_group()
        .mount(kynos::routes![
            playback::report_playback_progress,
            playback::get_title_progress,
            playback::clear_title_progress,
            playback::mark_watched,
            playback::mark_unwatched,
            playback::get_continue_watching,
            playback::dismiss_continue_watching,
            playback::get_history,
            playback::report_playback_telemetry,
        ])
        .mount(kynos::routes![
            watch_together::create_watch_room,
            watch_together::join_watch_room,
            watch_together::update_watch_participant,
            watch_together::leave_watch_room,
            watch_together::stream_watch_room,
            watch_together::set_watch_playback,
            watch_together::set_watch_room_settings,
        ])
        .mount(kynos::routes![
            stream::stream_file,
            stream::head_stream_file,
            stream::download_file,
            stream::head_download_file,
            stream::grant_file,
        ])
        .mount(kynos::routes![
            subtitle::get_subtitle,
            subtitle::head_subtitle,
            subtitle::get_subtitle_webvtt,
            subtitle::head_subtitle_webvtt,
        ])
        .mount(kynos::routes![
            trickplay::get_trickplay_sheet,
            trickplay::head_trickplay_sheet,
        ])
        .mount(kynos::routes![
            admin::list_libraries,
            admin::get_library,
            admin::get_library_files,
            admin::create_library,
            admin::scan_library,
            admin::get_library_scan,
            admin::refresh_media_metadata,
            admin::delete_library,
        ])
        .mount(kynos::routes![library_changes::get_library_changes])
        .mount(kynos::routes![
            markers::get_file_markers,
            markers::set_file_marker,
            markers::clear_file_marker,
        ])
        .mount(kynos::routes![
            admin::get_admin_logs,
            admin::get_admin_events,
            admin::stream_admin_events,
            admin::list_admin_users,
            admin::update_admin_user,
            admin::get_admin_user_access,
            admin::set_admin_user_access,
            admin::get_admin_status,
            admin::preview_library_telemetry,
            admin::get_playback_telemetry,
        ])
        .mount(kynos::routes![
            admin_sessions::revoke_admin_user_sessions,
            admin_sessions::list_admin_streams,
            admin_sessions::stop_admin_stream,
            admin_sessions::list_admin_problems,
        ])
        .mount(kynos::routes![admin::get_stacks_connection])
        .mount(kynos::routes![
            upload_limits::get_upload_limits,
            upload_limits::set_upload_limits,
            upload_limits::clear_upload_limits,
        ])
        .mount(kynos::routes![
            reports::report_title,
            reports::list_title_reports,
            reports::close_title_report,
        ])
        .mount(kynos::routes![
            enrichment::list_enrichment,
            enrichment::get_media_enrichment,
            enrichment::search_match_candidates,
            enrichment::fix_media_match,
            enrichment::clear_media_match,
            enrichment::set_media_field_locks,
            enrichment::refresh_all_media_metadata,
            enrichment::refresh_library_metadata,
        ])
        .mount(kynos::routes![
            auth::oidc_me,
            auth::oidc_logout,
            auth::oidc_logout_all,
            auth::oidc_list_sessions,
            auth::rename_session,
            auth::oidc_delete_session,
        ])
        // Not in the auth budget: it touches no store and no identity
        // provider, and a sign-in through it already spends four requests.
        .mount(kynos::routes![app_login::start_app_login])
        .mount(kynos::routes![
            me::get_language_preferences,
            me::set_language_preferences,
        ])
        .mount(kynos::routes![
            stacks_link::get_stacks_account,
            stacks_link::begin_stacks_pairing,
            stacks_link::confirm_stacks_pairing,
            stacks_link::end_stacks_link,
        ])
}

/// The router the process serves and the document is derived from.
///
/// Kynos derives the dispatch table and the OpenAPI document from one walk of
/// this value, so anything passed in at startup is something the exported
/// description cannot see -- and a served surface that disagrees with its
/// document is the failure ADR-0010 exists to remove. Everything that used to
/// arrive as an argument (the Prometheus handle, the rate-limit numbers, the
/// clock) is read off `AppState` at request time instead.
///
/// `cors_origins` is the one exception, because it cannot be read at request
/// time: Kynos answers a preflight from the policy itself, before any handler
/// or context is involved, so the allow-list has to exist when the router is
/// assembled. It changes no part of the description -- the CORS headers are
/// undocumented, and `contract_tests` pins that the document is the same
/// whatever origins are passed. The OpenAPI export and the route-level tests
/// pass [`AllowedOrigins::none`](bootstrap::AllowedOrigins::none); `main`
/// passes the configured ones.
///
/// The CORS policy and the same-origin check are one control over one list.
/// `bootstrap::cors_policy` lets the allowed origins read a credentialed
/// response, and `EnforceSameOrigin` lets the same origins write; both read
/// [`bootstrap::AllowedOrigins`]. The check is mounted inside
/// [`rest_routes`], by [`v1_group`], because Kynos scopes an interceptor to
/// writes only on a group.
///
/// CORS is mounted on the nested router, so it is outside every group's
/// interceptors: a rejected cross-origin write still leaves with
/// `Access-Control-Allow-Origin`, so the browser reports the real 403 rather
/// than an opaque network error.
///
/// Neither reaches `/metrics` or the docs pages. They are mounted at the root,
/// and Kynos copies a nested router's interceptors onto that router's own
/// operations only -- which is what we want: a scrape target has no session to
/// forge, and a cross-origin reader of `/openapi` has nothing to steal.
///
/// The operator's HSTS and CSP (`middleware::ResponseHeaders`, issue #526) are
/// the one interceptor that does reach them: it is applied last, at the root,
/// so it is outside every other and its headers go on every response.
pub fn create_router(
    cors_origins: &bootstrap::AllowedOrigins,
) -> Router<
    AppState,
    Propagate,
    Cons<middleware::ResponseHeaders, Cons<metrics_mw::InFlight, ()>>,
    ServedScopes,
> {
    Router::new()
        // The release's own version: release-please bumps it in `Cargo.toml`,
        // and the release workflow regenerates both committed copies of the
        // document on the release pull request, so the document a release
        // ships names the release. `/v1` is the path, not this number: a
        // breaking change goes to `/v2` (ADR-0021).
        .info(Info::new("Beam Server API", env!("CARGO_PKG_VERSION")))
        .nest(
            "/v1",
            rest_routes().intercept(bootstrap::cors_policy(cors_origins)),
        )
        .mount(kynos::routes![metrics_mw::render_metrics])
        .observe(metrics_mw::HttpMetrics)
        // At the root, so it counts every request the router handles -- the
        // fallbacks no operation answers included.
        .intercept(metrics_mw::InFlight)
        .intercept(middleware::ResponseHeaders)
        .docs(
            Docs::scalar()
                .at("/openapi")
                .description_at("/api-doc/openapi.json"),
        )
}
