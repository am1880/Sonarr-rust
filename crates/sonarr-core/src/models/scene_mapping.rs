//! `DataAugmentation/Scene/SceneMapping.cs` (table `SceneMappings`) and
//! `SearchMode.cs`.

use serde::{Deserialize, Serialize};

use crate::ids::SceneMappingId;

int_enum! {
    /// `SearchMode`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum SearchMode {
        #[default]
        Default = 0,
        SearchId = 1,
        SearchTitle = 2,
    }
}

/// An alternate (scene) title mapping for a series.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SceneMapping {
    pub id: SceneMappingId,
    pub mapping_id: Option<String>,
    pub title: String,
    pub parse_term: String,
    pub search_term: Option<String>,
    pub tvdb_id: i32,
    pub season_number: Option<i32>,
    pub scene_season_number: Option<i32>,
    /// `"tvdb"`, `"mixed"`, `"unknown"`, `"unknown:<n>"`, ...
    pub scene_origin: Option<String>,
    pub search_mode: Option<SearchMode>,
    pub comment: Option<String>,
    pub filter_regex: Option<String>,
    /// `"ScemeXem"`, `"XemService"`, `"ServicesProvider"`, ...
    #[serde(rename = "type")]
    pub kind: Option<String>,
}
