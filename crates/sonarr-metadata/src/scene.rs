//! Scene mappings from Sonarr services, ported from upstream
//! `DataAugmentation/Scene/SceneMappingProxy.cs` and `SceneMapping.cs`.

use async_trait::async_trait;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cloud::{join_segments, CloudUrls};
use crate::error::Result;
use crate::http::default_client;

/// Upstream `SearchMode` (a `[Flags]` enum): `0` default, `1` search by id,
/// `2` search by title. Stored as the raw integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SearchMode(pub i32);

impl SearchMode {
    pub const DEFAULT: Self = Self(0);
    pub const SEARCH_ID: Self = Self(1);
    pub const SEARCH_TITLE: Self = Self(2);

    /// Parse the names Newtonsoft accepts for the flags enum
    /// (`"SearchID"`, `"SearchTitle"`, `"SearchID, SearchTitle"`, a number).
    fn from_name(s: &str) -> Option<Self> {
        let mut value = 0;
        for part in s.split(',') {
            let part = part.trim();
            value |= match part.to_ascii_lowercase().as_str() {
                "default" => 0,
                "searchid" => 1,
                "searchtitle" => 2,
                other => other.parse::<i32>().ok()?,
            };
        }
        Some(Self(value))
    }
}

impl Serialize for SearchMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.0)
    }
}

impl<'de> Deserialize<'de> for SearchMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Num(i32),
            Str(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Num(n) => Ok(Self(n)),
            Raw::Str(s) => Self::from_name(&s)
                .ok_or_else(|| serde::de::Error::custom(format!("invalid search mode '{s}'"))),
        }
    }
}

/// Upstream `SceneMapping` (without the database `Id`), with the JSON names
/// the services API uses.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneMapping {
    pub mapping_id: Option<String>,
    pub title: Option<String>,
    pub parse_term: Option<String>,
    #[serde(rename = "searchTitle")]
    pub search_term: Option<String>,
    pub tvdb_id: i32,
    #[serde(rename = "season")]
    pub season_number: Option<i32>,
    pub scene_season_number: Option<i32>,
    pub scene_origin: Option<String>,
    pub search_mode: Option<SearchMode>,
    pub comment: Option<String>,
    pub filter_regex: Option<String>,
    /// Which provider produced the mapping; upstream's `SceneMappingService`
    /// fills it with the provider's type name (`ServicesProvider`,
    /// `XemService`).
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// Upstream `ISceneMappingProxy`.
#[async_trait]
pub trait SceneMappingSource: Send + Sync {
    async fn fetch(&self) -> Result<Vec<SceneMapping>>;
}

/// Client for `GET {services}/scenemapping`.
#[derive(Debug, Clone)]
pub struct SceneMappingProxy {
    client: reqwest::Client,
    urls: CloudUrls,
}

impl SceneMappingProxy {
    /// Client against the default (production) URLs.
    pub fn new() -> Result<Self> {
        Ok(Self::with_client(default_client()?, CloudUrls::default()))
    }

    pub fn with_client(client: reqwest::Client, urls: CloudUrls) -> Self {
        Self { client, urls }
    }
}

#[async_trait]
impl SceneMappingSource for SceneMappingProxy {
    /// Errors are propagated (upstream lets `HttpException` bubble to
    /// `SceneMappingService`, which logs and keeps the old mappings).
    async fn fetch(&self) -> Result<Vec<SceneMapping>> {
        let url = join_segments(&self.urls.services, &["scenemapping"])?;
        let mappings = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<SceneMapping>>()
            .await?;
        Ok(mappings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_mode_accepts_numbers_and_names() {
        let m: SearchMode = serde_json::from_str("1").unwrap();
        assert_eq!(m, SearchMode::SEARCH_ID);
        let m: SearchMode = serde_json::from_str(r#""searchTitle""#).unwrap();
        assert_eq!(m, SearchMode::SEARCH_TITLE);
        let m: SearchMode = serde_json::from_str(r#""SearchID, SearchTitle""#).unwrap();
        assert_eq!(m, SearchMode(3));
        assert!(serde_json::from_str::<SearchMode>(r#""bogus""#).is_err());
        assert_eq!(
            serde_json::to_string(&SearchMode::SEARCH_TITLE).unwrap(),
            "2"
        );
    }

    #[test]
    fn mapping_uses_services_field_names() {
        let m: SceneMapping = serde_json::from_str(
            r#"{"mappingId":"s-1","tvdbId":5,"title":"T","searchTitle":"S","season":-1,
                "sceneSeasonNumber":2,"sceneOrigin":"tvdb","searchMode":2,"type":"ServicesProvider"}"#,
        )
        .unwrap();
        assert_eq!(m.search_term.as_deref(), Some("S"));
        assert_eq!(m.season_number, Some(-1));
        assert_eq!(m.scene_season_number, Some(2));
        assert_eq!(m.search_mode, Some(SearchMode::SEARCH_TITLE));
        assert_eq!(m.kind.as_deref(), Some("ServicesProvider"));
    }
}
