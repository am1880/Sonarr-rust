//! TheXEM client, ported from upstream `DataAugmentation/Xem/XemProxy.cs`
//! and `Xem/Model/*`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::{join_segments, CloudUrls};
use crate::error::{MetadataError, Result};
use crate::http::default_client;
use crate::scene::SceneMapping;

/// Failure messages from TheXEM that upstream treats as "no data" rather
/// than an error.
const IGNORED_ERRORS: [&str; 2] = ["no single connection", "no show with the tvdb_id"];

/// Upstream special case: only season 1 names are used for Fate/Zero.
const FATE_ZERO_TVDB_ID: i32 = 79151;

/// Upstream `XemValues`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct XemValues {
    pub season: i32,
    pub episode: i32,
    pub absolute: i32,
}

/// Upstream `XemSceneTvdbMapping`: one episode's scene numbering against
/// its TVDB numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct XemSceneTvdbMapping {
    pub scene: Option<XemValues>,
    pub tvdb: Option<XemValues>,
}

/// Upstream `XemResult<T>`; `data` is kept raw so a failure response whose
/// `data` has the wrong shape still reports its message.
#[derive(Debug, Deserialize)]
#[serde(default)]
struct XemResult {
    result: String,
    data: Value,
    message: Option<String>,
}

impl Default for XemResult {
    fn default() -> Self {
        Self {
            result: String::new(),
            data: Value::Null,
            message: None,
        }
    }
}

impl XemResult {
    /// Upstream `CheckForFailureResult`.
    fn check_for_failure(&self) -> Result<()> {
        let message = self.message.as_deref().unwrap_or_default();
        if self.result.eq_ignore_ascii_case("failure")
            && !IGNORED_ERRORS.iter().any(|known| message.contains(known))
        {
            return Err(MetadataError::Xem(message.to_owned()));
        }
        Ok(())
    }
}

/// Upstream `IXemProxy`.
#[async_trait]
pub trait XemSource: Send + Sync {
    /// TVDB ids of every series TheXEM has a mapping for.
    async fn get_xem_series_ids(&self) -> Result<Vec<i32>>;
    /// Scene ↔ TVDB episode numbering for one series (entries without a
    /// scene numbering are dropped).
    async fn get_scene_tvdb_mappings(&self, tvdb_id: i32) -> Result<Vec<XemSceneTvdbMapping>>;
    /// Alternative scene names per series/season, as scene mappings.
    async fn get_scene_tvdb_names(&self) -> Result<Vec<SceneMapping>>;
}

/// TheXEM HTTP client. Every request carries the suffix query parameter
/// `origin=tvdb`, as upstream.
#[derive(Debug, Clone)]
pub struct XemProxy {
    client: reqwest::Client,
    urls: CloudUrls,
}

impl XemProxy {
    /// Client against the default (production) URLs.
    pub fn new() -> Result<Self> {
        Ok(Self::with_client(default_client()?, CloudUrls::default()))
    }

    pub fn with_client(client: reqwest::Client, urls: CloudUrls) -> Self {
        Self { client, urls }
    }

    async fn get(&self, resource: &str, query: &[(&str, &str)]) -> Result<XemResult> {
        let mut url = join_segments(&self.urls.xem, &[resource])?;
        {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
            pairs.append_pair("origin", "tvdb");
        }
        let result = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json::<XemResult>()
            .await?;
        Ok(result)
    }
}

#[async_trait]
impl XemSource for XemProxy {
    async fn get_xem_series_ids(&self) -> Result<Vec<i32>> {
        tracing::debug!("Fetching Series IDs from TheXEM");
        let response = self.get("havemap", &[]).await?;
        response.check_for_failure()?;
        Ok(parse_series_ids(&response.data))
    }

    async fn get_scene_tvdb_mappings(&self, tvdb_id: i32) -> Result<Vec<XemSceneTvdbMapping>> {
        tracing::debug!(tvdb_id, "Fetching Mappings from TheXEM");
        let id = tvdb_id.to_string();
        let response = self.get("all", &[("id", &id)]).await?;
        parse_mappings(response.data)
    }

    async fn get_scene_tvdb_names(&self) -> Result<Vec<SceneMapping>> {
        tracing::debug!("Fetching alternate names from TheXEM");
        let response = self.get("allNames", &[("seasonNumbers", "True")]).await?;
        Ok(parse_names(&response.data))
    }
}

/// `data` is a list of TVDB ids as strings; unparsable or non-positive ids
/// are dropped.
fn parse_series_ids(data: &Value) -> Vec<i32> {
    let Some(items) = data.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| match v {
            Value::String(s) => s.trim().parse::<i32>().ok(),
            Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()),
            _ => None,
        })
        .filter(|id| *id > 0)
        .collect()
}

fn parse_mappings(data: Value) -> Result<Vec<XemSceneTvdbMapping>> {
    if !data.is_array() {
        // A failure answer ("no show with the tvdb_id ...") has no list.
        return Ok(Vec::new());
    }
    let mappings: Vec<XemSceneTvdbMapping> = serde_json::from_value(data)
        .map_err(|e| MetadataError::Parse(format!("invalid TheXEM mapping: {e}")))?;
    Ok(mappings.into_iter().filter(|m| m.scene.is_some()).collect())
}

/// `data` is `{ "<tvdbId>": [ { "<name>": <season> }, ... ], ... }`. Season
/// values that are not integers (`"all"`) are skipped.
fn parse_names(data: &Value) -> Vec<SceneMapping> {
    let Some(series) = data.as_object() else {
        return Vec::new();
    };

    let mut entries: Vec<(i32, &Value)> = series
        .iter()
        .filter_map(|(k, v)| k.trim().parse::<i32>().ok().map(|id| (id, v)))
        .collect();
    entries.sort_by_key(|(id, _)| *id);

    let mut result = Vec::new();
    for (tvdb_id, names) in entries {
        let Some(names) = names.as_array() else {
            continue;
        };
        for name in names.iter().filter_map(Value::as_object) {
            for (title, season) in name {
                let season = match season {
                    Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()),
                    Value::String(s) => s.trim().parse::<i32>().ok(),
                    _ => None,
                };
                let Some(season) = season else {
                    continue;
                };

                // Hack to deal with Fate/Zero.
                if tvdb_id == FATE_ZERO_TVDB_ID && season > 1 {
                    continue;
                }

                result.push(SceneMapping {
                    mapping_id: Some(format!("x-{tvdb_id}_S{season}_{}", title.replace(' ', "_"))),
                    title: Some(title.clone()),
                    search_term: Some(title.clone()),
                    scene_season_number: Some(season),
                    tvdb_id,
                    ..SceneMapping::default()
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn failure_check_ignores_known_messages() {
        let r = XemResult {
            result: "failure".into(),
            data: json!([]),
            message: Some("no show with the tvdb_id 1 found".into()),
        };
        assert!(r.check_for_failure().is_ok());
        let r = XemResult {
            result: "Failure".into(),
            data: json!([]),
            message: Some("something broke".into()),
        };
        assert!(
            matches!(r.check_for_failure(), Err(MetadataError::Xem(m)) if m == "something broke")
        );
        let r = XemResult {
            result: "success".into(),
            data: json!([]),
            message: None,
        };
        assert!(r.check_for_failure().is_ok());
    }

    #[test]
    fn series_ids_drop_invalid() {
        assert_eq!(
            parse_series_ids(&json!(["73255", "abc", "0", "-5", 79151, ""])),
            vec![73255, 79151]
        );
        assert!(parse_series_ids(&json!({})).is_empty());
    }

    #[test]
    fn names_skip_non_numeric_seasons_and_fate_zero_later_seasons() {
        let names = parse_names(&json!({
            "79151": [{"Fate Zero": 1}, {"Fate Zero 2nd Season": 2}],
            "73255": [{"House M.D.": -1}, {"Dr House": "all"}, {"Doctor House": "2"}],
            "bad": [{"x": 1}]
        }));
        let ids: Vec<_> = names
            .iter()
            .map(|m| m.mapping_id.clone().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "x-73255_S-1_House_M.D.",
                "x-73255_S2_Doctor_House",
                "x-79151_S1_Fate_Zero"
            ]
        );
        assert_eq!(names[0].title.as_deref(), Some("House M.D."));
        assert_eq!(names[0].search_term.as_deref(), Some("House M.D."));
        assert_eq!(names[0].scene_season_number, Some(-1));
        assert_eq!(names[0].season_number, None);
        assert_eq!(names[0].tvdb_id, 73255);
    }
}
