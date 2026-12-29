//! Who may see which titles (issue #263): the libraries an administrator
//! grants a user, and the highest content rating they may see.
//!
//! A title is the unit of access. A user sees a movie or show when one of the
//! libraries it was indexed in is one their policy admits, and its
//! certification is within their ceiling; every season, episode, file,
//! subtitle and piece of art of the title then follows it. A hidden title
//! answers as one that does not exist, so its existence does not leak.

use std::collections::BTreeSet;

use uuid::Uuid;

use crate::models::country::CountryCode;

/// An age band certifications are grouped into, youngest first: what a
/// user's maximum rating is expressed in, since certifications come from many
/// systems -- the MPA's film ratings, the TV Parental Guidelines, each other
/// country's board -- that a single ceiling has to compare across. Each band
/// is named here by its US certifications; [`CERTIFICATIONS`] has the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentRating {
    /// `G`, `TV-Y`, `TV-G`.
    AllAges,
    /// `TV-Y7`, `TV-Y7-FV`: for children of seven and up.
    OlderChildren,
    /// `PG`, `TV-PG`.
    ParentalGuidance,
    /// `PG-13`, `TV-14`.
    Teen,
    /// `R`, `TV-MA`.
    Mature,
    /// `NC-17`.
    Adult,
}

/// Every certification Beam recognises, in its canonical spelling, and the
/// band it falls in: the US film and TV systems, and the labels other
/// countries' boards use, which a server storing another country's ratings
/// (`BEAM_CONTENT_RATING_COUNTRY`, issue #723) holds.
///
/// The other countries' are placed by the youngest age they are for: under 7
/// is all ages, 7 to 9 older children, 10 and 11 parental guidance, 12 to
/// 15 teen, 16 and 17 mature, 18 and up adult. The stored label does not name its
/// country, so one that two countries use differently takes the older band
/// (`M`, 15 in Australia and 16 in New Zealand), and one whose meanings are
/// too far apart to share a band (`A`, for everyone in Spain and for adults in
/// India; `S`, for everyone in Finland and for adults in Lithuania) is left
/// out. A US label keeps its US band, so a country that means something older
/// by one has it stored under a name of its own ([`OLDER_THAN_US`]). A certification that is not here -- `NR`, a system not
/// listed, anything a provider invents -- is treated as no rating at all.
pub const CERTIFICATIONS: [(&str, ContentRating); 133] = [
    ("G", ContentRating::AllAges),
    ("TV-Y", ContentRating::AllAges),
    ("TV-G", ContentRating::AllAges),
    ("U", ContentRating::AllAges),
    ("TP", ContentRating::AllAges),
    ("AL", ContentRating::AllAges),
    ("L", ContentRating::AllAges),
    ("T", ContentRating::AllAges),
    ("ALL", ContentRating::AllAges),
    ("0", ContentRating::AllAges),
    ("0+", ContentRating::AllAges),
    ("5", ContentRating::AllAges),
    ("6", ContentRating::AllAges),
    ("6+", ContentRating::AllAges),
    ("6A", ContentRating::AllAges),
    ("M/3", ContentRating::AllAges),
    ("M/6", ContentRating::AllAges),
    ("TV-Y7", ContentRating::OlderChildren),
    ("TV-Y7-FV", ContentRating::OlderChildren),
    ("C8", ContentRating::OlderChildren),
    ("7", ContentRating::OlderChildren),
    ("7+", ContentRating::OlderChildren),
    ("K-7", ContentRating::OlderChildren),
    ("K7", ContentRating::OlderChildren),
    ("N-7", ContentRating::OlderChildren),
    ("7i", ContentRating::OlderChildren),
    ("7-9PG", ContentRating::OlderChildren),
    ("U/A 7+", ContentRating::OlderChildren),
    ("Från 7 år", ContentRating::OlderChildren),
    ("8", ContentRating::OlderChildren),
    ("8+", ContentRating::OlderChildren),
    ("9", ContentRating::OlderChildren),
    ("9+", ContentRating::OlderChildren),
    ("PG", ContentRating::ParentalGuidance),
    ("TV-PG", ContentRating::ParentalGuidance),
    ("10", ContentRating::ParentalGuidance),
    ("10+", ContentRating::ParentalGuidance),
    ("10A", ContentRating::ParentalGuidance),
    ("10AP", ContentRating::ParentalGuidance),
    ("10-12PG", ContentRating::ParentalGuidance),
    ("11", ContentRating::ParentalGuidance),
    ("11+", ContentRating::ParentalGuidance),
    ("Från 11 år", ContentRating::ParentalGuidance),
    ("PG-13", ContentRating::Teen),
    ("TV-14", ContentRating::Teen),
    ("UA", ContentRating::Teen),
    ("12", ContentRating::Teen),
    ("12+", ContentRating::Teen),
    ("12A", ContentRating::Teen),
    ("K-12", ContentRating::Teen),
    ("K12", ContentRating::Teen),
    ("12AP", ContentRating::Teen),
    ("VM12", ContentRating::Teen),
    ("PG12", ContentRating::Teen),
    ("M/12", ContentRating::Teen),
    ("PG13", ContentRating::Teen),
    ("13", ContentRating::Teen),
    ("13+", ContentRating::Teen),
    ("+13", ContentRating::Teen),
    ("13A", ContentRating::Teen),
    ("N-13", ContentRating::Teen),
    ("P13", ContentRating::Teen),
    ("R-13", ContentRating::Teen),
    ("SAM 13", ContentRating::Teen),
    ("U/A 13+", ContentRating::Teen),
    ("R13", ContentRating::Teen),
    ("RP13", ContentRating::Teen),
    ("14", ContentRating::Teen),
    ("14+", ContentRating::Teen),
    ("14A", ContentRating::Teen),
    ("N-14", ContentRating::Teen),
    ("VM14", ContentRating::Teen),
    ("M/14", ContentRating::Teen),
    ("15", ContentRating::Teen),
    ("15+", ContentRating::Teen),
    ("15A", ContentRating::Teen),
    ("B-15", ContentRating::Teen),
    ("K15", ContentRating::Teen),
    ("Från 15 år", ContentRating::Teen),
    ("R15", ContentRating::Teen),
    ("R15+", ContentRating::Teen),
    ("R", ContentRating::Mature),
    ("TV-MA", ContentRating::Mature),
    ("M", ContentRating::Mature),
    ("MA 15+", ContentRating::Mature),
    ("MA15+", ContentRating::Mature),
    ("AV15+", ContentRating::Mature),
    ("AV 15+", ContentRating::Mature),
    ("16", ContentRating::Mature),
    ("16+", ContentRating::Mature),
    ("+16", ContentRating::Mature),
    ("K-16", ContentRating::Mature),
    ("K16", ContentRating::Mature),
    ("N-16", ContentRating::Mature),
    ("R-16", ContentRating::Mature),
    ("SAM 16", ContentRating::Mature),
    ("U/A 16+", ContentRating::Mature),
    ("NC16", ContentRating::Mature),
    ("R16", ContentRating::Mature),
    ("RP16", ContentRating::Mature),
    ("M/16", ContentRating::Mature),
    ("17", ContentRating::Mature),
    ("17+", ContentRating::Mature),
    ("NC-17", ContentRating::Adult),
    ("18", ContentRating::Adult),
    ("18+", ContentRating::Adult),
    ("+18", ContentRating::Adult),
    ("18A", ContentRating::Adult),
    ("K-18", ContentRating::Adult),
    ("K18", ContentRating::Adult),
    ("N-18", ContentRating::Adult),
    ("R-18", ContentRating::Adult),
    ("RP18", ContentRating::Adult),
    ("SAM 18", ContentRating::Adult),
    ("X18", ContentRating::Adult),
    ("18SG", ContentRating::Adult),
    ("18SX", ContentRating::Adult),
    ("18PA", ContentRating::Adult),
    ("18PL", ContentRating::Adult),
    ("R18", ContentRating::Adult),
    ("R18+", ContentRating::Adult),
    ("R 18+", ContentRating::Adult),
    ("VM18", ContentRating::Adult),
    ("M18", ContentRating::Adult),
    ("M/18", ContentRating::Adult),
    ("X 18+", ContentRating::Adult),
    ("19", ContentRating::Adult),
    ("19+", ContentRating::Adult),
    ("20", ContentRating::Adult),
    ("21+", ContentRating::Adult),
    ("R21", ContentRating::Adult),
    ("R (CA)", ContentRating::Adult),
    ("R (NZ)", ContentRating::Adult),
];

/// The US labels another country means something older by, as `(alpha-2
/// country, its label, the label stored)`: `R` admits an accompanied child in
/// the US, but nobody under 18 in Canada, and only a class of persons the
/// censor names in New Zealand. Storing the bare label would hold the title to
/// the US meaning.
const OLDER_THAN_US: [(&str, &str, &str); 2] = [("CA", "R", "R (CA)"), ("NZ", "R", "R (NZ)")];

/// What providers send for a title a country's board has not rated, rather
/// than sending nothing.
const NOT_RATED: [&str; 4] = ["NR", "UR", "Not Rated", "Unrated"];

/// The longest certification the store keeps (`*_content_rating_length`).
pub const MAX_CERTIFICATION_CHARS: usize = 32;

impl ContentRating {
    /// Every band, youngest first.
    pub const ALL: [Self; 6] = [
        Self::AllAges,
        Self::OlderChildren,
        Self::ParentalGuidance,
        Self::Teen,
        Self::Mature,
        Self::Adult,
    ];

    /// The spelling the store and the wire carry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllAges => "all_ages",
            Self::OlderChildren => "older_children",
            Self::ParentalGuidance => "parental_guidance",
            Self::Teen => "teen",
            Self::Mature => "mature",
            Self::Adult => "adult",
        }
    }

    /// The inverse of [`Self::as_str`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|band| band.as_str() == value)
    }

    /// The band a stored certification falls in: `None` for one Beam does not
    /// recognise. Exact, on the canonical spelling [`normalize_certification`]
    /// stores, so that the store's `IN` over [`Self::certifications_within`]
    /// and this agree on every value.
    #[must_use]
    pub fn of_certification(certification: &str) -> Option<Self> {
        CERTIFICATIONS
            .iter()
            .find(|(label, _)| *label == certification)
            .map(|(_, band)| *band)
    }

    /// Every certification this band admits as a ceiling: its own and every
    /// younger band's.
    pub fn certifications_within(self) -> impl Iterator<Item = &'static str> {
        CERTIFICATIONS
            .iter()
            .filter(move |(_, band)| *band <= self)
            .map(|(label, _)| *label)
    }
}

/// A provider's certification as the store keeps it: trimmed, a recognised
/// one in its canonical spelling whatever its case, anything else as given.
/// `None` for an empty one, and for one longer than
/// [`MAX_CERTIFICATION_CHARS`], which no real certification is.
#[must_use]
pub fn normalize_certification(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_CERTIFICATION_CHARS {
        return None;
    }
    let canonical = CERTIFICATIONS
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(trimmed))
        .map_or(trimmed, |(label, _)| label);
    Some(canonical.to_string())
}

/// `raw` as the store keeps it when `country` gave it: normalized, and told
/// apart from a US label that means something younger ([`OLDER_THAN_US`]).
fn certification_of(country: CountryCode, raw: &str) -> Option<String> {
    let label = normalize_certification(raw)?;
    let own = OLDER_THAN_US
        .iter()
        .find(|(code, theirs, _)| *code == country.alpha2() && *theirs == label)
        .map(|(_, _, stored)| (*stored).to_string());
    Some(own.unwrap_or(label))
}

/// The certification a title is stored with (issue #723): `country`'s, else
/// the US one, else none -- and a title with none is hidden from a user under
/// a ceiling. `rated_in` answers what a provider lists for a country; a blank
/// entry, or one saying the title is not rated there, is no certification.
#[must_use]
pub fn choose_certification<'a, I>(
    country: CountryCode,
    rated_in: impl Fn(CountryCode) -> I,
) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    [country, CountryCode::US]
        .into_iter()
        .flat_map(|rated| {
            rated_in(rated)
                .into_iter()
                .filter_map(move |raw| certification_of(rated, raw))
        })
        .find(|label| {
            !NOT_RATED
                .iter()
                .any(|unrated| unrated.eq_ignore_ascii_case(label))
        })
}

/// Which libraries a user may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryAccess {
    /// Every library, those created later included.
    All,
    /// Only these. Empty is a user who sees no library at all.
    Only(BTreeSet<Uuid>),
}

/// What an administrator restricted one user to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPolicy {
    pub libraries: LibraryAccess,
    /// The highest band the user may see; `None` for no ceiling. Under a
    /// ceiling a title with no recognised certification is hidden: an unrated
    /// title is not known to be within it.
    pub max_rating: Option<ContentRating>,
}

impl Default for AccessPolicy {
    fn default() -> Self {
        Self::unrestricted()
    }
}

impl AccessPolicy {
    /// Every library, no ceiling: a user no administrator restricted.
    #[must_use]
    pub const fn unrestricted() -> Self {
        Self {
            libraries: LibraryAccess::All,
            max_rating: None,
        }
    }

    /// Whether the policy admits every title, so a check need read nothing.
    #[must_use]
    pub fn is_unrestricted(&self) -> bool {
        matches!(self.libraries, LibraryAccess::All) && self.max_rating.is_none()
    }

    /// Whether the user may see the library `library_id`.
    #[must_use]
    pub fn admits_library(&self, library_id: Uuid) -> bool {
        match &self.libraries {
            LibraryAccess::All => true,
            LibraryAccess::Only(granted) => granted.contains(&library_id),
        }
    }

    /// Whether a title certified `certification` is within the ceiling.
    #[must_use]
    pub fn admits_certification(&self, certification: Option<&str>) -> bool {
        match self.max_rating {
            None => true,
            Some(ceiling) => certification
                .and_then(ContentRating::of_certification)
                .is_some_and(|band| band <= ceiling),
        }
    }

    /// Whether the user may see a title indexed in `libraries` and certified
    /// `certification`. A title indexed in no library is admitted only by a
    /// policy covering every library.
    #[must_use]
    pub fn admits_title(&self, libraries: &BTreeSet<Uuid>, certification: Option<&str>) -> bool {
        let in_library = match &self.libraries {
            LibraryAccess::All => true,
            LibraryAccess::Only(granted) => !granted.is_disjoint(libraries),
        };
        in_library && self.admits_certification(certification)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn library(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn only(ids: &[u128]) -> LibraryAccess {
        LibraryAccess::Only(ids.iter().copied().map(library).collect())
    }

    #[test]
    fn each_band_round_trips_through_its_stored_spelling() {
        for band in ContentRating::ALL {
            assert_eq!(ContentRating::parse(band.as_str()), Some(band));
        }
        assert_eq!(ContentRating::parse("PG-13"), None);
    }

    #[test]
    fn the_bands_run_youngest_first() {
        let mut sorted = ContentRating::ALL;
        sorted.sort();
        assert_eq!(sorted, ContentRating::ALL);
    }

    /// A film rating and a TV rating meant for the same audience share a
    /// band, so one ceiling compares across both systems.
    #[test]
    fn film_and_tv_certifications_for_one_audience_share_a_band() {
        for (film, tv) in [
            ("G", "TV-G"),
            ("PG", "TV-PG"),
            ("PG-13", "TV-14"),
            ("R", "TV-MA"),
        ] {
            assert_eq!(
                ContentRating::of_certification(film),
                ContentRating::of_certification(tv),
                "{film} and {tv}"
            );
        }
        assert!(
            ContentRating::of_certification("NC-17") > ContentRating::of_certification("TV-MA")
        );
        assert!(ContentRating::of_certification("TV-Y7") < ContentRating::of_certification("PG"));
    }

    #[test]
    fn an_unrecognised_or_non_canonical_certification_has_no_band() {
        for certification in ["NR", "Unrated", "A", "S", "pg-13", " PG", ""] {
            assert_eq!(
                ContentRating::of_certification(certification),
                None,
                "{certification:?}"
            );
        }
    }

    /// Another country's label is held to the ceiling as the US one for the
    /// same audience is, so storing that country's ratings neither hides
    /// everything from a restricted user nor lets an adult film past.
    #[test]
    fn another_countrys_certification_falls_in_the_band_of_its_age() {
        for (label, us) in [
            ("U", "G"),
            ("10", "PG"),
            ("12A", "PG-13"),
            ("15", "PG-13"),
            ("MA 15+", "R"),
            ("16", "R"),
            ("18", "NC-17"),
            // As TMDB spells Australian and Finnish TV's.
            ("AV 15+", "R"),
            ("K7", "TV-Y7"),
            ("K12", "PG-13"),
            ("K16", "R"),
            ("K18", "NC-17"),
        ] {
            assert_eq!(
                ContentRating::of_certification(label),
                ContentRating::of_certification(us),
                "{label}"
            );
        }
    }

    /// A label countries share must not admit a title to a viewer younger than
    /// the country that gave it allows: each is held here to a ceiling just
    /// below the band of the age TMDB documents for it there.
    #[test]
    fn a_label_countries_share_never_admits_below_the_age_it_has_in_any() {
        for (country, label, just_below) in [
            ("LT", "S", ContentRating::Mature),
            ("IN", "S", ContentRating::Mature),
            ("IN", "A", ContentRating::Mature),
            ("CA", "R", ContentRating::Mature),
            ("CA", "r", ContentRating::Mature),
            ("NZ", "R", ContentRating::Mature),
            ("US", "R", ContentRating::Teen),
            ("NZ", "M", ContentRating::Teen),
            ("GR", "K12", ContentRating::ParentalGuidance),
            ("FI", "K12", ContentRating::ParentalGuidance),
        ] {
            let country = CountryCode::parse(country).unwrap();
            let stored =
                choose_certification(country, |wanted| (wanted == country).then_some(label));
            let policy = AccessPolicy {
                libraries: LibraryAccess::All,
                max_rating: Some(just_below),
            };
            assert!(
                !policy.admits_certification(stored.as_deref()),
                "{label} in {country:?}, stored as {stored:?}"
            );
        }
    }

    /// Canada's `R` is an adult's, yet recognised; the US one standing in for a
    /// title Canada did not rate, and the US one at home, are still the US's.
    #[test]
    fn a_us_label_another_country_means_older_by_keeps_both_meanings() {
        let canada = CountryCode::parse("CA").unwrap();
        let rated = |country, by: CountryCode| {
            choose_certification(country, |wanted| (wanted == by).then_some("R"))
                .as_deref()
                .and_then(ContentRating::of_certification)
        };
        assert_eq!(rated(canada, canada), Some(ContentRating::Adult));
        assert_eq!(rated(canada, CountryCode::US), Some(ContentRating::Mature));
        assert_eq!(
            rated(CountryCode::US, CountryCode::US),
            Some(ContentRating::Mature)
        );
    }

    /// A label listed twice, or in two cases, would be spelled one way and
    /// read another.
    #[test]
    fn no_certification_is_listed_twice() {
        let labels: BTreeSet<String> = CERTIFICATIONS
            .iter()
            .map(|(label, _)| label.to_ascii_lowercase())
            .collect();
        assert_eq!(labels.len(), CERTIFICATIONS.len());
    }

    #[test]
    fn a_title_takes_the_countrys_certification_then_the_us_one_then_none() {
        let britain = CountryCode::parse("GB").unwrap();
        let choose = |country, listed: &[(&'static str, &'static str)]| {
            choose_certification(country, |wanted| {
                listed
                    .iter()
                    .filter(|(code, _)| *code == wanted.alpha2())
                    .map(|(_, rating)| *rating)
                    .collect::<Vec<_>>()
            })
        };
        let both = [("US", "PG-13"), ("DE", "12"), ("GB", "12A")];
        assert_eq!(choose(britain, &both).as_deref(), Some("12A"));
        assert_eq!(choose(CountryCode::US, &both).as_deref(), Some("PG-13"));
        // None there, a blank one, and one saying nobody rated it: the US one.
        for listed in [
            [("US", "r"), ("DE", "16")],
            [("US", "r"), ("GB", " ")],
            [("US", "r"), ("GB", "NR")],
        ] {
            assert_eq!(choose(britain, &listed).as_deref(), Some("R"), "{listed:?}");
        }
        // Rated only elsewhere, or by nobody: unrated, never another
        // country's.
        assert_eq!(choose(britain, &[("DE", "16")]), None);
        assert_eq!(choose(CountryCode::US, &[("US", "unrated")]), None);
        assert_eq!(choose(CountryCode::US, &[("GB", "18")]), None);
    }

    #[test]
    fn normalizing_trims_and_spells_a_recognised_certification_canonically() {
        assert_eq!(
            normalize_certification("  pg-13 "),
            Some("PG-13".to_string())
        );
        assert_eq!(normalize_certification("tv-ma"), Some("TV-MA".to_string()));
        assert_eq!(normalize_certification(" 12A "), Some("12A".to_string()));
        assert_eq!(normalize_certification("   "), None);
        let long = "x".repeat(MAX_CERTIFICATION_CHARS + 1);
        assert_eq!(normalize_certification(&long), None);
        let longest = "x".repeat(MAX_CERTIFICATION_CHARS);
        assert_eq!(normalize_certification(&longest), Some(longest));
    }

    #[test]
    fn the_unrestricted_policy_admits_every_title_and_reads_nothing() {
        let policy = AccessPolicy::unrestricted();
        assert!(policy.is_unrestricted());
        assert!(policy.admits_title(&BTreeSet::new(), None));
        assert!(policy.admits_library(library(9)));
        assert_eq!(AccessPolicy::default(), policy);
    }

    #[test]
    fn either_restriction_makes_a_policy_restricted() {
        let granted = AccessPolicy {
            libraries: only(&[]),
            max_rating: None,
        };
        let ceiling = AccessPolicy {
            libraries: LibraryAccess::All,
            max_rating: Some(ContentRating::Adult),
        };
        assert!(!granted.is_unrestricted());
        assert!(!ceiling.is_unrestricted());
    }

    #[test]
    fn a_grant_admits_a_title_in_any_granted_library_and_no_other() {
        let policy = AccessPolicy {
            libraries: only(&[1, 2]),
            max_rating: None,
        };
        let held_in = |ids: &[u128]| ids.iter().copied().map(library).collect::<BTreeSet<_>>();
        assert!(policy.admits_title(&held_in(&[2, 3]), None));
        assert!(!policy.admits_title(&held_in(&[3]), None));
        assert!(!policy.admits_title(&held_in(&[]), None));
        assert!(policy.admits_library(library(1)));
        assert!(!policy.admits_library(library(3)));
    }

    #[test]
    fn a_ceiling_admits_its_band_and_younger_and_hides_the_unrated() {
        let policy = AccessPolicy {
            libraries: LibraryAccess::All,
            max_rating: Some(ContentRating::Teen),
        };
        assert!(policy.admits_certification(Some("PG-13")));
        assert!(policy.admits_certification(Some("TV-Y")));
        assert!(!policy.admits_certification(Some("R")));
        assert!(!policy.admits_certification(Some("NR")));
        assert!(!policy.admits_certification(None));
    }

    proptest! {
        /// The store filters a ceiling by `IN` over the certifications it
        /// admits; that list and the per-title check must agree on every
        /// recognised certification, or browse and detail would disagree.
        #[test]
        fn the_admitted_certifications_are_exactly_those_the_check_admits(
            ceiling in prop::sample::select(ContentRating::ALL.to_vec()),
        ) {
            let policy = AccessPolicy {
                libraries: LibraryAccess::All,
                max_rating: Some(ceiling),
            };
            let within: BTreeSet<&str> = ceiling.certifications_within().collect();
            for (certification, _) in CERTIFICATIONS {
                prop_assert_eq!(
                    within.contains(certification),
                    policy.admits_certification(Some(certification))
                );
            }
        }

        /// Whatever a provider sends, normalizing it gives a certification
        /// the store accepts, and normalizing that again changes nothing.
        #[test]
        fn normalizing_is_bounded_and_idempotent(raw in ".{0,40}") {
            if let Some(normalized) = normalize_certification(&raw) {
                prop_assert!(!normalized.is_empty());
                prop_assert!(normalized.chars().count() <= MAX_CERTIFICATION_CHARS);
                prop_assert_eq!(normalize_certification(&normalized), Some(normalized.clone()));
            }
        }
    }
}
