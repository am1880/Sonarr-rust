//! `SceneMappings` (upstream `DataAugmentation/Scene/SceneMappingRepository.cs`).

use super::common::{id_array, media_row, Repository};
use crate::error::DbResult;

media_row! {
    /// A `SceneMappings` row (upstream `DataAugmentation/Scene/SceneMapping.cs`).
    pub struct SceneMappingRow in "SceneMappings" as "SceneMapping" {
        "TvdbId" => tvdb_id: i32,
        "SeasonNumber" => season_number: Option<i32>,
        "SearchTerm" => search_term: String,
        "ParseTerm" => parse_term: String,
        "Title" => title: Option<String>,
        /// Mapping source, e.g. `ServicesProvider`, `XemService`.
        "Type" => mapping_type: Option<String>,
        "SceneSeasonNumber" => scene_season_number: Option<i32>,
        "FilterRegex" => filter_regex: Option<String>,
        "SceneOrigin" => scene_origin: Option<String>,
        /// `SearchMode?`: Default=0, SearchID=1, SearchTitle=2.
        "SearchMode" => search_mode: Option<i32>,
        "Comment" => comment: Option<String>,
        "MappingId" => mapping_id: Option<String>,
    }
}

/// `SceneMappings` repository.
pub type SceneMappingRepository = Repository<SceneMappingRow>;

impl SceneMappingRepository {
    /// `FindByTvdbid`.
    pub async fn find_by_tvdb_id(&self, tvdb_id: i32) -> DbResult<Vec<SceneMappingRow>> {
        self.query_where("\"SceneMappings\".\"TvdbId\" = ?", |q| q.bind(tvdb_id))
            .await
    }

    /// The mappings of any of these TVDB ids (one query for a whole
    /// library instead of reading every mapping).
    pub async fn find_by_tvdb_ids(&self, tvdb_ids: &[i32]) -> DbResult<Vec<SceneMappingRow>> {
        if tvdb_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = id_array(tvdb_ids);
        self.query_where(
            "\"SceneMappings\".\"TvdbId\" IN (SELECT value FROM json_each(?))",
            |q| q.bind(ids),
        )
        .await
    }

    /// `GetAllByType`.
    pub async fn get_all_by_type(&self, mapping_type: &str) -> DbResult<Vec<SceneMappingRow>> {
        let t = mapping_type.to_owned();
        self.query_where("\"SceneMappings\".\"Type\" = ?", |q| q.bind(t))
            .await
    }

    /// Delete every mapping of this type (used when a provider refreshes).
    pub async fn delete_by_type(&self, mapping_type: &str) -> DbResult<u64> {
        let t = mapping_type.to_owned();
        self.delete_where("\"Type\" = ?", |q| q.bind(t)).await
    }
}
