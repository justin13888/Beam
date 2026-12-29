//! The query that browses the catalog.

use crate::api::types as wire;
use crate::error::BeamError;

/// Field to order a browse by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaSortField {
    /// Alphabetical by title.
    Title,
    /// By release year.
    Year,
    /// By rating.
    Rating,
    /// By when the file was indexed.
    DateAdded,
    /// By runtime.
    Runtime,
}

/// Ascending or descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SortOrder {
    /// Smallest or earliest first.
    Ascending,
    /// Largest or latest first.
    Descending,
}

/// Restrict a browse to one kind of entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaTypeFilter {
    /// Films only.
    Movie,
    /// Series only.
    Show,
}

/// Everything the explore screen can ask for.
///
/// One record rather than a dozen arguments, so adding a filter later is not a
/// breaking change to every caller on three platforms.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct BrowseQuery {
    /// Page size.
    pub first: Option<u32>,
    /// Cursor from a previous page's `end_cursor`.
    pub after: Option<String>,
    /// Field to order by.
    pub sort_by: Option<MediaSortField>,
    /// Direction to order in.
    pub sort_order: Option<SortOrder>,
    /// Restrict to films or series.
    pub media_type: Option<MediaTypeFilter>,
    /// Restrict to one genre.
    pub genre: Option<String>,
    /// Restrict to one exact year.
    pub year: Option<u32>,
    /// Earliest year, inclusive.
    pub year_from: Option<u32>,
    /// Latest year, inclusive.
    pub year_to: Option<u32>,
    /// Free-text search.
    pub query: Option<String>,
    /// Minimum rating percentage.
    pub min_rating: Option<u32>,
    /// Restrict to the titles indexed in one library, by its id. A library
    /// the viewer may not see lists nothing.
    ///
    /// Part of the query, so it is sent with every page a pager fetches: a
    /// cursor only means something within the query that issued it. Defaults
    /// to no library in the bindings, so a caller browsing the whole
    /// catalogue need not name it.
    #[uniffi(default)]
    pub library_id: Option<String>,
    /// Restrict to titles with audio in one language: a tag
    /// [`MediaLanguages`] lists, or any ISO 639 code or English name.
    #[uniffi(default)]
    pub audio_language: Option<String>,
    /// Restrict to titles with full subtitles in one language, spelled as
    /// `audio_language` is. With both, one file must have the two.
    #[uniffi(default)]
    pub subtitle_language: Option<String>,
}

/// The languages a browse can be restricted to, for the explore filters.
///
/// Each is a BCP 47 tag (`de`, `en`, `haw`), which the platform names in the
/// viewer's own language, and lists at least one title.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct MediaLanguages {
    /// For `BrowseQuery::audio_language`.
    pub audio: Vec<String>,
    /// For `BrowseQuery::subtitle_language`.
    pub subtitle: Vec<String>,
}

impl MediaLanguages {
    pub(crate) fn from_generated(languages: wire::MediaLanguages) -> Self {
        let wire::MediaLanguages {
            audio_languages,
            subtitle_languages,
        } = languages;
        Self {
            audio: audio_languages,
            subtitle: subtitle_languages,
        }
    }
}

/// Translate a browse query into the generated parameter type.
///
/// # Errors
///
/// Returns [`BeamError::BadRequest`] when the query cannot be expressed, which
/// today means only a page size the server would reject.
pub fn browse_params(query: &BrowseQuery) -> Result<crate::api::BrowseMediaParams, BeamError> {
    let first = match query.first {
        Some(0) => {
            return Err(BeamError::BadRequest {
                detail: "a page size of zero would return nothing".to_owned(),
                // Refused before the wire, so there is no server type.
                code: crate::transport::ABOUT_BLANK.to_owned(),
            });
        }
        first => first,
    };
    // The record carries the id as the string the foreign bindings hold; the
    // wire declares it `format: uuid`, so a malformed one is refused here
    // rather than answered with the server's 400.
    let library_id = query
        .library_id
        .as_deref()
        .map(uuid::Uuid::parse_str)
        .transpose()
        .map_err(|_| BeamError::BadRequest {
            detail: "library_id is not a valid identifier".to_owned(),
            code: crate::transport::ABOUT_BLANK.to_owned(),
        })?;

    Ok(crate::api::BrowseMediaParams {
        first,
        after: query.after.clone(),
        last: None,
        before: None,
        // The query parameters reuse the schema enums the server names them
        // with, so these map onto `types::MediaSortField` and friends -- the
        // wire's, not this crate's own enums of the same names.
        sort_by: query.sort_by.map(|field| match field {
            MediaSortField::Title => wire::MediaSortField::Title,
            MediaSortField::Year => wire::MediaSortField::Year,
            MediaSortField::Rating => wire::MediaSortField::Rating,
            MediaSortField::DateAdded => wire::MediaSortField::DateAdded,
            MediaSortField::Runtime => wire::MediaSortField::Runtime,
        }),
        sort_order: query.sort_order.map(|order| match order {
            SortOrder::Ascending => wire::SortOrder::Asc,
            SortOrder::Descending => wire::SortOrder::Desc,
        }),
        media_type: query.media_type.map(|kind| match kind {
            MediaTypeFilter::Movie => wire::TitleKind::Movie,
            MediaTypeFilter::Show => wire::TitleKind::Show,
        }),
        genre: query.genre.clone(),
        year: query.year,
        year_from: query.year_from,
        year_to: query.year_to,
        query: query.query.clone(),
        // The record keeps its percentage (issue #190 left the UniFFI surface
        // alone); the wire takes the rating on its own 0-10 scale.
        min_rating: query.min_rating.map(|percent| f64::from(percent) / 10.0),
        library_id,
        audio_language: query.audio_language.clone(),
        subtitle_language: query.subtitle_language.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_params_refuses_a_page_size_of_zero() {
        let query = BrowseQuery {
            first: Some(0),
            ..BrowseQuery::default()
        };
        assert!(matches!(
            browse_params(&query),
            Err(BeamError::BadRequest { .. })
        ));
    }

    #[test]
    fn browse_params_maps_every_filter_onto_the_query_enums() {
        let query = BrowseQuery {
            first: Some(24),
            after: Some("cursor".to_owned()),
            sort_by: Some(MediaSortField::DateAdded),
            sort_order: Some(SortOrder::Descending),
            media_type: Some(MediaTypeFilter::Show),
            genre: Some("Drama".to_owned()),
            year: Some(1999),
            year_from: Some(1990),
            year_to: Some(2000),
            query: Some("bureau".to_owned()),
            min_rating: Some(70),
            library_id: Some("00000000-0000-0000-0000-00000000001d".to_owned()),
            audio_language: Some("ja".to_owned()),
            subtitle_language: Some("en".to_owned()),
        };
        let params = browse_params(&query).expect("a valid query");
        assert_eq!(
            params.library_id,
            Some(uuid::Uuid::from_u128(0x1d)),
            "the library the record names"
        );
        assert_eq!(params.first, Some(24));
        assert_eq!(params.after.as_deref(), Some("cursor"));
        assert!(matches!(
            params.sort_by,
            Some(wire::MediaSortField::DateAdded)
        ));
        assert!(matches!(params.sort_order, Some(wire::SortOrder::Desc)));
        assert!(matches!(params.media_type, Some(wire::TitleKind::Show)));
        assert_eq!(params.genre.as_deref(), Some("Drama"));
        assert_eq!(params.year, Some(1999));
        assert_eq!(params.year_from, Some(1990));
        assert_eq!(params.year_to, Some(2000));
        assert_eq!(
            params.min_rating,
            Some(7.0),
            "the percentage on the wire's 0-10 scale"
        );
        assert_eq!(params.audio_language.as_deref(), Some("ja"));
        assert_eq!(params.subtitle_language.as_deref(), Some("en"));
        assert_eq!(params.last, None, "forward paging only");
        assert_eq!(params.before, None);
    }

    #[test]
    fn an_empty_query_sends_no_filters_at_all() {
        let params = browse_params(&BrowseQuery::default()).expect("a valid query");
        assert_eq!(params.first, None);
        assert!(params.sort_by.is_none());
        assert!(params.genre.is_none());
        assert!(params.library_id.is_none());
    }
}
