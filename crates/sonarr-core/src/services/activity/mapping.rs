//! Row ↔ model mapping the activity services need: series and episodes
//! (read-only, a private copy until the series and episode services share
//! theirs), qualities, languages and the `Data` dictionaries.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use sonarr_db::repositories::media::{
    EpisodeRow, QualityModel as DbQualityModel, Revision as DbRevision, SeriesRow, StringDictionary,
};

use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};
use crate::models::{Episode, Language, Quality, QualityModel, Revision, Series};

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
    crate::services::series::mapping::series_from_row(row)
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
