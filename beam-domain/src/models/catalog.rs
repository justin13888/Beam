//! The catalogue read model: one ordered, filtered, paged listing of every
//! browsable title, movies and shows together (issue #187).
//!
//! Browse and search are one question -- "which titles, in what order, from
//! where" -- asked of two tables. Answering it per table and merging in memory
//! is what used to load the whole library for every page. These types state the
//! question once so the store can answer it with one ordered, limited query.
//!
//! A page boundary is a [`CatalogPosition`]: the sort key of a row plus its
//! `(id, kind)` tie-break. Positions are values, not offsets, so a page after
//! a position still starts in the right place when rows before it have been
//! added or removed since -- including the row the position was taken from.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::models::language_preferences::LanguageCode;

/// Whether a catalogue entry is a film or a series.
///
/// Ordered `Movie` before `Show`, the order their lowercase names sort in, so
/// the in-memory ordering and the SQL `kind` text column agree on the last
/// tie-break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TitleKind {
    Movie,
    Show,
}

impl TitleKind {
    /// The spelling the SQL read model projects and a cursor carries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Show => "show",
        }
    }

    /// The inverse of [`Self::as_str`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "show" => Some(Self::Show),
            _ => None,
        }
    }
}

/// What the catalogue can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatalogSortField {
    /// Display title, case-insensitively.
    Title,
    /// Release year; titles without one sort last.
    Year,
    /// Provider rating; unrated titles sort last.
    Rating,
    /// When the title was first indexed.
    DateAdded,
    /// Runtime in minutes; shows, and films without one, sort last.
    Runtime,
    /// How far the title is from the filters' `query`: trigram distance, so
    /// ascending is best match first. Only a listing with a query has one;
    /// any other is refused (see
    /// [`crate::repositories::catalog::unranked_relevance`]).
    Relevance,
}

/// Which way a sort runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Asc,
    Desc,
}

/// A complete ordering: the field, its direction, and -- implicitly -- the
/// `(id, kind)` tie-break in the same direction, so no two titles are ever
/// equal and a page boundary is always exact.
///
/// The id breaks ties before the kind so that, within one kind's table, the
/// order is `(key, id)` -- the shape of the index a page is read through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CatalogSort {
    pub field: CatalogSortField,
    pub direction: SortDirection,
}

/// A title's value for one sort field.
///
/// The nullable fields carry `None` rather than a sentinel: a missing year is
/// not year zero, and it sorts after every present value in both directions.
#[derive(Debug, Clone, PartialEq)]
pub enum SortKey {
    /// The lowercased display title.
    Title(String),
    Year(Option<i32>),
    /// On the provider's 0-10 scale.
    Rating(Option<f32>),
    DateAdded(DateTime<Utc>),
    /// Whole minutes.
    Runtime(Option<i32>),
    /// The title's distance from the query, from 0 (the same text, ignoring
    /// case) to 1 (no trigram in common), in the single precision Postgres
    /// computes it in. Every title has one, so it is never missing.
    Relevance(f32),
}

impl SortKey {
    /// The field this key is a value of.
    #[must_use]
    pub const fn field(&self) -> CatalogSortField {
        match self {
            Self::Title(_) => CatalogSortField::Title,
            Self::Year(_) => CatalogSortField::Year,
            Self::Rating(_) => CatalogSortField::Rating,
            Self::DateAdded(_) => CatalogSortField::DateAdded,
            Self::Runtime(_) => CatalogSortField::Runtime,
            Self::Relevance(_) => CatalogSortField::Relevance,
        }
    }
}

/// One title's place in an ordering, and the boundary a page is taken from.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogPosition {
    pub kind: TitleKind,
    pub id: Uuid,
    pub key: SortKey,
}

impl CatalogPosition {
    /// Where `self` falls relative to `other` in `direction`'s display order:
    /// the key first, a missing value after every present one whichever way
    /// the sort runs, then `(id, kind)`.
    ///
    /// Keys of different fields never meet in one ordering; if they do, they
    /// compare by field so the result is still a total order.
    #[must_use]
    pub fn display_cmp(&self, other: &Self, direction: SortDirection) -> Ordering {
        fn nullable<T>(
            a: Option<T>,
            b: Option<T>,
            present: impl FnOnce(T, T) -> Ordering,
        ) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) => present(a, b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
        let directed = |ordering: Ordering| match direction {
            SortDirection::Asc => ordering,
            SortDirection::Desc => ordering.reverse(),
        };

        let key = match (&self.key, &other.key) {
            (SortKey::Title(a), SortKey::Title(b)) => directed(a.cmp(b)),
            (SortKey::DateAdded(a), SortKey::DateAdded(b)) => directed(a.cmp(b)),
            (SortKey::Year(a), SortKey::Year(b)) | (SortKey::Runtime(a), SortKey::Runtime(b)) => {
                nullable(*a, *b, |a, b| directed(a.cmp(&b)))
            }
            (SortKey::Rating(a), SortKey::Rating(b)) => {
                nullable(*a, *b, |a, b| directed(a.total_cmp(&b)))
            }
            (SortKey::Relevance(a), SortKey::Relevance(b)) => directed(a.total_cmp(b)),
            (a, b) => (a.field() as u8).cmp(&(b.field() as u8)),
        };
        key.then_with(|| directed((self.id, self.kind).cmp(&(other.id, other.kind))))
    }
}

/// Which titles are listed. Every filter narrows; none is set by default.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatalogFilters {
    /// Only films, or only series.
    pub kind: Option<TitleKind>,
    /// Titles resembling this text (trigram similarity, or containing it).
    pub query: Option<String>,
    /// Titles carrying the genre with this slug
    /// (see [`crate::models::genre::slugify`]).
    pub genre_slug: Option<String>,
    /// Signed, as the `year` columns are: a bound the column cannot hold is
    /// refused where the request is read, never wrapped into one it can.
    pub year: Option<i32>,
    pub year_from: Option<i32>,
    pub year_to: Option<i32>,
    /// Minimum rating on the provider's 0-10 scale, in the single precision
    /// the rating is stored in; an unrated title counts as 0.
    pub min_rating: Option<f32>,
    /// Titles with a present file carrying an audio track in this language.
    pub audio_language: Option<LanguageCode>,
    /// Titles with a present file that has full subtitles in this language,
    /// embedded in it or in a file beside it. A forced track is not full
    /// subtitles. With `audio_language` too, one file must carry both.
    pub subtitle_language: Option<LanguageCode>,
}

/// The languages a listing can be narrowed to: those
/// [`CatalogFilters::audio_language`] and
/// [`CatalogFilters::subtitle_language`] each match some title for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogLanguages {
    pub audio: BTreeSet<LanguageCode>,
    pub subtitle: BTreeSet<LanguageCode>,
}

/// Which side of a position a page is taken from.
#[derive(Debug, Clone, PartialEq)]
pub enum Seek {
    /// The first rows after the position, or from the start.
    Forward(Option<CatalogPosition>),
    /// The last rows before the position, or before the end. Still returned
    /// in display order.
    Backward(Option<CatalogPosition>),
}

/// One page request against the catalogue.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogQuery {
    pub filters: CatalogFilters,
    /// Whose listing this is: only the titles the policy admits are listed
    /// (issue #263), before any filter, sort or seek reads them.
    pub access: crate::models::access::AccessPolicy,
    pub sort: CatalogSort,
    pub seek: Seek,
    /// At most this many rows. Never zero: an empty page is asked for by not
    /// asking.
    pub limit: NonZeroU32,
}

impl CatalogQuery {
    /// The position this query seeks from, if any.
    #[must_use]
    pub fn position(&self) -> Option<&CatalogPosition> {
        match &self.seek {
            Seek::Forward(position) | Seek::Backward(position) => position.as_ref(),
        }
    }
}

/// How many seasons and episodes a show has, for a browse tile that does not
/// load them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShowChildCounts {
    pub seasons: u32,
    pub episodes: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(kind: TitleKind, id: u128, key: SortKey) -> CatalogPosition {
        CatalogPosition {
            kind,
            id: Uuid::from_u128(id),
            key,
        }
    }

    /// A missing value sorts after every present one in both directions;
    /// present values follow the direction; ties fall to `(id, kind)` in the
    /// direction too.
    #[test]
    fn display_order_puts_missing_values_last_either_way() {
        let cases = [
            (SortDirection::Asc, Some(1), Some(2), Ordering::Less),
            (SortDirection::Desc, Some(1), Some(2), Ordering::Greater),
            (SortDirection::Asc, None, Some(2), Ordering::Greater),
            (SortDirection::Desc, None, Some(2), Ordering::Greater),
            (SortDirection::Asc, Some(2), None, Ordering::Less),
            (SortDirection::Desc, Some(2), None, Ordering::Less),
        ];
        for (direction, a, b, expected) in cases {
            let left = at(TitleKind::Movie, 1, SortKey::Year(a));
            let right = at(TitleKind::Movie, 2, SortKey::Year(b));
            assert_eq!(
                left.display_cmp(&right, direction),
                expected,
                "{direction:?} {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn equal_keys_fall_to_id_then_kind_in_the_sort_direction() {
        // The id decides before the kind: a show with the lower id sorts
        // first ascending although `Movie` sorts before `Show`.
        let movie = at(TitleKind::Movie, 9, SortKey::Year(None));
        let show = at(TitleKind::Show, 1, SortKey::Year(None));
        assert_eq!(show.display_cmp(&movie, SortDirection::Asc), Ordering::Less);
        assert_eq!(
            show.display_cmp(&movie, SortDirection::Desc),
            Ordering::Greater
        );

        // Only a shared id falls to the kind, in the direction too.
        let movie = at(TitleKind::Movie, 1, SortKey::Title("same".into()));
        let show = at(TitleKind::Show, 1, SortKey::Title("same".into()));
        assert_eq!(movie.display_cmp(&show, SortDirection::Asc), Ordering::Less);
        assert_eq!(
            movie.display_cmp(&show, SortDirection::Desc),
            Ordering::Greater
        );
    }

    /// Relevance is a distance: ascending puts the closest title first, and
    /// the distance decides before the id does.
    #[test]
    fn relevance_runs_closest_first_ascending() {
        let near = at(TitleKind::Movie, 2, SortKey::Relevance(0.0));
        let far = at(TitleKind::Movie, 1, SortKey::Relevance(0.5));
        assert_eq!(near.display_cmp(&far, SortDirection::Asc), Ordering::Less);
        assert_eq!(
            near.display_cmp(&far, SortDirection::Desc),
            Ordering::Greater
        );
    }

    /// A small domain, so generated positions collide on key, id and kind
    /// often enough for the equal and transitive cases to be exercised.
    fn any_position() -> impl proptest::strategy::Strategy<Value = CatalogPosition> {
        use proptest::prelude::*;
        let float = proptest::sample::select(vec![0.0_f32, 0.25, 0.5, 1.0, 7.5]);
        let small = proptest::option::of(0_i32..3);
        let key = prop_oneof![
            proptest::sample::select(vec!["a", "b", "c"]).prop_map(|t| SortKey::Title(t.into())),
            small.clone().prop_map(SortKey::Year),
            proptest::option::of(float.clone()).prop_map(SortKey::Rating),
            (0_i64..3).prop_map(|s| SortKey::DateAdded(
                DateTime::from_timestamp(s, 0).expect("in range")
            )),
            small.prop_map(SortKey::Runtime),
            float.prop_map(SortKey::Relevance),
        ];
        let kind = proptest::sample::select(vec![TitleKind::Movie, TitleKind::Show]);
        (kind, 0_u128..3, key).prop_map(|(kind, id, key)| at(kind, id, key))
    }

    fn any_direction() -> impl proptest::strategy::Strategy<Value = SortDirection> {
        proptest::sample::select(vec![SortDirection::Asc, SortDirection::Desc])
    }

    proptest::proptest! {
        /// `display_cmp` is a total order in either direction -- the property
        /// every sort and every page boundary relies on: swapping the operands
        /// reverses the answer, it is transitive, and it calls two positions
        /// equal exactly when they are the same position.
        #[test]
        fn display_order_is_a_total_order(
            a in any_position(),
            b in any_position(),
            c in any_position(),
            direction in any_direction(),
        ) {
            use proptest::prelude::*;
            let ab = a.display_cmp(&b, direction);
            prop_assert_eq!(ab, b.display_cmp(&a, direction).reverse(), "antisymmetric");
            prop_assert_eq!(ab == Ordering::Equal, a == b, "consistent with Eq");
            let bc = b.display_cmp(&c, direction);
            if ab != Ordering::Greater && bc != Ordering::Greater {
                prop_assert_ne!(a.display_cmp(&c, direction), Ordering::Greater, "transitive");
            }
            if ab == bc {
                prop_assert_eq!(a.display_cmp(&c, direction), ab, "transitive, strictly");
            }
        }
    }

    #[test]
    fn kinds_round_trip_through_their_spelling() {
        for kind in [TitleKind::Movie, TitleKind::Show] {
            assert_eq!(TitleKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(TitleKind::parse("episode"), None);
    }
}
