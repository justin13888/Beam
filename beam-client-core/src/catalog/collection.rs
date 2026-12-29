//! Provider collections: the franchises the library's films are grouped into.

use super::absolute;
use super::media::MediaSummary;
use crate::api::types as wire;
use crate::servers::ServerRecord;

/// The collection a film is in, as its page names it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CollectionRef {
    /// Stable identifier, which [`crate::BeamClient::collection`] takes.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// A collection as a grid lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CollectionSummary {
    /// Stable identifier.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Absolute poster URL, where the provider has one.
    pub poster_url: Option<String>,
    /// How many of its films the viewer may see.
    pub movie_count: u32,
}

/// One page of collections, by name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CollectionPage {
    /// The collections on this page.
    pub items: Vec<CollectionSummary>,
    /// Cursor to pass as `after` to fetch the next page.
    pub end_cursor: Option<String>,
    /// Whether another page exists.
    pub has_next_page: bool,
}

/// One collection and the library's films in it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CollectionDetail {
    /// Stable identifier.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Absolute poster URL, where the provider has one.
    pub poster_url: Option<String>,
    /// Absolute backdrop URL, where the provider has one.
    pub backdrop_url: Option<String>,
    /// Its films, in release order.
    pub movies: Vec<MediaSummary>,
}

impl CollectionPage {
    /// Normalise a generated connection.
    #[must_use]
    pub fn from_generated(connection: wire::CollectionConnection, record: &ServerRecord) -> Self {
        Self {
            items: connection
                .items
                .into_iter()
                .map(|collection| CollectionSummary {
                    id: collection.id.to_string(),
                    name: collection.name,
                    poster_url: absolute(record, collection.poster_url.into_option()),
                    movie_count: u32::try_from(collection.movie_count).unwrap_or(u32::MAX),
                })
                .collect(),
            end_cursor: connection.page_info.end_cursor.into_option(),
            has_next_page: connection.page_info.has_next_page,
        }
    }
}

impl CollectionDetail {
    /// Normalise a generated collection, its films in the server's order.
    #[must_use]
    pub fn from_generated(collection: wire::CollectionDetail, record: &ServerRecord) -> Self {
        Self {
            id: collection.id.to_string(),
            name: collection.name,
            poster_url: absolute(record, collection.poster_url.into_option()),
            backdrop_url: absolute(record, collection.backdrop_url.into_option()),
            movies: collection
                .movies
                .into_iter()
                .map(|movie| MediaSummary::from_collected(movie, record))
                .collect(),
        }
    }
}
