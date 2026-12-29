//! `/v1/media` -- browse, detail, and sources endpoints. Domain REST API
//! conventions established here (RFC 9457 problem bodies, cookie-session auth
//! via `SessionAuth`, cursor pagination over an `{items, page_info}`
//! connection) are meant to be followed by every subsequent `/v1` route.

use std::collections::BTreeSet;

use beam_domain::models::access::{AccessPolicy, LibraryAccess};
use kynos::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::search::{MediaConnection, MediaSortField, SortOrder, TitleKind};
use crate::models::{
    EpisodeDetail, MediaLanguages, MediaMetadata, MediaSourceConnection, SeasonDetail,
};
use crate::routes::access::{caller_access, hides, media_not_found};
use crate::routes::api_error::{
    InternalError, MediaBrowseError, MediaLookupError, MediaRefLookupError, MediaSourcesError,
    ServerFault,
};
use crate::routes::session_auth::SessionAuth;
use crate::routes::tags::Media;
use crate::services::metadata::{BrowseRequest, MediaSearchFilters, MetadataError};
use crate::services::sources::apply_language_preferences;
use crate::state::AppState;

/// Everything `GET /v1/media` accepts.
///
/// A struct rather than a `parameters(...)` entry beside a
/// `req.query::<T>(name)` call for each parameter. The pair used to be
/// maintained by hand, so a renamed parameter changed one and not the other;
/// here the field *is* the parameter and the type *is* the schema.
#[derive(Debug, Default, Serialize, Deserialize, Schema, QueryParams)]
pub struct BrowseQuery {
    /// Page forwards: this many items (1-100, default 20), after `after` or
    /// from the start. Not combined with `last` or `before`.
    //
    // Kynos documents these bounds and refuses a value outside them with its
    // own 400 before the handler runs; the service's 1-100 check stays as the
    // second.
    #[schema(minimum = 1, maximum = 100)]
    pub first: Option<u32>,
    /// An opaque cursor -- a page's `end_cursor` -- to page forwards from.
    pub after: Option<String>,
    /// Page backwards: this many items (1-100), before `before` or from the
    /// end. Not combined with `first` or `after`.
    #[schema(minimum = 1, maximum = 100)]
    pub last: Option<u32>,
    /// An opaque cursor -- a page's `start_cursor` -- to page backwards from.
    pub before: Option<String>,
    /// Sort field (default `title`). Titles with no value for the field sort
    /// last in either order; ties fall back to a stable per-title order.
    pub sort_by: Option<MediaSortField>,
    /// Sort order (default `asc`).
    pub sort_order: Option<SortOrder>,
    /// Filter by media type.
    pub media_type: Option<TitleKind>,
    /// Filter by genre, by name or slug: `Science Fiction` and
    /// `science-fiction` name the same genre.
    pub genre: Option<String>,
    /// Filter by year (exact match). A year beyond 2147483647 is refused as
    /// `#invalid-filter`, as are the range bounds below.
    pub year: Option<u32>,
    /// Filter by year range (start).
    pub year_from: Option<u32>,
    /// Filter by year range (end).
    pub year_to: Option<u32>,
    /// Search the titles: those resembling this text or containing it,
    /// ignoring case. Results keep the requested sort.
    pub query: Option<String>,
    /// Filter by minimum rating, on the same 0-10 scale as `Ratings.tmdb`;
    /// an unrated title counts as 0. A value off the scale, `NaN` included,
    /// is a 400.
    #[schema(minimum = 0, maximum = 10)]
    pub min_rating: Option<f64>,
    /// Filter to the titles indexed in this library. A library the caller
    /// may not see, or one that does not exist, lists nothing: the answer is
    /// the same either way, so it does not say which libraries exist.
    pub library_id: Option<Uuid>,
    /// Filter to the titles with a file whose audio is in this language, by
    /// ISO 639 code, BCP 47 tag or English name: `de`, `ger`, `deu`, `de-AT`
    /// and `German` name the same language. For a show, some episode's file.
    /// A value naming no language is refused as `#invalid-filter`.
    pub audio_language: Option<String>,
    /// Filter to the titles with a file that has subtitles in this language,
    /// embedded or beside it, spelled as `audio_language` is. Forced
    /// subtitles, which cover only foreign dialogue, do not count. With
    /// `audio_language` too, one file must have both.
    pub subtitle_language: Option<String>,
}

/// What `GET /v1/languages` accepts.
#[derive(Debug, Default, Serialize, Deserialize, Schema, QueryParams)]
pub struct LanguagesQuery {
    /// Only the languages of the titles indexed in this library. As for
    /// `GET /v1/media`, one the caller may not see has none.
    pub library_id: Option<Uuid>,
}

/// What `/v1/media/{id}` and `/v1/media/{id}/sources` capture.
///
/// A `Uuid`, so a malformed id is the `Path` extractor's 400 and never reaches
/// the handler, as on every other route naming a title.
#[derive(Debug, Schema, PathParams)]
pub struct MediaPath {
    /// Media id (movie or show UUID).
    pub id: Uuid,
}

/// What `/v1/episodes/{id}` and `/v1/seasons/{id}` capture.
#[derive(Debug, Schema, PathParams)]
pub struct ChildPath {
    /// Episode or season id.
    pub id: Uuid,
}

/// Browse/search the media library with cursor-based pagination, sorting, and
/// filtering.
///
/// Only titles with at least one present file are listed. Each movie carries
/// the caller's state for it; a show carries none here.
#[kynos::get("/media", tag = Media, operation_id = "browseMedia")]
pub async fn browse_media(
    auth: SessionAuth,
    Query(params): Query<BrowseQuery>,
    Inject(state): Inject<AppState>,
) -> Result<Json<MediaConnection>, MediaBrowseError> {
    let (user_id, access) = caller_access(&state, &auth).await?;
    let BrowseQuery {
        first,
        after,
        last,
        before,
        sort_by,
        sort_order,
        media_type,
        genre,
        year,
        year_from,
        year_to,
        query,
        min_rating,
        library_id,
        audio_language,
        subtitle_language,
    } = params;

    let filters = MediaSearchFilters {
        media_type,
        genre,
        year,
        year_from,
        year_to,
        query,
        min_rating,
        audio_language,
        subtitle_language,
    };

    let result = state
        .services
        .metadata
        .search_media(BrowseRequest {
            first,
            after,
            last,
            before,
            sort_by: sort_by.unwrap_or_default(),
            sort_order: sort_order.unwrap_or_default(),
            filters,
            access: narrowed_to_library(access, library_id),
        })
        .await;

    match result {
        Ok(mut connection) => {
            state
                .services
                .playback
                .overlay_titles(user_id, &mut connection.items)
                .await
                .map_err(|err| MediaBrowseError::Internal(ServerFault::new(err)))?;
            Ok(Json(connection))
        }
        Err(MetadataError::InvalidCursor(detail)) => Err(MediaBrowseError::InvalidCursor(detail)),
        Err(MetadataError::InvalidPagination(detail)) => {
            Err(MediaBrowseError::InvalidPagination(detail))
        }
        Err(MetadataError::InvalidSearchQuery(detail)) => {
            Err(MediaBrowseError::InvalidSearchQuery(detail))
        }
        Err(MetadataError::InvalidFilter(detail)) => Err(MediaBrowseError::InvalidFilter(detail)),
        Err(
            err @ (MetadataError::InternalError(_)
            | MetadataError::MediaNotFound
            | MetadataError::Unsupported(_)),
        ) => Err(MediaBrowseError::Internal(ServerFault::new(err))),
    }
}

/// List the audio and subtitle languages `GET /v1/media` can be filtered by.
///
/// Each lists at least one title for this caller: a language carried only by
/// titles their access policy hides, or by missing files, is left out.
#[kynos::get("/languages", tag = Media, operation_id = "listLanguages")]
pub async fn list_languages(
    auth: SessionAuth,
    Query(params): Query<LanguagesQuery>,
    Inject(state): Inject<AppState>,
) -> Result<Json<MediaLanguages>, InternalError> {
    let LanguagesQuery { library_id } = params;
    let (_, access) = caller_access(&state, &auth).await?;
    state
        .services
        .metadata
        .languages(&narrowed_to_library(access, library_id))
        .await
        .map(Json)
        .map_err(|err| InternalError::Internal(ServerFault::new(err)))
}

/// `access` narrowed to the one library a browse asked for, or `access` as
/// it is when it asked for none.
///
/// The library filter is a narrower grant, not a second filter beside the
/// grant: the store already lists only the titles in a policy's libraries,
/// and a title indexed in two libraries is in each one's listing. A library
/// the policy does not admit narrows it to none, so asking for one never
/// widens what the caller sees. The rating ceiling is kept as it is.
fn narrowed_to_library(access: AccessPolicy, library_id: Option<Uuid>) -> AccessPolicy {
    let Some(library_id) = library_id else {
        return access;
    };
    let libraries = if access.admits_library(library_id) {
        BTreeSet::from([library_id])
    } else {
        BTreeSet::new()
    };
    AccessPolicy {
        libraries: LibraryAccess::Only(libraries),
        ..access
    }
}

/// Fetch a single media item's full metadata by id, with the caller's state
/// for the movie, or for the show and each of its seasons and episodes.
#[kynos::get("/media/{id}", tag = Media, operation_id = "getMediaDetail")]
pub async fn get_media_detail(
    auth: SessionAuth,
    Path(path): Path<MediaPath>,
    Inject(state): Inject<AppState>,
) -> Result<Json<MediaMetadata>, MediaLookupError> {
    let id = path.id;
    let (user_id, policy) = caller_access(&state, &auth).await?;
    // A title the caller may not see answers exactly as one that does not
    // exist.
    if hides(&state, &policy, id).await? {
        return Err(MediaLookupError::MediaNotFound(media_not_found(id)));
    }

    // A failed lookup is a 500: answering 404 would tell the client the
    // title is gone when the server only failed to read it.
    match state.services.metadata.get_media_metadata(id).await {
        Ok(Some(mut metadata)) => {
            state
                .services
                .playback
                .overlay_media(user_id, &mut metadata)
                .await
                .map_err(|err| MediaLookupError::Internal(ServerFault::new(err)))?;
            Ok(Json(metadata))
        }
        Ok(None) => Err(MediaLookupError::MediaNotFound(media_not_found(path.id))),
        Err(err) => Err(MediaLookupError::Internal(ServerFault::new(err))),
    }
}

/// List the playable/downloadable source files for a playable media id.
///
/// Accepts a movie id or an episode id (both are "playable" ids). A show id is
/// rejected with 400 -- shows have no files of their own, so callers request
/// sources for the show's individual episode ids instead. An episode with no
/// files yet returns an empty list (a valid, "not yet playable" response).
/// The list is a connection, but never paged: `items` is
/// every source, primary first. Each source names the audio and subtitle
/// track to start on for the caller, by their language preferences
/// (`PUT /v1/me/language-preferences`).
#[kynos::get("/media/{id}/sources", tag = Media, operation_id = "getMediaSources")]
pub async fn get_media_sources(
    auth: SessionAuth,
    Path(path): Path<MediaPath>,
    Inject(state): Inject<AppState>,
) -> Result<Json<MediaSourceConnection>, MediaSourcesError> {
    let (user_id, policy) = caller_access(&state, &auth).await?;
    if hides(&state, &policy, path.id).await? {
        return Err(MediaSourcesError::MediaNotFound(media_not_found(path.id)));
    }
    match state.services.metadata.get_media_sources(path.id).await {
        Ok(mut sources) => {
            let preferences = state
                .services
                .language_preferences
                .find(user_id)
                .await
                .map_err(|err| MediaSourcesError::Internal(ServerFault::new(err)))?;
            apply_language_preferences(&preferences, &mut sources);
            Ok(Json(MediaSourceConnection::complete(sources)))
        }
        Err(MetadataError::MediaNotFound) => {
            Err(MediaSourcesError::MediaNotFound(media_not_found(path.id)))
        }
        Err(MetadataError::Unsupported(msg)) => {
            Err(MediaSourcesError::SourcesNotAvailableForShow(msg))
        }
        // Sources are neither paged, searched nor filtered: a cursor, page,
        // search or filter error cannot arise here.
        Err(
            MetadataError::InternalError(msg)
            | MetadataError::InvalidCursor(msg)
            | MetadataError::InvalidPagination(msg)
            | MetadataError::InvalidSearchQuery(msg)
            | MetadataError::InvalidFilter(msg),
        ) => Err(MediaSourcesError::Internal(ServerFault::new(msg))),
    }
}

/// One episode: its metadata and the caller's state for it, its season, its
/// show, and the episodes either side of it in the show.
#[kynos::get("/episodes/{id}", tag = Media, operation_id = "getEpisodeDetail")]
pub async fn get_episode_detail(
    auth: SessionAuth,
    Path(path): Path<ChildPath>,
    Inject(state): Inject<AppState>,
) -> Result<Json<EpisodeDetail>, MediaRefLookupError> {
    let (user_id, policy) = caller_access(&state, &auth).await?;
    if hides(&state, &policy, path.id).await? {
        return Err(MediaRefLookupError::MediaNotFound(format!(
            "episode {} not found",
            path.id
        )));
    }
    let mut detail = state
        .services
        .metadata
        .get_episode_detail(path.id)
        .await
        .map_err(|err| MediaRefLookupError::Internal(ServerFault::new(err)))?
        .ok_or_else(|| {
            MediaRefLookupError::MediaNotFound(format!("episode {} not found", path.id))
        })?;
    state
        .services
        .playback
        .overlay_episode(user_id, &mut detail)
        .await
        .map_err(|err| MediaRefLookupError::Internal(ServerFault::new(err)))?;
    Ok(Json(detail))
}

/// One season: its episodes with the caller's state for each and for the
/// season, and its show.
#[kynos::get("/seasons/{id}", tag = Media, operation_id = "getSeasonDetail")]
pub async fn get_season_detail(
    auth: SessionAuth,
    Path(path): Path<ChildPath>,
    Inject(state): Inject<AppState>,
) -> Result<Json<SeasonDetail>, MediaRefLookupError> {
    let (user_id, policy) = caller_access(&state, &auth).await?;
    if hides(&state, &policy, path.id).await? {
        return Err(MediaRefLookupError::MediaNotFound(format!(
            "season {} not found",
            path.id
        )));
    }
    let mut detail = state
        .services
        .metadata
        .get_season_detail(path.id)
        .await
        .map_err(|err| MediaRefLookupError::Internal(ServerFault::new(err)))?
        .ok_or_else(|| {
            MediaRefLookupError::MediaNotFound(format!("season {} not found", path.id))
        })?;
    state
        .services
        .playback
        .overlay_season(user_id, &mut detail)
        .await
        .map_err(|err| MediaRefLookupError::Internal(ServerFault::new(err)))?;
    Ok(Json(detail))
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod media_tests;

#[cfg(test)]
#[path = "media_browse_tests.rs"]
mod media_browse_tests;
