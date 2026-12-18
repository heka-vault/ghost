//! Timestamps as the Python daemon wrote them, so the two read each other's rows.
//!
//! SQLite columns hold `datetime.isoformat()`: `2026-10-28T20:40:26.093494+00:00`, the
//! microseconds only when they are not zero. JSON bodies hold pydantic's form, with a `Z`.
//! Both are read back.
//!
//! [`rfc3339`] is the form the API and the History file have always carried (chrono's
//! serde form before #180): `Z`, and 0, 3, 6 or 9 fractional digits.

use ::time::UtcOffset;
use ::time::format_description::well_known::Rfc3339;

pub use ::time::{Duration, OffsetDateTime};

/// Now, at microsecond precision: what Python's datetimes, the rows and the JSON carry,
/// so a value written and read back compares equal.
pub fn utcnow() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    now.replace_microsecond(now.microsecond()).unwrap_or(now)
}

/// Now, at full precision, in UTC.
pub fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

#[derive(Clone, Copy)]
enum Frac {
    /// Microseconds, when they are not zero.
    Micros,
    /// chrono's `SecondsFormat::AutoSi`: milli, micro or nanoseconds, as few as are exact.
    Auto,
}

fn stamp(dt: &OffsetDateTime, frac: Frac, utc_suffix: &str) -> String {
    let dt = dt.to_offset(UtcOffset::UTC);
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    let nanos = dt.nanosecond();
    match frac {
        Frac::Micros if dt.microsecond() != 0 => {
            out.push_str(&format!(".{:06}", dt.microsecond()));
        }
        Frac::Micros => {}
        Frac::Auto if nanos == 0 => {}
        Frac::Auto if nanos.is_multiple_of(1_000_000) => {
            out.push_str(&format!(".{:03}", nanos / 1_000_000));
        }
        Frac::Auto if nanos.is_multiple_of(1_000) => {
            out.push_str(&format!(".{:06}", nanos / 1_000))
        }
        Frac::Auto => out.push_str(&format!(".{nanos:09}")),
    }
    out.push_str(utc_suffix);
    out
}

/// `datetime.isoformat()` for an aware UTC datetime.
pub fn iso(dt: &OffsetDateTime) -> String {
    stamp(dt, Frac::Micros, "+00:00")
}

/// `datetime.fromisoformat()` for the forms Ghost writes (`+00:00`, `Z`, or naive, read
/// as UTC), and RFC 3339 in general. Always comes back in UTC.
pub fn parse_iso(s: &str) -> Option<OffsetDateTime> {
    let parsed = OffsetDateTime::parse(s, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{s}Z"), &Rfc3339))
        .ok()?;
    Some(parsed.to_offset(UtcOffset::UTC))
}

fn de_err<E: serde::de::Error>(raw: &str) -> E {
    E::custom(format!("not a datetime: {raw}"))
}

/// pydantic's JSON form: RFC 3339 with `Z`, microseconds when they are not zero.
pub mod json {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use time::OffsetDateTime;

    pub fn serialize<S: Serializer>(dt: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
        super::stamp(dt, super::Frac::Micros, "Z").serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
        let raw = String::deserialize(d)?;
        super::parse_iso(&raw).ok_or_else(|| super::de_err(&raw))
    }

    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};
        use time::OffsetDateTime;

        pub fn serialize<S: Serializer>(
            dt: &Option<OffsetDateTime>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            match dt {
                Some(dt) => super::serialize(dt, s),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<OffsetDateTime>, D::Error> {
            let raw: Option<String> = Option::deserialize(d)?;
            match raw {
                None => Ok(None),
                Some(s) => super::super::parse_iso(&s)
                    .map(Some)
                    .ok_or_else(|| super::super::de_err(&s)),
            }
        }
    }
}

/// The API's and the History file's form: RFC 3339 in UTC with `Z`, and the fewest of 0,
/// 3, 6 or 9 fractional digits that are exact (`…26Z`, `…26.120Z`, `…26.093494Z`,
/// `…26.093494123Z`). Byte for byte what chrono's serde wrote, so files and clients from
/// before #180 read the same.
pub mod rfc3339 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use time::OffsetDateTime;

    pub fn serialize<S: Serializer>(dt: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
        super::stamp(dt, super::Frac::Auto, "Z").serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
        let raw = String::deserialize(d)?;
        super::parse_iso(&raw).ok_or_else(|| super::de_err(&raw))
    }

    /// For `Option` fields: pair with `#[serde(default)]` so a missing field reads as
    /// `None`, as it does without `with`.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};
        use time::OffsetDateTime;

        pub fn serialize<S: Serializer>(
            dt: &Option<OffsetDateTime>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            match dt {
                Some(dt) => super::serialize(dt, s),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<OffsetDateTime>, D::Error> {
            let raw: Option<String> = Option::deserialize(d)?;
            match raw {
                None => Ok(None),
                Some(s) => super::super::parse_iso(&s)
                    .map(Some)
                    .ok_or_else(|| super::super::de_err(&s)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use time::macros::datetime;

    #[test]
    fn iso_matches_pythons_isoformat() {
        let dt = datetime!(2026-10-28 20:40:26 UTC);
        assert_eq!(iso(&dt), "2026-10-28T20:40:26+00:00");
        let dt = dt + Duration::microseconds(93494);
        assert_eq!(iso(&dt), "2026-10-28T20:40:26.093494+00:00");
        assert_eq!(parse_iso(&iso(&dt)), Some(dt));
        assert_eq!(
            parse_iso("2026-10-19T10:00:00Z"),
            Some(datetime!(2026-10-19 10:00:00 UTC))
        );
        assert_eq!(
            parse_iso("2026-10-19T10:00:00"),
            Some(datetime!(2026-10-19 10:00:00 UTC))
        );
        assert_eq!(
            parse_iso("2026-10-19T10:00:00.5"),
            Some(datetime!(2026-10-19 10:00:00.5 UTC))
        );
        assert_eq!(
            parse_iso("2026-10-19T12:00:00+02:00"),
            Some(datetime!(2026-10-19 10:00:00 UTC))
        );
        assert_eq!(parse_iso("yesterday"), None);
        assert_eq!(parse_iso(""), None);
    }

    #[test]
    fn utcnow_is_utc_at_microseconds() {
        let now = utcnow();
        assert_eq!(now.offset(), UtcOffset::UTC);
        assert_eq!(now.nanosecond() % 1_000, 0);
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Both {
        #[serde(with = "rfc3339")]
        api: OffsetDateTime,
        #[serde(with = "json")]
        py: OffsetDateTime,
        #[serde(default, with = "rfc3339::option")]
        maybe: Option<OffsetDateTime>,
    }

    /// Strings chrono 0.4.45 wrote (its default serde, and the pydantic-form module) for
    /// these instants, captured before the move to `time` (#180). They must serialize
    /// byte for byte the same and read back to the same instant.
    #[test]
    fn chrono_written_forms_read_and_write_back_unchanged() {
        let cases = [
            (0, "2026-10-28T20:40:26Z", "2026-10-28T20:40:26Z"),
            (
                120_000_000,
                "2026-10-28T20:40:26.120Z",
                "2026-10-28T20:40:26.120000Z",
            ),
            (
                93_494_000,
                "2026-10-28T20:40:26.093494Z",
                "2026-10-28T20:40:26.093494Z",
            ),
            (
                93_494_123,
                "2026-10-28T20:40:26.093494123Z",
                "2026-10-28T20:40:26.093494Z",
            ),
        ];
        for (nanos, api, py) in cases {
            let dt = datetime!(2026-10-28 20:40:26 UTC) + Duration::nanoseconds(nanos);
            let micros = datetime!(2026-10-28 20:40:26 UTC) + Duration::microseconds(nanos / 1000);
            let json = format!(r#"{{"api":"{api}","py":"{py}","maybe":"{api}"}}"#);
            let read: Both = serde_json::from_str(&json).unwrap();
            assert_eq!(
                read,
                Both {
                    api: dt,
                    py: micros,
                    maybe: Some(dt)
                }
            );
            assert_eq!(serde_json::to_string(&read).unwrap(), json);
            // Written from a non-UTC offset, still UTC with `Z`.
            let shifted = Both {
                api: dt.to_offset(time::macros::offset!(+2)),
                py: micros.to_offset(time::macros::offset!(-5)),
                maybe: None,
            };
            assert_eq!(
                serde_json::to_string(&shifted).unwrap(),
                format!(r#"{{"api":"{api}","py":"{py}","maybe":null}}"#)
            );
        }
        let missing: Both =
            serde_json::from_str(r#"{"api":"2026-10-28T20:40:26Z","py":"2026-10-28T20:40:26Z"}"#)
                .unwrap();
        assert_eq!(missing.maybe, None);
        assert!(serde_json::from_str::<Both>(r#"{"api":"soon","py":"x"}"#).is_err());
    }
}
