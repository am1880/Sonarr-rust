//! JSON conventions matching upstream `STJson` (`NzbDrone.Common/Serializer`):
//!
//! - camelCase member names (explicit `rename` on every DTO field);
//! - `null` members omitted (`JsonIgnoreCondition.WhenWritingNull`), i.e.
//!   `#[serde(skip_serializing_if = "Option::is_none")]`;
//! - enums as camelCase strings, read case-insensitively or as integers
//!   (`JsonStringEnumConverter(CamelCase, allowIntegerValues: true)`), see
//!   [`api_enum!`];
//! - `DateTime` as `yyyy-MM-ddTHH:mm:ssZ` in UTC (`STJUtcConverter`), see
//!   [`utc`] / [`utc_opt`];
//! - `TimeSpan` as .NET's `c` format (`STJTimeSpanConverter`), see
//!   [`TimeSpan`];
//! - indented output for controller results (`WriteIndented = true`).

use std::fmt;
use std::time::Duration;

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Declares an API enum serialised as its upstream camelCase name.
///
/// Each variant carries its wire name and upstream integer value:
/// `Variant = ("wireName", 3)`. Deserialisation accepts the name in any
/// letter case, an integer, or an integer in a string, as .NET's
/// `JsonStringEnumConverter` does. `Default` is the variant whose value is
/// 0 (the .NET default), else the first variant.
#[macro_export]
macro_rules! api_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $first:ident = ($first_wire:literal, $first_val:expr)
            $(, $variant:ident = ($wire:literal, $val:expr))* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $first,
            $($variant,)*
        }

        impl $name {
            /// Every variant, in upstream declaration order.
            pub const ALL: &'static [$name] = &[$name::$first $(, $name::$variant)*];

            /// The camelCase wire name.
            pub fn as_str(self) -> &'static str {
                match self {
                    $name::$first => $first_wire,
                    $($name::$variant => $wire,)*
                }
            }

            /// The upstream integer value.
            pub fn as_i32(self) -> i32 {
                match self {
                    $name::$first => $first_val,
                    $($name::$variant => $val,)*
                }
            }

            /// Inverse of `as_i32`.
            pub fn from_i32(value: i32) -> Option<Self> {
                if value == $first_val {
                    return Some($name::$first);
                }
                $(if value == $val {
                    return Some($name::$variant);
                })*
                None
            }

            /// Looks a variant up by name, ignoring case.
            pub fn from_name(name: &str) -> Option<Self> {
                if name.eq_ignore_ascii_case($first_wire) {
                    return Some($name::$first);
                }
                $(if name.eq_ignore_ascii_case($wire) {
                    return Some($name::$variant);
                })*
                None
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::from_i32(0).unwrap_or($name::$first)
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                $crate::json::deserialize_enum(deserializer, stringify!($name), $name::from_name, $name::from_i32)
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::json::UnknownVariant;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                $crate::json::parse_enum(s, $name::from_name, $name::from_i32)
                    .ok_or_else(|| $crate::json::UnknownVariant(s.to_string()))
            }
        }
    };
}

/// An enum value that matched no variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown enum value {0:?}")]
pub struct UnknownVariant(pub String);

/// Parses an enum from a name (any case) or an integer string.
#[doc(hidden)]
pub fn parse_enum<T>(
    s: &str,
    from_name: fn(&str) -> Option<T>,
    from_i32: fn(i32) -> Option<T>,
) -> Option<T> {
    let s = s.trim();
    from_name(s).or_else(|| s.parse::<i32>().ok().and_then(from_i32))
}

/// Shared `Deserialize` body for [`api_enum!`] types.
#[doc(hidden)]
pub fn deserialize_enum<'de, D, T>(
    deserializer: D,
    type_name: &'static str,
    from_name: fn(&str) -> Option<T>,
    from_i32: fn(i32) -> Option<T>,
) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
{
    struct EnumVisitor<T> {
        type_name: &'static str,
        from_name: fn(&str) -> Option<T>,
        from_i32: fn(i32) -> Option<T>,
    }

    impl<T> serde::de::Visitor<'_> for EnumVisitor<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "a {} name or integer value", self.type_name)
        }

        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<T, E> {
            parse_enum(v, self.from_name, self.from_i32)
                .ok_or_else(|| E::custom(format!("unknown {} value {v:?}", self.type_name)))
        }

        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<T, E> {
            i32::try_from(v)
                .ok()
                .and_then(self.from_i32)
                .ok_or_else(|| E::custom(format!("unknown {} value {v}", self.type_name)))
        }

        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<T, E> {
            i32::try_from(v)
                .ok()
                .and_then(self.from_i32)
                .ok_or_else(|| E::custom(format!("unknown {} value {v}", self.type_name)))
        }
    }

    deserializer.deserialize_any(EnumVisitor {
        type_name,
        from_name,
        from_i32,
    })
}

/// `skip_serializing_if` helper for `RestResource.Id`
/// (`JsonIgnoreCondition.WhenWritingDefault`).
pub fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// `skip_serializing_if` helper for `WhenWritingDefault` booleans.
pub fn is_false(v: &bool) -> bool {
    !*v
}

/// Formats a UTC timestamp as upstream does: `yyyy-MM-ddTHH:mm:ssZ`.
pub fn format_utc(value: &DateTime<Utc>) -> String {
    let mut buf = [0u8; 20];
    match utc_bytes(value, &mut buf) {
        Some(s) => s.to_owned(),
        None => value.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    }
}

/// `yyyy-MM-ddTHH:mm:ssZ` written into `buf` without going through
/// chrono's format-string machinery (it is on the hot path of every
/// serialised resource); `None` outside years 0–9999.
fn utc_bytes<'a>(value: &DateTime<Utc>, buf: &'a mut [u8; 20]) -> Option<&'a str> {
    use chrono::{Datelike, Timelike};
    let year = u32::try_from(value.year()).ok().filter(|y| *y <= 9999)?;
    let two = |n: u32| [b'0' + (n / 10 % 10) as u8, b'0' + (n % 10) as u8];
    let [y1, y2] = two(year / 100);
    let [y3, y4] = two(year);
    let [mo1, mo2] = two(value.month());
    let [d1, d2] = two(value.day());
    let [h1, h2] = two(value.hour());
    let [mi1, mi2] = two(value.minute());
    let [s1, s2] = two(value.second());
    *buf = [
        y1, y2, y3, y4, b'-', mo1, mo2, b'-', d1, d2, b'T', h1, h2, b':', mi1, mi2, b':', s1, s2,
        b'Z',
    ];
    std::str::from_utf8(buf).ok()
}

fn serialize_utc<S: Serializer>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    let mut buf = [0u8; 20];
    match utc_bytes(value, &mut buf) {
        Some(s) => serializer.serialize_str(s),
        None => serializer.serialize_str(&format_utc(value)),
    }
}

/// Parses a timestamp the way `DateTime.Parse(..).ToUniversalTime()` is
/// used upstream: RFC 3339 with any offset, or a zone-less date/time taken
/// as UTC.
pub fn parse_utc(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(value, fmt) {
            return Some(dt.and_utc());
        }
    }
    if let Ok(dt) = DateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f %z") {
        return Some(dt.with_timezone(&Utc));
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc())
}

/// `#[serde(with = "crate::json::utc")]` for a required `DateTime`.
pub mod utc {
    use super::*;

    pub fn serialize<S: Serializer>(
        value: &DateTime<Utc>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serialize_utc(value, serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(deserializer)?;
        parse_utc(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid date {s:?}")))
    }
}

/// `#[serde(with = "crate::json::utc_opt")]` for a nullable `DateTime`
/// (combine with `skip_serializing_if = "Option::is_none"`).
pub mod utc_opt {
    use super::*;

    pub fn serialize<S: Serializer>(
        value: &Option<DateTime<Utc>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => serialize_utc(v, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DateTime<Utc>>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            None => Ok(None),
            Some(s) if s.trim().is_empty() => Ok(None),
            Some(s) => parse_utc(&s)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom(format!("invalid date {s:?}"))),
        }
    }
}

/// A .NET `TimeSpan`, serialised in its `c` format (`[d.]hh:mm:ss[.fffffff]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TimeSpan(pub Duration);

impl From<Duration> for TimeSpan {
    fn from(d: Duration) -> Self {
        Self(d)
    }
}

impl fmt::Display for TimeSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&sonarr_core::serde_helpers::timespan::format(&self.0))
    }
}

impl Serialize for TimeSpan {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for TimeSpan {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        sonarr_core::serde_helpers::timespan::parse(&s)
            .map(TimeSpan)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid TimeSpan {s:?}")))
    }
}

/// `application/json; charset=utf-8`, the content type ASP.NET writes.
pub const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// A JSON response serialised like upstream controller results (indented).
#[derive(Debug, Clone)]
pub struct ApiJson<T> {
    pub status: StatusCode,
    pub body: T,
    pub indented: bool,
}

impl<T> ApiJson<T> {
    /// `200 OK` with an indented body (MVC controller result).
    pub fn ok(body: T) -> Self {
        Self {
            status: StatusCode::OK,
            body,
            indented: true,
        }
    }

    /// `200 OK` with a compact body (`TypedResults.Ok`, which uses the
    /// minimal-API JSON options with `WriteIndented = false`).
    pub fn typed(body: T) -> Self {
        Self {
            status: StatusCode::OK,
            body,
            indented: false,
        }
    }

    /// Same body with another status code (e.g. `201 Created`, `202 Accepted`).
    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }
}

/// Writes a whole-number `f64` / `f32` without a fraction, as .NET's
/// `System.Text.Json` does (`1.0` is written `1`, `24.5` stays `24.5`).
/// Upstream's `double` properties (`audioChannels`, `videoFps`, quality
/// definition sizes, `percentOfEpisodes`, ...) therefore read as integers
/// whenever they are whole, and typed clients rely on that.
fn write_dotnet_float<W: ?Sized + std::io::Write>(
    writer: &mut W,
    value: f64,
) -> std::io::Result<bool> {
    // Below 2^53 every whole double is an exact integer; larger values keep
    // serde_json's own formatting.
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        // `-0.0` is written `-0` by .NET; `0` reads the same everywhere.
        write!(writer, "{}", value as i64)?;
        return Ok(true);
    }
    Ok(false)
}

/// Compact JSON with [`write_dotnet_float`].
struct DotNetCompact;

impl serde_json::ser::Formatter for DotNetCompact {
    fn write_f64<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f64,
    ) -> std::io::Result<()> {
        if !write_dotnet_float(writer, value)? {
            serde_json::ser::CompactFormatter.write_f64(writer, value)?;
        }
        Ok(())
    }

    fn write_f32<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f32,
    ) -> std::io::Result<()> {
        if !write_dotnet_float(writer, f64::from(value))? {
            serde_json::ser::CompactFormatter.write_f32(writer, value)?;
        }
        Ok(())
    }
}

/// Indented JSON (two spaces, like `WriteIndented`) with
/// [`write_dotnet_float`].
struct DotNetPretty(serde_json::ser::PrettyFormatter<'static>);

impl serde_json::ser::Formatter for DotNetPretty {
    fn write_f64<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f64,
    ) -> std::io::Result<()> {
        DotNetCompact.write_f64(writer, value)
    }

    fn write_f32<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f32,
    ) -> std::io::Result<()> {
        DotNetCompact.write_f32(writer, value)
    }

    fn begin_array<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.begin_array(writer)
    }

    fn end_array<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        self.0.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.begin_object(writer)
    }

    fn end_object<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        self.0.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        self.0.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        self.0.end_object_value(writer)
    }
}

/// Serialises `value` the way upstream's API does (see
/// [`write_dotnet_float`]), indented or compact.
pub fn to_api_json_vec<T: Serialize + ?Sized>(
    value: &T,
    indented: bool,
) -> serde_json::Result<Vec<u8>> {
    // Start with room for a typical list so large bodies do not grow
    // through many small reallocations.
    let mut bytes = Vec::with_capacity(16 * 1024);
    if indented {
        let formatter = DotNetPretty(serde_json::ser::PrettyFormatter::new());
        value.serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes, formatter,
        ))?;
    } else {
        value.serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            DotNetCompact,
        ))?;
    }
    Ok(bytes)
}

impl<T: Serialize> IntoResponse for ApiJson<T> {
    fn into_response(self) -> Response {
        let written = to_api_json_vec(&self.body, self.indented);
        match written {
            Ok(bytes) => {
                let mut res = (self.status, bytes).into_response();
                res.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(JSON_CONTENT_TYPE),
                );
                res
            }
            Err(e) => crate::error::ApiError::Internal(format!("serialisation failed: {e}"))
                .into_response(),
        }
    }
}

#[cfg(test)]
#[allow(dead_code)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    crate::api_enum! {
        /// Test enum.
        pub enum Sample {
            First = ("first", 1),
            SecondThing = ("secondThing", 0),
            Negative = ("negative", -1),
        }
    }

    /// Real Sonarr 4.0.20 writes `"audioChannels": 1`, `"minSize": 2`,
    /// `"percentOfEpisodes": 0`; serde_json alone writes `1.0`.
    #[test]
    fn whole_doubles_are_written_like_dotnet() {
        let value = serde_json::json!({"a": 1.0, "b": 24.5, "c": 0.0, "d": [100.0, -3.0], "e": 7, "f": 1e300});
        let compact = String::from_utf8(to_api_json_vec(&value, false).unwrap()).unwrap();
        assert_eq!(
            compact,
            r#"{"a":1,"b":24.5,"c":0,"d":[100,-3],"e":7,"f":1e+300}"#
        );
        let pretty = String::from_utf8(to_api_json_vec(&value, true).unwrap()).unwrap();
        assert!(pretty.contains("\"a\": 1,\n"), "{pretty}");
        assert!(pretty.starts_with("{\n  \"a\""), "{pretty}");
    }

    #[test]
    fn enum_serialises_as_camel_case_and_reads_leniently() {
        assert_eq!(
            serde_json::to_string(&Sample::SecondThing).unwrap(),
            "\"secondThing\""
        );
        assert_eq!(Sample::default(), Sample::SecondThing);
        for input in ["\"secondthing\"", "\"SecondThing\"", "0", "\"0\""] {
            assert_eq!(
                serde_json::from_str::<Sample>(input).unwrap(),
                Sample::SecondThing
            );
        }
        assert_eq!(
            serde_json::from_str::<Sample>("-1").unwrap(),
            Sample::Negative
        );
        assert!(serde_json::from_str::<Sample>("\"nope\"").is_err());
        assert!(serde_json::from_str::<Sample>("7").is_err());
        assert_eq!("FIRST".parse::<Sample>(), Ok(Sample::First));
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug, Default)]
    #[serde(default)]
    struct Dates {
        #[serde(with = "utc")]
        at: DateTime<Utc>,
        #[serde(with = "utc_opt", skip_serializing_if = "Option::is_none")]
        maybe: Option<DateTime<Utc>>,
        span: TimeSpan,
    }

    #[test]
    fn fast_utc_format_matches_chrono() {
        for (y, mo, d, h, mi, s) in [
            (2024, 3, 9, 7, 5, 1),
            (1, 1, 1, 0, 0, 0),
            (9999, 12, 31, 23, 59, 59),
            (1999, 10, 20, 10, 9, 8),
        ] {
            let at = Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap();
            assert_eq!(format_utc(&at), at.format("%Y-%m-%dT%H:%M:%SZ").to_string());
        }
        let far = Utc.with_ymd_and_hms(12000, 1, 2, 3, 4, 5).unwrap();
        assert_eq!(
            format_utc(&far),
            far.format("%Y-%m-%dT%H:%M:%SZ").to_string()
        );
    }

    #[test]
    fn dates_match_upstream_format() {
        let at = Utc.with_ymd_and_hms(2024, 3, 9, 7, 5, 1).unwrap();
        let d = Dates {
            at,
            maybe: None,
            span: TimeSpan(Duration::from_secs(3723)),
        };
        assert_eq!(
            serde_json::to_string(&d).unwrap(),
            r#"{"at":"2024-03-09T07:05:01Z","span":"01:02:03"}"#
        );
        let back: Dates = serde_json::from_str(
            r#"{"at":"2024-03-09T09:05:01.123+02:00","maybe":null,"span":"01:02:03"}"#,
        )
        .unwrap();
        assert_eq!(back.at.timestamp(), at.timestamp());
        assert_eq!(back.maybe, None);
        assert_eq!(
            parse_utc("2024-03-09"),
            Utc.with_ymd_and_hms(2024, 3, 9, 0, 0, 0).single()
        );
        assert_eq!(parse_utc("2024-03-09T07:05:01"), Some(at));
    }
}
