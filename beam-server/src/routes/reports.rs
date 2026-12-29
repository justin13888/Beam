//! What viewers report wrong with a title, and the administrator's list of it
//! (issue #753).

use std::collections::HashMap;

use beam_domain::models::title_report as domain;
use beam_domain::models::watch_state::TitleRef;
use kynos::prelude::*;
use kynos::response::status::NoContent;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::{
    FieldError, PageInfo, ReportTitleRequest, TitleKind, TitleReport, TitleReportConnection, time,
};
use crate::routes::access::{caller_access, media_not_found};
use crate::routes::admin::record_change;
use crate::routes::api_error::{ERROR_BASE, INTERNAL_DETAIL, InternalError, ServerFault};
use crate::routes::session_auth::{AdminAuth, SessionAuth};
use crate::routes::tags::{Admin, Media};
use crate::services::cursor;
use crate::services::metadata::{DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE};
use crate::services::paging::page_size;
use crate::state::AppState;

/// `POST /v1/media/{id}/reports`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum TitleReportError {
    #[error("{0}")]
    #[problem(status = 404, title = "Media not found")]
    MediaNotFound(String),

    /// The note is longer than 1000 characters, or holds a NUL character.
    #[error("the request body breaks {} rule(s)", errors.len())]
    #[problem(status = 422, title = "Validation failed")]
    ValidationFailed {
        #[problem(extension)]
        errors: Vec<FieldError>,
    },

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<InternalError> for TitleReportError {
    fn from(InternalError::Internal(fault): InternalError) -> Self {
        Self::Internal(fault)
    }
}

/// `GET /v1/admin/reports`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum TitleReportListError {
    /// `after` is not a cursor this list issued.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid cursor")]
    InvalidCursor(String),

    /// `first` is outside 1-100. Kynos refuses that from the query's schema
    /// bounds first, so this is the handler's second guard.
    #[error("{0}")]
    #[problem(status = 400, title = "Invalid pagination")]
    InvalidPagination(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// `DELETE /v1/admin/reports/{id}`.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum TitleReportCloseError {
    /// It was closed already, went with its title or its user, or never was.
    #[error("{0}")]
    #[problem(status = 404, title = "Title report not found")]
    TitleReportNotFound(String),

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

/// What `/v1/media/{id}/reports` captures.
#[derive(Debug, Schema, PathParams)]
pub struct ReportedMediaPath {
    /// Media id: a movie's or a show's. A season's or an episode's reports the
    /// show it is of.
    pub id: Uuid,
}

/// What `/v1/admin/reports/{id}` captures.
#[derive(Debug, Schema, PathParams)]
pub struct TitleReportPath {
    /// Report id, from `GET /v1/admin/reports`.
    pub id: Uuid,
}

/// Which page of the open reports.
#[derive(Debug, Default, Serialize, Deserialize, Schema, QueryParams)]
pub struct TitleReportListQuery {
    /// This many reports (1-100, default 20).
    #[schema(minimum = 1, maximum = 100)]
    pub first: Option<u32>,
    /// An opaque cursor -- a page's `end_cursor` -- to page on from.
    pub after: Option<String>,
}

/// Tell the administrators something is wrong with a title.
///
/// A user has one open report of a title for each reason: reporting it again
/// replaces the note.
#[kynos::post("/media/{id}/reports", tag = Media, operation_id = "reportTitle")]
pub async fn report_title(
    auth: SessionAuth,
    Path(path): Path<ReportedMediaPath>,
    Inject(state): Inject<AppState>,
    Json(body): Json<ReportTitleRequest>,
) -> Result<NoContent, TitleReportError> {
    let internal = |err: sea_orm::DbErr| TitleReportError::Internal(ServerFault::new(err));
    let not_found = || TitleReportError::MediaNotFound(media_not_found(path.id));

    let (user_id, policy) = caller_access(&state, &auth).await?;
    let access = &state.services.access;
    let title = access
        .title_of(path.id)
        .await
        .map_err(internal)?
        .ok_or_else(not_found)?;
    if access.hides_title(&policy, title).await.map_err(internal)? {
        return Err(not_found());
    }

    let ReportTitleRequest { reason, note } = body;
    let note = note
        .map(|note| note.trim().to_owned())
        .filter(|note| !note.is_empty());
    let broken_rule = note.as_ref().and_then(|note| {
        if note.chars().count() > domain::REPORT_NOTE_MAX_CHARS {
            Some(format!(
                "a note is at most {} characters",
                domain::REPORT_NOTE_MAX_CHARS
            ))
        } else if note.contains('\0') {
            // Postgres text cannot hold one, so storing it would be a 500.
            Some("a note must not contain a NUL character".to_owned())
        } else {
            None
        }
    });
    if let Some(detail) = broken_rule {
        return Err(TitleReportError::ValidationFailed {
            errors: vec![FieldError {
                pointer: "/note".to_owned(),
                detail,
            }],
        });
    }
    state
        .services
        .title_reports
        .file(domain::NewTitleReport {
            user_id,
            title,
            reason: reason.into(),
            note,
        })
        .await
        .map_err(internal)?;
    Ok(NoContent)
}

/// The reports nobody has closed yet, last filed first.
#[kynos::get("/admin/reports", tag = Admin, operation_id = "listTitleReports")]
pub async fn list_title_reports(
    _auth: AdminAuth,
    Query(query): Query<TitleReportListQuery>,
    Inject(state): Inject<AppState>,
) -> Result<Json<TitleReportConnection>, TitleReportListError> {
    let internal = |err: sea_orm::DbErr| TitleReportListError::Internal(ServerFault::new(err));
    let TitleReportListQuery { first, after } = query;
    let size = page_size(first, DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE, "reports")
        .map_err(TitleReportListError::InvalidPagination)?;
    let after = after
        .as_deref()
        .map(cursor::title_reports::decode)
        .transpose()
        .map_err(|err| TitleReportListError::InvalidCursor(err.to_string()))?;
    let has_previous_page = after.is_some();

    // One more than the page, which says whether another follows.
    let mut reports = state
        .services
        .title_reports
        .list(after, size.saturating_add(1))
        .await
        .map_err(internal)?;
    let page_len = size.get() as usize;
    let has_next_page = reports.len() > page_len;
    reports.truncate(page_len);
    let total = state
        .services
        .title_reports
        .count()
        .await
        .map_err(internal)?;

    let cursor_of = |report: &domain::TitleReport| {
        cursor::title_reports::encode(&domain::TitleReportPosition {
            reported_at: report.reported_at,
            id: report.id,
        })
    };
    let page_info = PageInfo {
        has_next_page,
        has_previous_page,
        start_cursor: reports.first().map(cursor_of),
        end_cursor: reports.last().map(cursor_of),
    };
    Ok(Json(TitleReportConnection {
        items: described(&state, reports).await.map_err(internal)?,
        page_info,
        total,
    }))
}

/// `reports` with the names of their titles and users. One whose title was
/// deleted since it was read is left out: it went with the title.
async fn described(
    state: &AppState,
    reports: Vec<domain::TitleReport>,
) -> Result<Vec<TitleReport>, sea_orm::DbErr> {
    let (mut movie_ids, mut show_ids) = (Vec::new(), Vec::new());
    for report in &reports {
        match report.title {
            TitleRef::Movie(id) => movie_ids.push(id),
            TitleRef::Show(id) => show_ids.push(id),
        }
    }
    let mut titles = HashMap::new();
    for movie in state.services.movie_repo.find_by_ids(&movie_ids).await? {
        titles.insert(TitleRef::Movie(movie.id), (movie.title, movie.year));
    }
    for show in state.services.show_repo.find_by_ids(&show_ids).await? {
        titles.insert(TitleRef::Show(show.id), (show.title, show.year));
    }

    let mut user_names: HashMap<Uuid, Option<String>> = HashMap::new();
    let mut items = Vec::with_capacity(reports.len());
    for report in reports {
        let domain::TitleReport {
            id,
            user_id,
            title: reported,
            reason,
            note,
            reported_at,
        } = report;
        let Some((title, year)) = titles.get(&reported).cloned() else {
            continue;
        };
        let user_name = match user_names.get(&user_id) {
            Some(name) => name.clone(),
            None => {
                let user = state.services.user_repo.find_by_id(user_id).await?;
                let name = user.map(|user| user.display_name);
                user_names.entry(user_id).or_insert(name).clone()
            }
        };
        items.push(TitleReport {
            id,
            media_id: reported.id(),
            kind: match reported {
                TitleRef::Movie(_) => TitleKind::Movie,
                TitleRef::Show(_) => TitleKind::Show,
            },
            title,
            year,
            reason: reason.into(),
            note,
            user_id,
            user_name,
            reported_at: time::timestamp(reported_at),
        });
    }
    Ok(items)
}

/// Close a report, once there is nothing left to do about it. It leaves the
/// list, and the user may file it again.
#[kynos::delete("/admin/reports/{id}", tag = Admin, operation_id = "closeTitleReport")]
pub async fn close_title_report(
    auth: AdminAuth,
    Path(path): Path<TitleReportPath>,
    Inject(state): Inject<AppState>,
) -> Result<NoContent, TitleReportCloseError> {
    let closed = state
        .services
        .title_reports
        .close(path.id)
        .await
        .map_err(|err| TitleReportCloseError::Internal(ServerFault::new(err)))?
        .ok_or_else(|| {
            TitleReportCloseError::TitleReportNotFound(format!("no open report {}", path.id))
        })?;
    record_change(
        &state,
        &auth,
        "Closed a title report".to_owned(),
        serde_json::json!({
            "report_id": closed.id,
            "media_id": closed.title.id(),
            "reason": closed.reason.as_str(),
        }),
    )
    .await;
    Ok(NoContent)
}

#[cfg(test)]
#[path = "reports_tests.rs"]
mod reports_tests;
