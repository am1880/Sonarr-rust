//! Wire types for SkyHook responses, ported from upstream
//! `MetadataSource/SkyHook/Resource/*`.
//!
//! Every field is defaulted so missing or `null` values never fail the whole
//! response, matching Newtonsoft's lenient behaviour upstream.

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ShowResource {
    pub tvdb_id: i32,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub slug: Option<String>,
    pub first_aired: Option<String>,
    pub last_aired: Option<String>,
    pub tv_rage_id: Option<i32>,
    pub tv_maze_id: Option<i32>,
    pub tmdb_id: Option<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub mal_ids: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub ani_list_ids: Vec<i32>,
    pub status: Option<String>,
    pub runtime: Option<i32>,
    pub time_of_day: Option<TimeOfDayResource>,
    pub network: Option<String>,
    pub imdb_id: Option<String>,
    pub original_language: Option<String>,
    pub original_country: Option<String>,
    #[serde(deserialize_with = "null_as_default")]
    pub actors: Vec<ActorResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub genres: Vec<String>,
    pub content_rating: Option<String>,
    pub rating: Option<RatingResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub images: Vec<ImageResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub seasons: Vec<SeasonResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub episodes: Vec<EpisodeResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub translations: Vec<TranslationResource>,
    #[serde(deserialize_with = "null_as_default")]
    pub season_types: Vec<SeasonTypeResource>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ActorResource {
    pub name: Option<String>,
    pub character: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct EpisodeResource {
    pub tvdb_id: i32,
    pub season_number: i32,
    pub episode_number: i32,
    pub absolute_episode_number: Option<i32>,
    pub aired_after_season_number: Option<i32>,
    pub aired_before_season_number: Option<i32>,
    pub aired_before_episode_number: Option<i32>,
    pub title: Option<String>,
    pub air_date: Option<String>,
    #[serde(deserialize_with = "lenient_datetime")]
    pub air_date_utc: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "null_as_default")]
    pub runtime: i32,
    pub finale_type: Option<String>,
    pub rating: Option<RatingResource>,
    pub overview: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ImageResource {
    pub cover_type: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RatingResource {
    #[serde(deserialize_with = "null_as_default")]
    pub count: i32,
    /// SkyHook sends this as a string (`"8.1"`); upstream deserialises it
    /// into a `decimal`, which accepts both strings and numbers.
    #[serde(deserialize_with = "lenient_decimal")]
    pub value: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SeasonResource {
    pub season_number: i32,
    pub title: Option<String>,
    #[serde(deserialize_with = "null_as_default")]
    pub images: Vec<ImageResource>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SeasonTypeResource {
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "null_as_default")]
    pub season_numbers: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub episode_count: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct TimeOfDayResource {
    #[serde(deserialize_with = "null_as_default")]
    pub hours: i32,
    #[serde(deserialize_with = "null_as_default")]
    pub minutes: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct TranslationResource {
    pub language: Option<String>,
    pub title: Option<String>,
    pub overview: Option<String>,
}

/// Treat an explicit JSON `null` like a missing field.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Accept a number or a numeric string, like .NET `decimal` via Newtonsoft.
fn lenient_decimal<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(f64),
        Str(String),
    }

    match Option::<NumOrStr>::deserialize(deserializer)? {
        None => Ok(0.0),
        Some(NumOrStr::Num(n)) => Ok(n),
        Some(NumOrStr::Str(s)) if s.trim().is_empty() => Ok(0.0),
        Some(NumOrStr::Str(s)) => s
            .trim()
            .parse::<f64>()
            .map_err(|_| serde::de::Error::custom(format!("invalid decimal '{s}'"))),
    }
}

/// Parse an RFC 3339 timestamp; a timestamp without an offset is taken as
/// UTC (upstream asserts every `AirDateUtc` has `DateTimeKind.Utc`).
fn lenient_datetime<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(s) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(Some(dt.with_timezone(&Utc)));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(Some(naive.and_utc()));
        }
    }
    Err(serde::de::Error::custom(format!("invalid date-time '{s}'")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rating_value_accepts_string_number_and_null() {
        let r: RatingResource = serde_json::from_str(r#"{"count":5,"value":"8.1"}"#).unwrap();
        assert_eq!(r.count, 5);
        assert!((r.value - 8.1).abs() < f64::EPSILON);
        let r: RatingResource = serde_json::from_str(r#"{"count":5,"value":7.5}"#).unwrap();
        assert!((r.value - 7.5).abs() < f64::EPSILON);
        let r: RatingResource = serde_json::from_str(r#"{"count":null,"value":null}"#).unwrap();
        assert_eq!(r.count, 0);
        assert_eq!(r.value, 0.0);
    }

    #[test]
    fn air_date_utc_without_offset_is_utc() {
        let e: EpisodeResource =
            serde_json::from_str(r#"{"airDateUtc":"2020-01-02T03:04:05"}"#).unwrap();
        assert_eq!(
            e.air_date_utc.unwrap().to_rfc3339(),
            "2020-01-02T03:04:05+00:00"
        );
        let e: EpisodeResource =
            serde_json::from_str(r#"{"airDateUtc":"2020-01-02T03:04:05-05:00"}"#).unwrap();
        assert_eq!(
            e.air_date_utc.unwrap().to_rfc3339(),
            "2020-01-02T08:04:05+00:00"
        );
    }

    #[test]
    fn null_collections_become_empty() {
        let s: ShowResource =
            serde_json::from_str(r#"{"tvdbId":1,"episodes":null,"malIds":null,"genres":null}"#)
                .unwrap();
        assert!(s.episodes.is_empty());
        assert!(s.mal_ids.is_empty());
        assert!(s.genres.is_empty());
    }
}
