//! `sonarr_db` rows ↔ `sonarr-core` models for the series area.
//!
//! Embedded JSON documents are written the way upstream's
//! `EmbeddedDocumentConverter` writes them (camelCase, enums as camelCase
//! strings, `null` members omitted) and read tolerantly: a document that
//! does not match the model is logged and read as its default instead of
//! failing the whole row.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{
    EpisodeRow, SeasonStatisticsRow, SeriesRow, SeriesTranslationRow,
};
use sonarr_parser::Language;

use crate::ids::{EpisodeFileId, EpisodeId, QualityProfileId, SeriesId, TagId};
use crate::models::{
    AddSeriesOptions, Episode, NewItemMonitorType, Ratings, Series, SeriesStatus,
    SeriesTranslation, SeriesType,
};
use crate::tv::stats::SeasonStatistics;

/// Removes `null` members from objects, recursively (upstream omits them).
pub fn strip_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(strip_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

/// A model value as an upstream-style embedded document.
pub fn to_document<T: Serialize>(value: &T) -> Value {
    match serde_json::to_value(value) {
        Ok(mut v) => {
            strip_nulls(&mut v);
            v
        }
        Err(e) => {
            tracing::warn!("could not serialise embedded document: {e}");
            Value::Null
        }
    }
}

/// Reads an embedded document, falling back to the default when it does not
/// match the model.
pub fn from_document<T: DeserializeOwned + Default>(value: Option<&Value>, column: &str) -> T {
    match value {
        None | Some(Value::Null) => T::default(),
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(parsed) => parsed,
            Err(e) => {
                tracing::warn!("unreadable {column} document, using the default: {e}");
                T::default()
            }
        },
    }
}

/// A language column value (unknown ids read as Unknown).
pub fn language_from_id(id: i32) -> Language {
    Language::find_by_id(id).unwrap_or_default()
}

/// `SeriesRow` → `Series`.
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
        images: from_document(Some(&row.images), "Images"),
        series_type: SeriesType::from_i32(row.series_type).unwrap_or_default(),
        network: row.network.clone(),
        use_scene_numbering: row.use_scene_numbering,
        title_slug: row.title_slug.clone().unwrap_or_default(),
        path: row.path.clone(),
        pending_path: row.pending_path.clone(),
        year: row.year,
        ratings: from_document::<Ratings>(row.ratings.as_ref(), "Ratings"),
        genres: row.genres.0.clone(),
        actors: from_document(row.actors.as_ref(), "Actors"),
        certification: row.certification.clone(),
        root_folder_path: None,
        added: row.added,
        first_aired: row.first_aired,
        last_aired: row.last_aired,
        original_language: language_from_id(row.original_language),
        language: language_from_id(row.language),
        original_country: row.original_country.clone(),
        original_title: row.original_title.clone(),
        clean_original_title: row.clean_original_title.clone(),
        season_type: row.season_type.clone(),
        season_types: from_document(row.season_types.as_ref(), "SeasonTypes"),
        translations: Vec::new(),
        seasons: from_document(row.seasons.as_ref(), "Seasons"),
        tags: row.tags.0.iter().copied().map(TagId::new).collect(),
        add_options: match &row.add_options {
            None | Some(Value::Null) => None,
            Some(v) => Some(from_document::<AddSeriesOptions>(Some(v), "AddOptions")),
        },
    }
}

/// `Series` → `SeriesRow` (`RootFolderPath` and `Translations` are not
/// columns upstream either).
pub fn series_to_row(series: &Series) -> SeriesRow {
    SeriesRow {
        id: series.id.get(),
        tvdb_id: series.tvdb_id,
        tv_rage_id: series.tv_rage_id,
        imdb_id: series.imdb_id.clone(),
        title: series.title.clone(),
        title_slug: Some(series.title_slug.clone()),
        clean_title: series.clean_title.clone(),
        status: series.status.as_i32(),
        overview: series.overview.clone(),
        air_time: series.air_time.clone(),
        images: to_document(&series.images),
        path: series.path.clone(),
        monitored: series.monitored,
        season_folder: series.season_folder,
        last_info_sync: series.last_info_sync,
        runtime: series.runtime,
        series_type: series.series_type.as_i32(),
        network: series.network.clone(),
        use_scene_numbering: series.use_scene_numbering,
        first_aired: series.first_aired,
        year: series.year,
        seasons: Some(to_document(&series.seasons)),
        actors: Some(to_document(&series.actors)),
        ratings: Some(to_document(&series.ratings)),
        genres: StringList(series.genres.clone()),
        certification: series.certification.clone(),
        sort_title: Some(series.sort_title.clone()),
        quality_profile_id: series.quality_profile_id.get(),
        tags: Json(series.tags.iter().map(|t| t.get()).collect()),
        added: series.added,
        add_options: series.add_options.as_ref().map(to_document),
        tv_maze_id: series.tv_maze_id,
        original_language: series.original_language.id,
        last_aired: series.last_aired,
        monitor_new_items: series.monitor_new_items.as_i32(),
        tmdb_id: series.tmdb_id,
        language: series.language.id,
        original_title: series.original_title.clone(),
        clean_original_title: series.clean_original_title.clone(),
        season_type: series.season_type.clone(),
        season_types: Some(to_document(&series.season_types)),
        mal_ids: Json(series.mal_ids.clone()),
        ani_list_ids: Json(series.ani_list_ids.clone()),
        original_country: series.original_country.clone(),
        pending_path: series.pending_path.clone(),
    }
}

/// `SeriesTranslationRow` → `SeriesTranslation`.
pub fn translation_from_row(row: &SeriesTranslationRow) -> SeriesTranslation {
    SeriesTranslation {
        series_id: SeriesId::new(row.series_id),
        language: language_from_id(row.language),
        title: row.title.clone().unwrap_or_default(),
        clean_title: row.clean_title.clone().unwrap_or_default(),
        overview: row.overview.clone(),
    }
}

/// `SeriesTranslation` → `SeriesTranslationRow` (new row).
pub fn translation_to_row(t: &SeriesTranslation) -> SeriesTranslationRow {
    SeriesTranslationRow {
        id: 0,
        series_id: t.series_id.get(),
        title: Some(t.title.clone()),
        clean_title: Some(t.clean_title.clone()),
        overview: t.overview.clone(),
        language: t.language.id,
    }
}

/// `EpisodeRow` → `Episode` (the parts the series area needs; a duplicate
/// of the episodes area's mapping until a shared one exists).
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
        ratings: from_document(row.ratings.as_ref(), "Ratings"),
        images: from_document(row.images.as_ref(), "Images"),
        last_search_time: row.last_search_time,
        runtime: row.runtime,
        finale_type: row.finale_type.clone(),
        absolute_episode_number_added: false,
    }
}

/// `Episode` → `EpisodeRow`.
pub fn episode_to_row(e: &Episode) -> EpisodeRow {
    EpisodeRow {
        id: e.id.get(),
        series_id: e.series_id.get(),
        season_number: e.season_number,
        episode_number: e.episode_number,
        title: Some(e.title.clone()),
        overview: e.overview.clone(),
        episode_file_id: e.episode_file_id.get(),
        absolute_episode_number: e.absolute_episode_number,
        scene_absolute_episode_number: e.scene_absolute_episode_number,
        scene_season_number: e.scene_season_number,
        scene_episode_number: e.scene_episode_number,
        monitored: e.monitored,
        air_date_utc: e.air_date_utc,
        air_date: e.air_date.clone(),
        ratings: Some(to_document(&e.ratings)),
        images: Some(to_document(&e.images)),
        unverified_scene_numbering: e.unverified_scene_numbering,
        last_search_time: e.last_search_time,
        aired_after_season_number: e.aired_after_season_number,
        aired_before_season_number: e.aired_before_season_number,
        aired_before_episode_number: e.aired_before_episode_number,
        tvdb_id: e.tvdb_id,
        runtime: e.runtime,
        finale_type: e.finale_type.clone(),
    }
}

fn clamp_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// Statistics query row → `tv::stats::SeasonStatistics`.
pub fn season_statistics_from_row(row: &SeasonStatisticsRow) -> SeasonStatistics {
    SeasonStatistics {
        series_id: SeriesId::new(row.series_id),
        season_number: row.season_number,
        next_airing_string: row.next_airing_string.clone(),
        previous_airing_string: row.previous_airing_string.clone(),
        last_aired_string: row.last_aired_string.clone(),
        episode_file_count: clamp_i32(row.episode_file_count),
        episode_count: clamp_i32(row.episode_count),
        available_episode_count: clamp_i32(row.available_episode_count),
        total_episode_count: clamp_i32(row.total_episode_count),
        monitored_episode_count: clamp_i32(row.monitored_episode_count),
        size_on_disk: row.size_on_disk,
        release_groups_string: row.release_groups_string.clone(),
        release_types_string: row.release_types_string.clone(),
        episode_file_qualities_string: row.episode_file_qualities_string.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MediaCover, MediaCoverType, MonitorType, Season};

    #[test]
    fn series_round_trips_through_row() {
        let series = Series {
            id: SeriesId::new(3),
            tvdb_id: 42,
            title: "Title".into(),
            images: vec![MediaCover {
                cover_type: MediaCoverType::Poster,
                url: None,
                remote_url: Some("http://x/p.jpg".into()),
            }],
            seasons: vec![Season {
                season_number: 1,
                monitored: true,
                ..Default::default()
            }],
            language: Language::FRENCH,
            add_options: Some(AddSeriesOptions {
                monitor: MonitorType::Future,
                ..Default::default()
            }),
            pending_path: Some("/p".into()),
            ..Default::default()
        };
        let row = series_to_row(&series);
        assert_eq!(
            row.images,
            serde_json::json!([{"coverType": "poster", "remoteUrl": "http://x/p.jpg"}])
        );
        assert_eq!(
            row.seasons,
            Some(serde_json::json!([{"seasonNumber": 1, "monitored": true, "images": []}]))
        );
        assert_eq!(row.language, 2);
        let back = series_from_row(&row);
        assert_eq!(back, series);
    }
}
