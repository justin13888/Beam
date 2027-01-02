//! The wire layer's time types, and the one place they meet the domain's.
//!
//! Wire models carry jiff's `Timestamp` and `civil::Date`, which Kynos's
//! `time-jiff1` feature maps onto the same `date-time` and `date` schemas
//! chrono's types had, so the published document does not change (#509). The
//! domain, the index and the entities still speak chrono, so every value that
//! crosses between the two is converted here and nowhere else.
//!
//! The wire spelling is RFC 3339 in UTC with a `Z` offset, at full
//! nanosecond resolution, as before. The one difference is cosmetic: chrono
//! pads a fractional second to 3, 6 or 9 digits, where jiff writes the fewest
//! digits that hold it (`.12` rather than `.120`). Both spell the same instant
//! and every RFC 3339 reader accepts both; the tests below prove that.

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use jiff::Timestamp;
use jiff::civil::Date;

/// The largest nanosecond-of-second jiff accepts.
const LAST_NANOSECOND: u32 = 999_999_999;

/// A domain instant as the wire carries it.
///
/// chrono reaches years jiff cannot (jiff stops at -9999 and 9999), so an
/// instant beyond them saturates to jiff's nearest bound rather than failing a
/// whole response over a value no stored timestamp holds. chrono's leap second
/// (a nanosecond count past one second) reads as the second's last
/// nanosecond, since jiff has no leap seconds.
pub(crate) fn timestamp(value: DateTime<Utc>) -> Timestamp {
    let second = value.timestamp();
    let nanosecond = value.timestamp_subsec_nanos().min(LAST_NANOSECOND);
    let nanosecond = i32::try_from(nanosecond).expect("a nanosecond-of-second below 1e9 fits i32");
    Timestamp::new(second, nanosecond).unwrap_or(if second < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

/// A wire instant as the domain takes it. chrono reaches further than jiff both
/// ways, so this cannot fail.
pub(crate) fn instant(value: Timestamp) -> DateTime<Utc> {
    DateTime::from_timestamp(value.as_second(), 0)
        .expect("every jiff instant is within chrono's range")
        + chrono::TimeDelta::nanoseconds(value.subsec_nanosecond().into())
}

/// A domain calendar date as the wire carries it, saturating at jiff's year
/// bounds exactly as [`timestamp`] does.
pub(crate) fn date(value: NaiveDate) -> Date {
    let year = value.year();
    let month = i8::try_from(value.month()).expect("a month fits i8");
    let day = i8::try_from(value.day()).expect("a day of the month fits i8");
    i16::try_from(year)
        .ok()
        .and_then(|year| Date::new(year, month, day).ok())
        .unwrap_or(if year < 0 { Date::MIN } else { Date::MAX })
}

/// A wire calendar date as the domain takes it. Every jiff date is one chrono
/// can hold, so this cannot fail.
pub(crate) fn naive_date(value: Date) -> NaiveDate {
    NaiveDate::from_ymd_opt(
        i32::from(value.year()),
        u32::from(value.month().unsigned_abs()),
        u32::from(value.day().unsigned_abs()),
    )
    .expect("every jiff date is within chrono's range")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The seconds both RFC 3339 and jiff can hold: from 0000-01-01 up to
    /// jiff's `Timestamp::MAX`, which stops about a day short of the end of
    /// 9999 (9999-12-30T22:00:00Z) and is below RFC 3339's own ceiling. An
    /// instant past it saturates, which is the saturation test's subject,
    /// not this one's.
    fn rfc3339_seconds() -> std::ops::RangeInclusive<i64> {
        -62_167_219_200..=Timestamp::MAX.as_second()
    }

    fn chrono_instant(second: i64, nanosecond: u32) -> DateTime<Utc> {
        DateTime::from_timestamp(second, nanosecond).expect("within chrono's range")
    }

    /// The text with any fractional second stripped of trailing zeros: the
    /// one place chrono's spelling and jiff's may differ.
    fn without_trailing_fraction_zeros(text: &str) -> String {
        let body = text.strip_suffix('Z').expect("both write UTC as Z");
        match body.split_once('.') {
            Some((whole, fraction)) => {
                let fraction = fraction.trim_end_matches('0');
                if fraction.is_empty() {
                    format!("{whole}Z")
                } else {
                    format!("{whole}.{fraction}Z")
                }
            }
            None => format!("{body}Z"),
        }
    }

    proptest! {
        /// What the server used to write, the wire type reads as the same
        /// instant; what it writes now, chrono reads back unchanged; and the
        /// two spellings differ at most in a fractional second's trailing
        /// zeros. A client that parsed the old format parses the new one.
        #[test]
        fn timestamps_round_trip_through_both_representations(
            second in rfc3339_seconds(),
            nanosecond in 0..=LAST_NANOSECOND,
        ) {
            let domain = chrono_instant(second, nanosecond);
            let wire = timestamp(domain);

            let old_text = serde_json::to_value(domain).expect("serializes");
            let new_text = serde_json::to_value(wire).expect("serializes");

            let read_old: Timestamp = serde_json::from_value(old_text.clone()).expect("jiff reads chrono's text");
            prop_assert_eq!(read_old, wire);
            let read_new: DateTime<Utc> = serde_json::from_value(new_text.clone()).expect("chrono reads jiff's text");
            prop_assert_eq!(read_new, domain);
            prop_assert_eq!(instant(wire), domain);

            let old_text = old_text.as_str().expect("a string").to_owned();
            let new_text = new_text.as_str().expect("a string").to_owned();
            prop_assert_eq!(
                without_trailing_fraction_zeros(&old_text),
                without_trailing_fraction_zeros(&new_text)
            );
        }

        /// A calendar date is spelled identically by both, and survives the
        /// trip to the wire and back.
        #[test]
        fn dates_spell_identically_and_round_trip(
            days in 0_i32..=3_652_058, // 0000-01-01 through 9999-12-31
        ) {
            let domain = NaiveDate::from_ymd_opt(0, 1, 1)
                .expect("a valid date")
                .checked_add_days(chrono::Days::new(u64::try_from(days).expect("non-negative")))
                .expect("within range");
            let wire = date(domain);

            prop_assert_eq!(
                serde_json::to_value(domain).expect("serializes"),
                serde_json::to_value(wire).expect("serializes")
            );
            prop_assert_eq!(naive_date(wire), domain);
        }
    }

    /// The spellings agree exactly wherever chrono's padding adds nothing:
    /// whole seconds, and fractions that fill their 3, 6 or 9 digits.
    #[test]
    fn spellings_agree_where_the_fraction_has_no_trailing_zero() {
        for (second, nanosecond, text) in [
            (0, 0, "1970-01-01T00:00:00Z"),
            (1_700_000_000, 123_000_000, "2023-11-14T22:13:20.123Z"),
            (1_700_000_000, 123_456_000, "2023-11-14T22:13:20.123456Z"),
            (1_700_000_000, 123_456_789, "2023-11-14T22:13:20.123456789Z"),
            (-1, 999_000_000, "1969-12-31T23:59:59.999Z"),
        ] {
            let domain = chrono_instant(second, nanosecond);
            assert_eq!(serde_json::to_value(domain).expect("serializes"), text);
            assert_eq!(
                serde_json::to_value(timestamp(domain)).expect("serializes"),
                text
            );
        }
    }

    /// The one spelling difference the module documents, pinned so a jiff
    /// release that changes it is noticed rather than shipped.
    #[test]
    fn only_a_fractions_trailing_zeros_are_spelled_differently() {
        let domain = chrono_instant(1_700_000_000, 120_000_000);
        assert_eq!(
            serde_json::to_value(domain).expect("serializes"),
            "2023-11-14T22:13:20.120Z"
        );
        assert_eq!(
            serde_json::to_value(timestamp(domain)).expect("serializes"),
            "2023-11-14T22:13:20.12Z"
        );
    }

    /// The round trip's upper bound is jiff's last instant, and that instant
    /// converts exactly rather than saturating. Saturation also yields
    /// `Timestamp::MAX`, so equality alone cannot tell the two apart: the
    /// wire text must read back in chrono as the same instant, and the
    /// instant just before it must convert to something below the bound.
    #[test]
    fn jiffs_last_instant_converts_exactly() {
        let last = chrono_instant(*rfc3339_seconds().end(), LAST_NANOSECOND);
        let wire = timestamp(last);
        assert_eq!(wire, Timestamp::MAX);

        let text = serde_json::to_value(wire).expect("serializes");
        let read_back: DateTime<Utc> = serde_json::from_value(text).expect("chrono reads it");
        assert_eq!(read_back, last);

        let previous = chrono_instant(*rfc3339_seconds().end(), LAST_NANOSECOND - 1);
        assert_eq!(
            timestamp(previous),
            Timestamp::new(*rfc3339_seconds().end(), 999_999_998).expect("valid")
        );
        assert_ne!(timestamp(previous), Timestamp::MAX);
    }

    #[test]
    fn instants_beyond_jiffs_years_saturate_to_its_bounds() {
        assert_eq!(timestamp(DateTime::<Utc>::MIN_UTC), Timestamp::MIN);
        assert_eq!(timestamp(DateTime::<Utc>::MAX_UTC), Timestamp::MAX);
    }

    #[test]
    fn dates_beyond_jiffs_years_saturate_to_its_bounds() {
        assert_eq!(date(NaiveDate::MIN), Date::MIN);
        assert_eq!(date(NaiveDate::MAX), Date::MAX);
        let first_unrepresentable = NaiveDate::from_ymd_opt(10_000, 1, 1).expect("valid in chrono");
        assert_eq!(date(first_unrepresentable), Date::MAX);
    }

    #[test]
    fn a_leap_second_reads_as_the_last_nanosecond_of_its_second() {
        let leap = chrono_instant(1_483_228_799, 1_500_000_000);
        assert_eq!(
            timestamp(leap),
            Timestamp::new(1_483_228_799, 999_999_999).expect("valid")
        );
    }

    #[test]
    fn jiffs_extreme_dates_convert_to_chrono() {
        for wire in [Date::MIN, Date::MAX] {
            assert_eq!(date(naive_date(wire)), wire);
        }
    }
}
