//! Cast, crew and people: who a title credits, people search, and what one
//! person is credited on.

use super::absolute;
use super::media::MediaKind;
use crate::api::types as wire;
use crate::servers::ServerRecord;

/// Someone a title credits, once in its cast and once in its crew however many
/// credits they have there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CreditedPerson {
    /// The person, whose own page [`crate::BeamClient::person`] fills.
    pub person_id: String,
    /// Their name.
    pub name: String,
    /// Absolute portrait URL, where the provider has one.
    pub profile_url: Option<String>,
    /// The characters they play, or the jobs they did, in the server's order;
    /// empty for a part the provider does not name.
    pub roles: Vec<String>,
}

/// Someone credited on a title in the library, as a search result lists them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PersonSummary {
    /// Stable identifier.
    pub id: String,
    /// Their name.
    pub name: String,
    /// Absolute portrait URL, where the provider has one.
    pub profile_url: Option<String>,
}

/// One page of people, by name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PersonPage {
    /// The people on this page.
    pub items: Vec<PersonSummary>,
    /// Cursor to pass as `after` to fetch the next page.
    pub end_cursor: Option<String>,
    /// Whether another page exists.
    pub has_next_page: bool,
}

/// A title one person is credited on, once however many credits they have
/// there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CreditedTitle {
    /// The title, whose page [`crate::BeamClient::media_detail`] fills.
    pub id: String,
    /// Whether it is a film or a series.
    pub kind: MediaKind,
    /// The title to display, preferring the localized form.
    pub title: String,
    /// Release year, where metadata determined one.
    pub year: Option<u32>,
    /// Absolute poster URL.
    pub poster_url: Option<String>,
    /// The characters they play on it, or the jobs they did.
    pub roles: Vec<String>,
}

/// One person and the titles in the library they are credited on, newest
/// first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PersonDetail {
    /// Stable identifier.
    pub id: String,
    /// Their name.
    pub name: String,
    /// Absolute portrait URL, where the provider has one.
    pub profile_url: Option<String>,
    /// The titles they are in the cast of.
    pub cast: Vec<CreditedTitle>,
    /// The titles they are in the crew of.
    pub crew: Vec<CreditedTitle>,
}

/// Fold credits so that each `key` comes once, where it first came, with every
/// role its credits name.
fn fold_roles<T>(
    credits: impl IntoIterator<Item = (T, Option<String>)>,
    is_same: impl Fn(&T, &T) -> bool,
    roles_of: impl Fn(&mut T) -> &mut Vec<String>,
) -> Vec<T> {
    let mut folded: Vec<T> = Vec::new();
    for (credit, role) in credits {
        let at = folded
            .iter()
            .position(|earlier| is_same(earlier, &credit))
            .unwrap_or_else(|| {
                folded.push(credit);
                folded.len() - 1
            });
        let roles = roles_of(&mut folded[at]);
        if let Some(role) = role.filter(|role| !role.is_empty() && !roles.contains(role)) {
            roles.push(role);
        }
    }
    folded
}

impl CreditedPerson {
    fn folded(credits: impl IntoIterator<Item = (Self, Option<String>)>) -> Vec<Self> {
        fold_roles(
            credits,
            |a, b| a.person_id == b.person_id,
            |person| &mut person.roles,
        )
    }

    /// A title's cast, top-billed first.
    pub(super) fn cast(credits: Vec<wire::CastCredit>, record: &ServerRecord) -> Vec<Self> {
        Self::folded(credits.into_iter().map(|credit| {
            (
                Self {
                    person_id: credit.person_id.to_string(),
                    name: credit.name,
                    profile_url: absolute(record, credit.profile_url.into_option()),
                    roles: Vec::new(),
                },
                credit.character.into_option(),
            )
        }))
    }

    /// A title's crew, in the server's order.
    pub(super) fn crew(credits: Vec<wire::CrewCredit>, record: &ServerRecord) -> Vec<Self> {
        Self::folded(credits.into_iter().map(|credit| {
            (
                Self {
                    person_id: credit.person_id.to_string(),
                    name: credit.name,
                    profile_url: absolute(record, credit.profile_url.into_option()),
                    roles: Vec::new(),
                },
                Some(credit.job),
            )
        }))
    }
}

impl CreditedTitle {
    /// Normalise a generated title, or `None` for a kind this build does not
    /// know, which it could not open.
    fn from_generated(title: wire::CreditedTitle, record: &ServerRecord) -> Option<Self> {
        let kind = match title.media_type {
            wire::TitleKind::Movie => MediaKind::Movie,
            wire::TitleKind::Show => MediaKind::Show,
            wire::TitleKind::Unknown(_) => return None,
        };
        let wire::Title {
            original,
            localized,
            ..
        } = title.title;
        Some(Self {
            id: title.id.to_string(),
            kind,
            title: localized.into_option().unwrap_or(original),
            year: title.year.into_option(),
            poster_url: absolute(record, title.poster_url.into_option()),
            roles: Vec::new(),
        })
    }

    fn folded(
        credits: impl IntoIterator<Item = (wire::CreditedTitle, Option<String>)>,
        record: &ServerRecord,
    ) -> Vec<Self> {
        fold_roles(
            credits
                .into_iter()
                .filter_map(|(title, role)| Some((Self::from_generated(title, record)?, role))),
            |a, b| a.id == b.id,
            |title| &mut title.roles,
        )
    }
}

impl PersonPage {
    /// Normalise a generated connection.
    #[must_use]
    pub fn from_generated(connection: wire::PersonConnection, record: &ServerRecord) -> Self {
        Self {
            items: connection
                .items
                .into_iter()
                .map(|person| PersonSummary {
                    id: person.id.to_string(),
                    name: person.name,
                    profile_url: absolute(record, person.profile_url.into_option()),
                })
                .collect(),
            end_cursor: connection.page_info.end_cursor.into_option(),
            has_next_page: connection.page_info.has_next_page,
        }
    }
}

impl PersonDetail {
    /// Normalise a generated person.
    #[must_use]
    pub fn from_generated(person: wire::PersonDetail, record: &ServerRecord) -> Self {
        Self {
            id: person.id.to_string(),
            name: person.name,
            profile_url: absolute(record, person.profile_url.into_option()),
            cast: CreditedTitle::folded(
                person
                    .cast
                    .into_iter()
                    .map(|credit| (credit.title, credit.character.into_option())),
                record,
            ),
            crew: CreditedTitle::folded(
                person
                    .crew
                    .into_iter()
                    .map(|credit| (credit.title, Some(credit.job))),
                record,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::MediaDetail;
    use crate::catalog::test_support::{detail, record};

    const PERSON: &str = r#"{"id":"a0000000-0000-4000-8000-000000000001","name":"Lana Wachowski",
        "profile_url":"/v1/artwork/person/a/profile",
        "cast":[
            {"title":{"id":"10000000-0000-4000-8000-000000000009","media_type":"podcast",
                "title":{"original":"From a newer server"}},"billing_order":0},
            {"title":{"id":"10000000-0000-4000-8000-000000000001","media_type":"movie",
                "title":{"original":"Un documentaire","localized":"A Documentary"}},"billing_order":3}
        ],
        "crew":[
            {"title":{"id":"10000000-0000-4000-8000-000000000002","media_type":"show","year":2015,
                "title":{"original":"Sense8"},"poster_url":"/v1/artwork/show/s/poster"},"job":"Creator"},
            {"title":{"id":"10000000-0000-4000-8000-000000000003","media_type":"movie","year":1999,
                "title":{"original":"The Matrix"}},"job":"Director"},
            {"title":{"id":"10000000-0000-4000-8000-000000000003","media_type":"movie","year":1999,
                "title":{"original":"The Matrix"}},"job":"Writer"}
        ]}"#;

    #[test]
    fn a_person_has_each_title_once_with_every_role_on_it() {
        let person = PersonDetail::from_generated(serde_json::from_str(PERSON).unwrap(), &record());
        assert_eq!(
            person.profile_url.as_deref(),
            Some("https://beam.local:8000/v1/artwork/person/a/profile")
        );
        let listed = |titles: &[CreditedTitle]| {
            titles
                .iter()
                .map(|title| (title.title.clone(), title.kind, title.roles.join(", ")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            listed(&person.cast),
            [("A Documentary".to_owned(), MediaKind::Movie, String::new())],
            "a title of a kind this build cannot open is left out"
        );
        assert_eq!(
            listed(&person.crew),
            [
                ("Sense8".to_owned(), MediaKind::Show, "Creator".to_owned()),
                (
                    "The Matrix".to_owned(),
                    MediaKind::Movie,
                    "Director, Writer".to_owned()
                ),
            ]
        );
        assert_eq!(person.crew[1].poster_url, None);
    }

    #[test]
    fn a_title_credits_each_person_once_and_names_a_films_collection() {
        let film = detail(
            r#"{"media_type":"movie","id":"10000000-0000-4000-8000-000000000003",
            "title":{"original":"The Matrix"},"genres":[],
            "user_state":{"played":false,"position_secs":0.0,"play_count":0},
            "collection":{"id":"c0000000-0000-4000-8000-000000000001","name":"The Matrix Collection"},
            "cast":[
                {"person_id":"a0000000-0000-4000-8000-000000000002","name":"Keanu Reeves",
                 "character":"Neo","profile_url":"/v1/artwork/person/k/profile","billing_order":0},
                {"person_id":"a0000000-0000-4000-8000-000000000003","name":"An Extra","billing_order":1}
            ],
            "crew":[
                {"person_id":"a0000000-0000-4000-8000-000000000001","name":"Lana Wachowski","job":"Director"},
                {"person_id":"a0000000-0000-4000-8000-000000000001","name":"Lana Wachowski","job":"Writer"}
            ]}"#,
        );
        let MediaDetail::Movie {
            cast,
            crew,
            collection,
            ..
        } = film
        else {
            panic!("a film");
        };
        assert_eq!(cast[0].roles, ["Neo"]);
        assert_eq!(
            cast[0].profile_url.as_deref(),
            Some("https://beam.local:8000/v1/artwork/person/k/profile")
        );
        assert_eq!((cast[1].roles.len(), &cast[1].profile_url), (0, &None));
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0].roles, ["Director", "Writer"]);
        assert_eq!(
            collection.map(|collection| collection.name).as_deref(),
            Some("The Matrix Collection")
        );
    }
}
