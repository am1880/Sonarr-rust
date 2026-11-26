//! Row ↔ model mapping for `Episodes` and `EpisodeFiles`, plus the minimal
//! read-only mappings this area needs for `Series`, `QualityProfiles` and
//! `CustomFormats` (the series and settings areas own the full versions).

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde_json::Value;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{
    EpisodeFileRow, EpisodeRow, QualityModel as DbQualityModel, Revision as DbRevision, SeriesRow,
};
use sonarr_db::repositories::profiles::{CustomFormatRow, QualityProfileRow};
use sonarr_parser::{IndexerFlags, Language, Quality, QualityModel, ReleaseType, Revision};

use crate::custom_formats::Specification;
use crate::ids::{
    CustomFormatId, EpisodeFileId, EpisodeId, QualityProfileId, SeriesId, TagId,
};
use crate::models::{
    CustomFormat, Episode, EpisodeFile, NewItemMonitorType, ProfileFormatItem, QualityProfile,
    Series, SeriesStatus, SeriesType,
};

/// Decodes an embedded document, falling back to the default when it is
/// missing or does not have the expected shape (upstream's lenient reader).
fn doc<T: DeserializeOwned + Default>(value: Option<&Value>, what: &str) -> T {
    match value {
        None | Some(Value::Null) => T::default(),
        Some(v) => serde_json::from_value(v.clone()).unwrap_or_else(|e| {
            tracing::warn!("Unable to read embedded {what} document: {e}");
            T::default()
        }),
    }
}

fn to_doc<T: serde::Serialize>(value: &T) -> Option<Value> {
    serde_json::to_value(value).ok()
}

// ---- Episodes -----------------------------------------------------------------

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
        ratings: doc(row.ratings.as_ref(), "Episodes.Ratings"),
        images: doc(row.images.as_ref(), "Episodes.Images"),
        last_search_time: row.last_search_time,
        runtime: row.runtime,
        finale_type: row.finale_type.clone(),
        absolute_episode_number_added: false,
    }
}

/// Model → `Episodes` row.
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
        ratings: to_doc(&e.ratings),
        images: to_doc(&e.images),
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

// ---- Episode files ------------------------------------------------------------

/// Stored `QualityModel` → parser model (unknown ids read as `Unknown`).
pub fn quality_from_db(q: &DbQualityModel) -> QualityModel {
    QualityModel::new(
        Quality::find_by_id(q.quality).unwrap_or(Quality::UNKNOWN),
        Revision::new(q.revision.version, q.revision.real, q.revision.is_repack),
    )
}

/// Parser `QualityModel` → stored form.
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

/// Language ids → languages (unknown ids read as `Unknown`).
pub fn languages_from_ids(ids: &[i32]) -> Vec<Language> {
    ids.iter()
        .map(|id| Language::find_by_id(*id).unwrap_or(Language::UNKNOWN))
        .collect()
}

/// `EpisodeFiles` row → model (`path` is left unset).
pub fn episode_file_from_row(row: &EpisodeFileRow) -> EpisodeFile {
    EpisodeFile {
        id: EpisodeFileId::new(row.id),
        series_id: SeriesId::new(row.series_id),
        season_number: row.season_number,
        relative_path: row.relative_path.clone().unwrap_or_default(),
        path: None,
        size: row.size,
        date_added: row.date_added,
        original_file_path: row.original_file_path.clone(),
        scene_name: row.scene_name.clone(),
        release_group: row.release_group.clone(),
        release_hash: row.release_hash.clone(),
        quality: quality_from_db(&row.quality.0),
        indexer_flags: IndexerFlags(row.indexer_flags),
        media_info: row
            .media_info
            .as_ref()
            .filter(|v| !v.is_null())
            .and_then(|v| match serde_json::from_value(v.clone()) {
                Ok(m) => Some(m),
                Err(e) => {
                    tracing::warn!("Unable to read media info of episode file {}: {e}", row.id);
                    None
                }
            }),
        languages: languages_from_ids(&row.languages.0),
        release_type: ReleaseType::from_i32(row.release_type).unwrap_or_default(),
    }
}

/// Model → `EpisodeFiles` row.
pub fn episode_file_to_row(f: &EpisodeFile) -> EpisodeFileRow {
    EpisodeFileRow {
        id: f.id.get(),
        series_id: f.series_id.get(),
        quality: Json(quality_to_db(&f.quality)),
        size: f.size,
        date_added: f.date_added,
        season_number: f.season_number,
        scene_name: f.scene_name.clone(),
        release_group: f.release_group.clone(),
        media_info: f.media_info.as_ref().and_then(to_doc),
        relative_path: Some(f.relative_path.clone()),
        original_file_path: f.original_file_path.clone(),
        languages: Json(f.languages.iter().map(|l| l.id).collect()),
        indexer_flags: f.indexer_flags.0,
        release_type: f.release_type.as_i32(),
        release_hash: f.release_hash.clone(),
    }
}

// ---- Series (read-only, duplicated from the series area) -----------------------

/// `Series` row → model, for embedding series in episode resources and for
/// custom-format / cutoff calculation. The series area owns the full
/// mapping (including writes); this one only reads.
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
        images: doc(Some(&row.images), "Series.Images"),
        series_type: SeriesType::from_i32(row.series_type).unwrap_or_default(),
        network: row.network.clone(),
        use_scene_numbering: row.use_scene_numbering,
        title_slug: row.title_slug.clone().unwrap_or_default(),
        path: row.path.clone(),
        pending_path: row.pending_path.clone(),
        year: row.year,
        ratings: doc(row.ratings.as_ref(), "Series.Ratings"),
        genres: {
            let StringList(genres) = &row.genres;
            genres.clone()
        },
        actors: doc(row.actors.as_ref(), "Series.Actors"),
        certification: row.certification.clone(),
        root_folder_path: None,
        added: row.added,
        first_aired: row.first_aired,
        last_aired: row.last_aired,
        original_language: Language::find_by_id(row.original_language)
            .unwrap_or(Language::UNKNOWN),
        original_country: row.original_country.clone(),
        original_title: row.original_title.clone(),
        clean_original_title: row.clean_original_title.clone(),
        season_type: row.season_type.clone(),
        season_types: doc(row.season_types.as_ref(), "Series.SeasonTypes"),
        translations: Vec::new(),
        seasons: doc(row.seasons.as_ref(), "Series.Seasons"),
        tags: row.tags.0.iter().copied().map(TagId::new).collect(),
        add_options: row
            .add_options
            .as_ref()
            .filter(|v| !v.is_null())
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
    }
}

// ---- Profiles and custom formats (read-only, duplicated from settings) ---------

/// `QualityProfiles` row → model. Format items of custom formats not in
/// `known_formats` are dropped (upstream `QualityProfileRepository.Query`).
pub fn quality_profile_from_row(
    row: &QualityProfileRow,
    known_formats: &BTreeSet<i32>,
) -> QualityProfile {
    QualityProfile {
        id: QualityProfileId::new(row.id),
        name: row.name.clone(),
        upgrade_allowed: row.upgrade_allowed,
        cutoff: row.cutoff,
        min_format_score: row.min_format_score,
        cutoff_format_score: row.cutoff_format_score,
        min_upgrade_format_score: row.min_upgrade_format_score,
        format_items: row
            .format_items
            .iter()
            .filter(|i| known_formats.contains(&i.format))
            .map(|i| ProfileFormatItem {
                format: CustomFormatId::new(i.format),
                score: i.score,
            })
            .collect(),
        items: row
            .items
            .iter()
            .filter_map(|v| match serde_json::from_value(v.clone()) {
                Ok(item) => Some(item),
                Err(e) => {
                    tracing::warn!("Unable to read item of quality profile {}: {e}", row.id);
                    None
                }
            })
            .collect(),
    }
}

/// `CustomFormats` row → model; unreadable specifications are skipped.
pub fn custom_format_from_row(row: &CustomFormatRow) -> CustomFormat {
    CustomFormat {
        id: CustomFormatId::new(row.id),
        name: row.name.clone(),
        include_custom_format_when_renaming: row.include_custom_format_when_renaming,
        specifications: row
            .specifications
            .iter()
            .filter_map(|s| {
                let wrapper = serde_json::json!({"type": s.type_name, "body": s.body});
                match Specification::from_stored_json(&wrapper) {
                    Ok(spec) => Some(spec),
                    Err(e) => {
                        tracing::warn!(
                            "Unable to read specification of custom format {}: {e}",
                            row.id
                        );
                        None
                    }
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_round_trips() {
        let e = Episode {
            id: EpisodeId::new(3),
            series_id: SeriesId::new(1),
            title: "Pilot".into(),
            monitored: true,
            air_date: Some("2020-01-02".into()),
            ..Default::default()
        };
        assert_eq!(episode_from_row(&episode_to_row(&e)), e);
    }

    #[test]
    fn episode_file_round_trips() {
        let f = EpisodeFile {
            id: EpisodeFileId::new(2),
            series_id: SeriesId::new(1),
            relative_path: "Season 1/a.mkv".into(),
            quality: QualityModel::new(Quality::HDTV_720P, Revision::new(2, 0, true)),
            languages: vec![Language::ENGLISH],
            release_type: ReleaseType::SingleEpisode,
            ..Default::default()
        };
        assert_eq!(episode_file_from_row(&episode_file_to_row(&f)), f);
    }
}
