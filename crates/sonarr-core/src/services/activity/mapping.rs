//! Row ↔ model mapping the activity services need: series and episodes
//! (read-only, a private copy until the series and episode services share
//! theirs), qualities, languages and the `Data` dictionaries.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use sonarr_db::repositories::media::{
    EpisodeRow, QualityModel as DbQualityModel, Revision as DbRevision, SeriesRow, StringDictionary,
};

use crate::ids::{EpisodeFileId, EpisodeId, QualityProfileId, SeriesId, TagId};
use crate::models::{
    Episode, Language, NewItemMonitorType, Quality, QualityModel, Revision, Series, SeriesStatus,
    SeriesType,
};

/// Stored `QualityModel` → domain (unknown ids become `Unknown`).
pub fn quality_from_db(q: &DbQualityModel) -> QualityModel {
    QualityModel::new(
        Quality::find_by_id(q.quality).unwrap_or(Quality::UNKNOWN),
        Revision {
            version: q.revision.version,
            real: q.revision.real,
            is_repack: q.revision.is_repack,
        },
    )
}

/// Domain `QualityModel` → stored.
pub fn quality_to_db(q: &QualityModel) -> DbQualityModel {
    DbQualityModel {
        quality: q.quality.id,
        revision: DbRevision {
            version: q.revision.version,
            real: q.revision.real,
            is_repack: q.revision.is_repack,
        },
    }
}

/// Language ids → languages (unknown ids become `Unknown`).
pub fn languages_from_ids(ids: &[i32]) -> Vec<Language> {
    ids.iter()
        .map(|id| Language::find_by_id(*id).unwrap_or(Language::UNKNOWN))
        .collect()
}

/// Languages → ids.
pub fn language_ids(languages: &[Language]) -> Vec<i32> {
    languages.iter().map(|l| l.id).collect()
}

/// Looks a `Data` value up case-insensitively (upstream stores the keys
/// camelCase but reads them through a case-insensitive dictionary).
pub fn data_get<'a>(data: &'a StringDictionary, key: &str) -> Option<&'a str> {
    data.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| v.as_deref())
}

/// Builds a `Data` dictionary from `(PascalKey, value)` pairs, writing the
/// keys camelCase as upstream's serializer does.
pub fn data_from_pairs<I, K>(pairs: I) -> StringDictionary
where
    I: IntoIterator<Item = (K, Option<String>)>,
    K: AsRef<str>,
{
    pairs
        .into_iter()
        .map(|(k, v)| (camel_case(k.as_ref()), v))
        .collect::<BTreeMap<_, _>>()
}

/// `JsonNamingPolicy.CamelCase` for a simple PascalCase key.
pub fn camel_case(key: &str) -> String {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn json_or_default<T: DeserializeOwned + Default>(value: Option<&serde_json::Value>) -> T {
    value
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// `Series` row → model.
pub fn series_from_row(row: &SeriesRow) -> Series {
    Series {
        id: SeriesId::new(row.id),
        tvdb_id: row.tvdb_id,
        tv_rage_id: row.tv_rage_id,
        tv_maze_id: row.tv_maze_id,
        imdb_id: row.imdb_id.clone(),
        tmdb_id: row.tmdb_id,
        mal_ids: row.mal_ids.0.clone(),
        ani_list_ids: row.ani_list_ids.0.clone(),
        title: row.title.clone(),
        clean_title: row.clean_title.clone(),
        sort_title: row.sort_title.clone().unwrap_or_default(),
        status: SeriesStatus::from_i32(row.status).unwrap_or_default(),
        overview: row.overview.clone(),
        air_time: row.air_time.clone(),
        monitored: row.monitored,
        monitor_new_items: NewItemMonitorType::from_i32(row.monitor_new_items).unwrap_or_default(),
        quality_profile_id: QualityProfileId::new(row.quality_profile_id),
        season_folder: row.season_folder,
        last_info_sync: row.last_info_sync,
        runtime: row.runtime,
        images: json_or_default(Some(&row.images)),
        series_type: SeriesType::from_i32(row.series_type).unwrap_or_default(),
        network: row.network.clone(),
        use_scene_numbering: row.use_scene_numbering,
        title_slug: row.title_slug.clone().unwrap_or_default(),
        path: row.path.clone(),
        pending_path: row.pending_path.clone(),
        year: row.year,
        ratings: json_or_default(row.ratings.as_ref()),
        genres: row.genres.0.clone(),
        actors: json_or_default(row.actors.as_ref()),
        certification: row.certification.clone(),
        root_folder_path: None,
        added: row.added,
        first_aired: row.first_aired,
        last_aired: row.last_aired,
        original_language: Language::find_by_id(row.original_language).unwrap_or(Language::ENGLISH),
        original_country: row.original_country.clone(),
        original_title: row.original_title.clone(),
        clean_original_title: row.clean_original_title.clone(),
        season_type: row.season_type.clone(),
        season_types: json_or_default(row.season_types.as_ref()),
        translations: Vec::new(),
        seasons: json_or_default(row.seasons.as_ref()),
        tags: row.tags.0.iter().map(|t| TagId::new(*t)).collect(),
        add_options: row
            .add_options
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
    }
}

/// `Episodes` row → model.
pub fn episode_from_row(row: &EpisodeRow) -> Episode {
    Episode {
        id: EpisodeId::new(row.id),
        series_id: SeriesId::new(row.series_id),
        tvdb_id: row.tvdb_id,
        episode_file_id: EpisodeFileId::new(row.episode_file_id),
        season_number: row.season_number,
        episode_number: row.episode_number,
        title: row.title.clone().unwrap_or_default(),
        air_date: row.air_date.clone(),
        air_date_utc: row.air_date_utc,
        overview: row.overview.clone(),
        monitored: row.monitored,
        absolute_episode_number: row.absolute_episode_number,
        scene_absolute_episode_number: row.scene_absolute_episode_number,
        scene_season_number: row.scene_season_number,
        scene_episode_number: row.scene_episode_number,
        aired_after_season_number: row.aired_after_season_number,
        aired_before_season_number: row.aired_before_season_number,
        aired_before_episode_number: row.aired_before_episode_number,
        unverified_scene_numbering: row.unverified_scene_numbering,
        ratings: json_or_default(row.ratings.as_ref()),
        images: json_or_default(row.images.as_ref()),
        last_search_time: row.last_search_time,
        runtime: row.runtime,
        finale_type: row.finale_type.clone(),
        absolute_episode_number_added: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_cases_keys() {
        assert_eq!(camel_case("DownloadClient"), "downloadClient");
        assert_eq!(camel_case("TvdbId"), "tvdbId");
        let data = data_from_pairs([("Indexer", Some("x".to_string()))]);
        assert_eq!(data_get(&data, "INDEXER"), Some("x"));
    }

    #[test]
    fn quality_round_trips() {
        let q = DbQualityModel::new(4);
        assert_eq!(quality_to_db(&quality_from_db(&q)), q);
    }
}
