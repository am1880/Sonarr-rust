//! Mappers between `sonarr-core` models and API resources, ported from
//! the upstream `*ResourceMapper` classes. Domain types never go on the
//! wire directly.

use std::path::Path;

use sonarr_core::ids::{
    CustomFormatId, DelayProfileId, IndexerId, NamingConfigId, QualityDefinitionId,
    QualityProfileId, ReleaseProfileId, SeriesId, TagId,
};
use sonarr_core::models as core;

use super::generated as api;
use crate::error::ApiError;

/// Converts between a core `int_enum` and an API enum via their shared
/// upstream integer values, falling back to the default.
macro_rules! enum_conv {
    ($fn_to:ident, $fn_from:ident, $core:ty, $api:ty) => {
        /// Core → API enum (same upstream integer value).
        pub fn $fn_to(v: $core) -> $api {
            <$api>::from_i32(v.as_i32()).unwrap_or_default()
        }

        /// API → core enum (same upstream integer value).
        pub fn $fn_from(v: $api) -> $core {
            <$core>::from_i32(v.as_i32()).unwrap_or_default()
        }
    };
}

enum_conv!(
    series_status_to_api,
    series_status_from_api,
    core::SeriesStatus,
    api::SeriesStatusType
);
enum_conv!(
    series_type_to_api,
    series_type_from_api,
    core::SeriesType,
    api::SeriesTypes
);
enum_conv!(
    new_item_monitor_to_api,
    new_item_monitor_from_api,
    core::NewItemMonitorType,
    api::NewItemMonitorTypes
);
enum_conv!(
    monitor_type_to_api,
    monitor_type_from_api,
    core::MonitorType,
    api::MonitorTypes
);
enum_conv!(
    cover_type_to_api,
    cover_type_from_api,
    core::MediaCoverType,
    api::MediaCoverTypes
);
enum_conv!(
    protocol_to_api,
    protocol_from_api,
    core::DownloadProtocol,
    api::DownloadProtocol
);

/// `QualitySource` (parser) → API.
pub fn quality_source_to_api(source: core::QualitySource) -> api::QualitySource {
    api::QualitySource::from_i32(source as i32).unwrap_or_default()
}

/// `ReleaseType` (parser) → API.
pub fn release_type_to_api(release_type: core::ReleaseType) -> api::ReleaseType {
    api::ReleaseType::from_i32(release_type.as_i32()).unwrap_or_default()
}

/// `ReleaseType` API → parser.
pub fn release_type_from_api(release_type: api::ReleaseType) -> core::ReleaseType {
    core::ReleaseType::from_i32(release_type.as_i32()).unwrap_or_default()
}

// ---- Quality / language -----------------------------------------------------

/// `Quality` as the API writes it (`{id, name, source, resolution}`).
pub fn quality_resource(q: &core::Quality) -> api::Quality {
    api::Quality {
        id: q.id,
        name: Some(q.name.to_string()),
        source: quality_source_to_api(q.source),
        resolution: q.resolution,
    }
}

/// API `Quality` → core, by id (`(Quality)resource.Quality.Id`). Unknown
/// ids are a bad request.
pub fn quality_from_resource(q: &api::Quality) -> Result<core::Quality, ApiError> {
    core::Quality::find_by_id(q.id)
        .ok_or_else(|| ApiError::BadRequest(format!("{} is not a valid quality id", q.id)))
}

/// `Revision`.
pub fn revision_resource(r: &core::Revision) -> api::Revision {
    api::Revision {
        version: r.version,
        real: r.real,
        is_repack: r.is_repack,
    }
}

/// `QualityModel` (`{quality, revision}`).
pub fn quality_model_resource(m: &core::QualityModel) -> api::QualityModel {
    api::QualityModel {
        quality: Some(quality_resource(&m.quality)),
        revision: Some(revision_resource(&m.revision)),
    }
}

/// API `QualityModel` → core.
pub fn quality_model_from_resource(m: &api::QualityModel) -> Result<core::QualityModel, ApiError> {
    let quality = match &m.quality {
        Some(q) => quality_from_resource(q)?,
        None => core::Quality::UNKNOWN,
    };
    let revision = m
        .revision
        .as_ref()
        .map(|r| core::Revision::new(r.version, r.real, r.is_repack))
        .unwrap_or_default();
    Ok(core::QualityModel::new(quality, revision))
}

/// `Language` (`{id, name}`).
pub fn language(l: &core::Language) -> api::Language {
    api::Language {
        id: l.id,
        name: Some(l.name.to_string()),
    }
}

/// API `Language` → core, by id (0 is Unknown, as `Language.FindById`).
pub fn language_from_resource(l: &api::Language) -> Result<core::Language, ApiError> {
    core::Language::find_by_id(l.id)
        .ok_or_else(|| ApiError::BadRequest(format!("{} is not a valid language id", l.id)))
}

// ---- Series -------------------------------------------------------------------

/// `MediaCover`.
pub fn media_cover(c: &core::MediaCover) -> api::MediaCover {
    api::MediaCover {
        cover_type: cover_type_to_api(c.cover_type),
        url: c.url.clone(),
        remote_url: c.remote_url.clone(),
    }
}

/// API `MediaCover` → core.
pub fn media_cover_from_resource(c: &api::MediaCover) -> core::MediaCover {
    core::MediaCover {
        cover_type: cover_type_from_api(c.cover_type),
        url: c.url.clone(),
        remote_url: c.remote_url.clone(),
    }
}

/// `Ratings`.
pub fn ratings(r: &core::Ratings) -> api::Ratings {
    api::Ratings {
        votes: r.votes,
        value: r.value,
    }
}

/// `AddSeriesOptions`.
pub fn add_series_options(o: &core::AddSeriesOptions) -> api::AddSeriesOptions {
    api::AddSeriesOptions {
        ignore_episodes_with_files: o.ignore_episodes_with_files,
        ignore_episodes_without_files: o.ignore_episodes_without_files,
        monitor: monitor_type_to_api(o.monitor),
        search_for_missing_episodes: o.search_for_missing_episodes,
        search_for_cutoff_unmet_episodes: o.search_for_cutoff_unmet_episodes,
    }
}

/// API `AddSeriesOptions` → core.
pub fn add_series_options_from_resource(o: &api::AddSeriesOptions) -> core::AddSeriesOptions {
    core::AddSeriesOptions {
        ignore_episodes_with_files: o.ignore_episodes_with_files,
        ignore_episodes_without_files: o.ignore_episodes_without_files,
        monitor: monitor_type_from_api(o.monitor),
        search_for_missing_episodes: o.search_for_missing_episodes,
        search_for_cutoff_unmet_episodes: o.search_for_cutoff_unmet_episodes,
    }
}

/// `SeasonResourceMapper.ToResource(includeImages)`.
pub fn season_resource(s: &core::Season, include_images: bool) -> api::SeasonResource {
    api::SeasonResource {
        season_number: s.season_number,
        monitored: s.monitored,
        // v4's `SeasonResource` has no `title`.
        title: None,
        statistics: None,
        images: include_images.then(|| s.images.iter().map(media_cover).collect()),
    }
}

/// `SeasonTypeResourceMapper.ToResource`.
pub fn season_type_resource(s: &core::SeasonType) -> api::SeasonTypeResource {
    api::SeasonTypeResource {
        name: Some(s.name.clone()),
        r#type: Some(s.kind.clone()),
        season_numbers: Some(s.season_numbers.clone()),
        episode_count: s.episode_count,
    }
}

/// `SeriesTranslationResourceMapper.ToResource`.
pub fn series_translation_resource(t: &core::SeriesTranslation) -> api::SeriesTranslationResource {
    api::SeriesTranslationResource {
        language: Some(language(&t.language)),
        title: Some(t.title.clone()),
        overview: t.overview.clone(),
    }
}

/// Percent of episodes with files (`decimal` upstream; 0 when no
/// episodes).
pub fn percent_of_episodes(episode_file_count: i32, episode_count: i32) -> f64 {
    if episode_count == 0 {
        0.0
    } else {
        f64::from(episode_file_count) / f64::from(episode_count) * 100.0
    }
}

/// `SeriesResourceMapper.ToResource(includeSeasonImages)`.
///
/// Like upstream, statistics, alternate titles, `nextAiring` /
/// `previousAiring`, `profileName`, `rootFolderPath` and `remotePoster` are
/// filled in by the controller. `language` is omitted: the core model has no
/// `Series.Language` yet.
///
/// The shape is upstream v4's (what the v4 web UI and third-party tools
/// receive everywhere a series is embedded: series, calendar, wanted,
/// history, queue): the generated DTO follows develop's openapi, so the
/// develop-only members (`seasonType`, `seasonTypes`, `translations`,
/// `pendingPath`, `originalTitle`, `cleanOriginalTitle`, `seasons[].title`)
/// are left out. `series_from_resource` merges onto the stored series, so
/// their stored values survive a PUT.
pub fn series_resource(s: &core::Series, include_season_images: bool) -> api::SeriesResource {
    let status = series_status_to_api(s.status);
    api::SeriesResource {
        id: s.id.get(),
        title: Some(s.title.clone()),
        alternate_titles: None,
        sort_title: Some(s.sort_title.clone()),
        status,
        ended: status == api::SeriesStatusType::Ended,
        profile_name: None,
        overview: s.overview.clone(),
        next_airing: None,
        previous_airing: None,
        network: s.network.clone(),
        air_time: s.air_time.clone(),
        images: Some(s.images.iter().map(media_cover).collect()),
        language: None,
        original_language: Some(language(&s.original_language)),
        remote_poster: None,
        season_type: None,
        seasons: Some(
            s.seasons
                .iter()
                .map(|season| season_resource(season, include_season_images))
                .collect(),
        ),
        season_types: None,
        translations: None,
        year: s.year,
        path: Some(s.path.clone()),
        pending_path: None,
        quality_profile_id: s.quality_profile_id.get(),
        season_folder: s.season_folder,
        monitored: s.monitored,
        monitor_new_items: new_item_monitor_to_api(s.monitor_new_items),
        use_scene_numbering: s.use_scene_numbering,
        runtime: s.runtime,
        tvdb_id: s.tvdb_id,
        tv_rage_id: s.tv_rage_id,
        tv_maze_id: s.tv_maze_id,
        tmdb_id: s.tmdb_id,
        first_aired: s.first_aired,
        last_aired: s.last_aired,
        series_type: series_type_to_api(s.series_type),
        clean_title: Some(s.clean_title.clone()),
        original_title: None,
        clean_original_title: None,
        imdb_id: s.imdb_id.clone(),
        title_slug: Some(s.title_slug.clone()),
        root_folder_path: None,
        folder: None,
        folders: None,
        certification: s.certification.clone(),
        genres: Some(s.genres.clone()),
        tags: Some(s.tags.iter().map(|t| t.get()).collect()),
        added: s.added,
        add_options: s.add_options.as_ref().map(add_series_options),
        ratings: Some(ratings(&s.ratings)),
        statistics: None,
        episodes_changed: None,
        language_profile_id: 1,
    }
}

/// `SeriesResourceMapper.ToModel`. Fields the resource does not carry keep
/// their defaults; merge onto the stored series for updates
/// (`Series.ApplyChanges`).
pub fn series_from_resource(r: &api::SeriesResource) -> Result<core::Series, ApiError> {
    Ok(core::Series {
        id: SeriesId::new(r.id),
        title: r.title.clone().unwrap_or_default(),
        sort_title: r.sort_title.clone().unwrap_or_default(),
        status: series_status_from_api(r.status),
        overview: r.overview.clone(),
        network: r.network.clone(),
        air_time: r.air_time.clone(),
        images: r
            .images
            .iter()
            .flatten()
            .map(media_cover_from_resource)
            .collect(),
        season_type: Some(
            r.season_type
                .clone()
                .unwrap_or_else(|| "official".to_string()),
        ),
        seasons: r
            .seasons
            .iter()
            .flatten()
            .map(|s| core::Season {
                season_number: s.season_number,
                monitored: s.monitored,
                title: s.title.clone(),
                images: Vec::new(),
            })
            .collect(),
        season_types: r
            .season_types
            .iter()
            .flatten()
            .map(|s| core::SeasonType {
                name: s.name.clone().unwrap_or_default(),
                kind: s.r#type.clone().unwrap_or_default(),
                season_numbers: s.season_numbers.clone().unwrap_or_default(),
                episode_count: s.episode_count,
            })
            .collect(),
        translations: r
            .translations
            .iter()
            .flatten()
            .map(|t| {
                Ok(core::SeriesTranslation {
                    series_id: SeriesId::new(r.id),
                    language: match &t.language {
                        Some(l) => language_from_resource(l)?,
                        None => core::Language::UNKNOWN,
                    },
                    title: t.title.clone().unwrap_or_default(),
                    clean_title: String::new(),
                    overview: t.overview.clone(),
                })
            })
            .collect::<Result<_, ApiError>>()?,
        year: r.year,
        original_language: match &r.original_language {
            Some(l) => language_from_resource(l)?,
            None => core::Language::ENGLISH,
        },
        path: r.path.clone().unwrap_or_default(),
        quality_profile_id: QualityProfileId::new(r.quality_profile_id),
        season_folder: r.season_folder,
        monitored: r.monitored,
        monitor_new_items: new_item_monitor_from_api(r.monitor_new_items),
        use_scene_numbering: r.use_scene_numbering,
        runtime: r.runtime,
        tvdb_id: r.tvdb_id,
        tv_rage_id: r.tv_rage_id,
        tv_maze_id: r.tv_maze_id,
        tmdb_id: r.tmdb_id,
        first_aired: r.first_aired,
        series_type: series_type_from_api(r.series_type),
        clean_title: r.clean_title.clone().unwrap_or_default(),
        original_title: r.original_title.clone(),
        clean_original_title: r.clean_original_title.clone(),
        imdb_id: r.imdb_id.clone(),
        title_slug: r.title_slug.clone().unwrap_or_default(),
        root_folder_path: r.root_folder_path.clone(),
        certification: r.certification.clone(),
        genres: r.genres.clone().unwrap_or_default(),
        tags: r.tags.iter().flatten().map(|t| TagId::new(*t)).collect(),
        added: r.added,
        add_options: r.add_options.as_ref().map(add_series_options_from_resource),
        ratings: r
            .ratings
            .as_ref()
            .map(|x| core::Ratings {
                votes: x.votes,
                value: x.value,
            })
            .unwrap_or_default(),
        ..Default::default()
    })
}

// ---- Episodes -------------------------------------------------------------------

/// `EpisodeResourceMapper.ToResource`. Upstream leaves `series`,
/// `episodeFile` and `images` unset here; controllers add them on request
/// (`includeSeries`, `includeEpisodeFile`, `includeImages`).
pub fn episode_resource(e: &core::Episode) -> api::EpisodeResource {
    api::EpisodeResource {
        id: e.id.get(),
        series_id: e.series_id.get(),
        tvdb_id: e.tvdb_id,
        episode_file_id: e.episode_file_id.get(),
        season_number: e.season_number,
        episode_number: e.episode_number,
        title: Some(e.title.clone()),
        air_date: e.air_date.clone(),
        air_date_utc: e.air_date_utc,
        last_search_time: e.last_search_time,
        runtime: e.runtime,
        finale_type: e.finale_type.clone(),
        overview: e.overview.clone(),
        episode_file: None,
        has_file: e.has_file(),
        monitored: e.monitored,
        absolute_episode_number: e.absolute_episode_number,
        scene_absolute_episode_number: e.scene_absolute_episode_number,
        scene_episode_number: e.scene_episode_number,
        scene_season_number: e.scene_season_number,
        unverified_scene_numbering: e.unverified_scene_numbering,
        series: None,
        images: None,
        grabbed: false,
    }
}

/// Values the episode-file mapper needs from services (upstream passes
/// `IUpgradableSpecification` and `ICustomFormatCalculationService`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EpisodeFileExtras {
    /// `upgradableSpecification.QualityCutoffNotMet(profile, quality)`.
    pub quality_cutoff_not_met: bool,
    /// Matched custom formats (`ToResource(false)`: id and name only).
    pub custom_formats: Vec<api::CustomFormatResource>,
    /// `profile.CalculateCustomFormatScore(formats)`.
    pub custom_format_score: i32,
    /// Formatted media info (`MediaInfoFormatter` output), if any.
    pub media_info: Option<MediaInfoFormats>,
}

/// `MediaInfoFormatter` results the media-info mapper needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaInfoFormats {
    pub audio_channels: f64,
    pub audio_codec: Option<String>,
    pub video_codec: Option<String>,
    pub video_dynamic_range: Option<String>,
    pub video_dynamic_range_type: Option<String>,
}

/// `EpisodeFileResourceMapper.ToResource(series, ...)`; `path` is
/// `Path.Combine(series.Path, relativePath)`.
pub fn episode_file_resource(
    f: &core::EpisodeFile,
    series_path: &str,
    extras: &EpisodeFileExtras,
) -> api::EpisodeFileResource {
    api::EpisodeFileResource {
        id: f.id.get(),
        series_id: f.series_id.get(),
        season_number: f.season_number,
        relative_path: Some(f.relative_path.clone()),
        path: Some(
            Path::new(series_path)
                .join(&f.relative_path)
                .to_string_lossy()
                .into_owned(),
        ),
        size: f.size,
        date_added: f.date_added,
        scene_name: f.scene_name.clone(),
        release_group: f.release_group.clone(),
        languages: Some(f.languages.iter().map(language).collect()),
        quality: Some(quality_model_resource(&f.quality)),
        custom_formats: Some(extras.custom_formats.clone()),
        custom_format_score: extras.custom_format_score,
        indexer_flags: Some(f.indexer_flags.bits()),
        release_type: release_type_to_api(f.release_type),
        media_info: f
            .media_info
            .as_ref()
            .map(|m| media_info_resource(m, extras.media_info.as_ref())),
        quality_cutoff_not_met: extras.quality_cutoff_not_met,
    }
}

/// `MediaInfoResourceMapper.ToResource`. Codec / channel / HDR formatting
/// comes from `formats` (core's `MediaInfoFormatter` port).
pub fn media_info_resource(
    m: &core::MediaInfo,
    formats: Option<&MediaInfoFormats>,
) -> api::MediaInfoResource {
    let primary = m.primary_audio_stream();
    let join = |langs: Vec<Option<String>>| {
        let parts: Vec<String> = langs.into_iter().flatten().collect();
        parts.join("/")
    };
    let default_formats = MediaInfoFormats::default();
    let formats = formats.unwrap_or(&default_formats);
    api::MediaInfoResource {
        id: 0,
        audio_bitrate: primary.map(|a| a.bitrate).unwrap_or(0),
        audio_channels: formats.audio_channels,
        audio_codec: formats.audio_codec.clone(),
        audio_languages: Some(join(
            m.audio_streams.iter().map(|a| a.language.clone()).collect(),
        )),
        audio_stream_count: i32::try_from(m.audio_streams.len()).unwrap_or(i32::MAX),
        video_bit_depth: m.video_bit_depth,
        video_bitrate: m.video_bitrate,
        video_codec: formats.video_codec.clone(),
        video_fps: (m.video_fps * 1000.0).round() / 1000.0,
        video_dynamic_range: formats.video_dynamic_range.clone(),
        video_dynamic_range_type: formats.video_dynamic_range_type.clone(),
        resolution: Some(format!("{}x{}", m.width, m.height)),
        run_time: Some(format_runtime(m.run_time)),
        scan_type: m.scan_type.clone(),
        subtitles: Some(join(
            m.subtitle_streams
                .iter()
                .map(|s| s.language.clone())
                .collect(),
        )),
    }
}

/// `MediaInfoResourceMapper.FormatRuntime`: `H:MM:SS` or `M:SS` (hours of
/// the `TimeSpan`'s hour component, i.e. days are dropped as upstream).
pub fn format_runtime(d: std::time::Duration) -> String {
    let total = d.as_secs();
    let hours = (total / 3600) % 24;
    let minutes = (total / 60) % 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

// ---- Quality profiles / definitions ---------------------------------------------

/// `QualityProfileQualityItem` → resource.
///
/// v4's `QualityProfileQualityItemResource` has no size members (sizes
/// live on the quality definitions there), so the develop-only
/// `minSize` / `maxSize` / `preferredSize` are not sent; the quality
/// profile controller keeps the stored values when a PUT omits them.
pub fn quality_profile_item_resource(
    i: &core::QualityProfileQualityItem,
) -> api::QualityProfileQualityItemResource {
    api::QualityProfileQualityItemResource {
        id: i.id,
        name: i.name.clone(),
        quality: i.quality.as_ref().map(quality_resource),
        items: Some(i.items.iter().map(quality_profile_item_resource).collect()),
        allowed: i.allowed,
        min_size: None,
        max_size: None,
        preferred_size: None,
    }
}

/// Resource → `QualityProfileQualityItem`.
pub fn quality_profile_item_from_resource(
    r: &api::QualityProfileQualityItemResource,
) -> Result<core::QualityProfileQualityItem, ApiError> {
    Ok(core::QualityProfileQualityItem {
        id: r.id,
        name: r.name.clone(),
        quality: r.quality.as_ref().map(quality_from_resource).transpose()?,
        items: r
            .items
            .iter()
            .flatten()
            .map(quality_profile_item_from_resource)
            .collect::<Result<_, _>>()?,
        allowed: r.allowed,
        min_size: r.min_size,
        max_size: r.max_size,
        preferred_size: r.preferred_size,
    })
}

/// `ProfileResourceMapper.ToResource(QualityProfile)`. Format names are
/// looked up with `format_name` (upstream reads the lazy-loaded
/// `ProfileFormatItem.Format.Name`).
pub fn quality_profile_resource(
    p: &core::QualityProfile,
    format_name: impl Fn(CustomFormatId) -> Option<String>,
) -> api::QualityProfileResource {
    api::QualityProfileResource {
        id: p.id.get(),
        name: Some(p.name.clone()),
        upgrade_allowed: p.upgrade_allowed,
        cutoff: p.cutoff,
        items: Some(p.items.iter().map(quality_profile_item_resource).collect()),
        min_format_score: p.min_format_score,
        cutoff_format_score: p.cutoff_format_score,
        min_upgrade_format_score: p.min_upgrade_format_score,
        format_items: Some(
            p.format_items
                .iter()
                .map(|f| api::ProfileFormatItemResource {
                    id: 0,
                    format: f.format.get(),
                    name: format_name(f.format),
                    score: f.score,
                })
                .collect(),
        ),
    }
}

/// `ProfileResourceMapper.ToModel`.
pub fn quality_profile_from_resource(
    r: &api::QualityProfileResource,
) -> Result<core::QualityProfile, ApiError> {
    Ok(core::QualityProfile {
        id: QualityProfileId::new(r.id),
        name: r.name.clone().unwrap_or_default(),
        upgrade_allowed: r.upgrade_allowed,
        cutoff: r.cutoff,
        min_format_score: r.min_format_score,
        cutoff_format_score: r.cutoff_format_score,
        min_upgrade_format_score: r.min_upgrade_format_score,
        format_items: r
            .format_items
            .iter()
            .flatten()
            .map(|f| core::ProfileFormatItem {
                format: CustomFormatId::new(f.format),
                score: f.score,
            })
            .collect(),
        items: r
            .items
            .iter()
            .flatten()
            .map(quality_profile_item_from_resource)
            .collect::<Result<_, _>>()?,
    })
}

/// `QualityDefinitionResourceMapper.ToResource`.
pub fn quality_definition_resource(d: &core::QualityDefinition) -> api::QualityDefinitionResource {
    api::QualityDefinitionResource {
        id: d.id.get(),
        quality: Some(quality_resource(&d.quality)),
        title: Some(d.title.clone()),
        weight: d.weight,
        min_size: d.min_size,
        max_size: d.max_size,
        preferred_size: d.preferred_size,
    }
}

/// `QualityDefinitionResourceMapper.ToModel`.
pub fn quality_definition_from_resource(
    r: &api::QualityDefinitionResource,
) -> Result<core::QualityDefinition, ApiError> {
    Ok(core::QualityDefinition {
        id: QualityDefinitionId::new(r.id),
        quality: match &r.quality {
            Some(q) => quality_from_resource(q)?,
            None => core::Quality::UNKNOWN,
        },
        title: r.title.clone().unwrap_or_default(),
        group_name: None,
        weight: r.weight,
        min_size: r.min_size,
        max_size: r.max_size,
        preferred_size: r.preferred_size,
    })
}

// ---- Naming -------------------------------------------------------------------

/// `NamingConfigResourceMapper.ToResource` (enums as integers upstream).
pub fn naming_config_resource(n: &core::NamingConfig) -> api::NamingConfigResource {
    api::NamingConfigResource {
        id: n.id.get(),
        rename_episodes: n.rename_episodes,
        replace_illegal_characters: n.replace_illegal_characters,
        colon_replacement_format: n.colon_replacement_format.as_i32(),
        custom_colon_replacement_format: Some(n.custom_colon_replacement_format.clone()),
        multi_episode_style: n.multi_episode_style.as_i32(),
        standard_episode_format: Some(n.standard_episode_format.clone()),
        daily_episode_format: Some(n.daily_episode_format.clone()),
        anime_episode_format: Some(n.anime_episode_format.clone()),
        series_folder_format: Some(n.series_folder_format.clone()),
        season_folder_format: Some(n.season_folder_format.clone()),
        specials_folder_format: Some(n.specials_folder_format.clone()),
    }
}

/// `NamingConfigResourceMapper.ToModel`; unknown enum integers are a bad
/// request.
pub fn naming_config_from_resource(
    r: &api::NamingConfigResource,
) -> Result<core::NamingConfig, ApiError> {
    Ok(core::NamingConfig {
        id: NamingConfigId::new(r.id),
        rename_episodes: r.rename_episodes,
        replace_illegal_characters: r.replace_illegal_characters,
        colon_replacement_format: core::ColonReplacementFormat::from_i32(
            r.colon_replacement_format,
        )
        .ok_or_else(|| {
            ApiError::validation("ColonReplacementFormat", "Invalid colon replacement format")
        })?,
        custom_colon_replacement_format: r
            .custom_colon_replacement_format
            .clone()
            .unwrap_or_default(),
        multi_episode_style: core::MultiEpisodeStyle::from_i32(r.multi_episode_style).ok_or_else(
            || ApiError::validation("MultiEpisodeStyle", "Invalid multi-episode style"),
        )?,
        standard_episode_format: r.standard_episode_format.clone().unwrap_or_default(),
        daily_episode_format: r.daily_episode_format.clone().unwrap_or_default(),
        anime_episode_format: r.anime_episode_format.clone().unwrap_or_default(),
        series_folder_format: r.series_folder_format.clone().unwrap_or_default(),
        season_folder_format: r.season_folder_format.clone().unwrap_or_default(),
        specials_folder_format: r.specials_folder_format.clone().unwrap_or_default(),
    })
}

// ---- Delay / release profiles ---------------------------------------------------

/// `DelayProfileResourceMapper.ToResource`.
pub fn delay_profile_resource(d: &core::DelayProfile) -> api::DelayProfileResource {
    api::DelayProfileResource {
        id: d.id.get(),
        enable_usenet: d.enable_usenet,
        enable_torrent: d.enable_torrent,
        preferred_protocol: protocol_to_api(d.preferred_protocol),
        usenet_delay: d.usenet_delay,
        torrent_delay: d.torrent_delay,
        bypass_if_highest_quality: d.bypass_if_highest_quality,
        bypass_if_above_custom_format_score: d.bypass_if_above_custom_format_score,
        minimum_custom_format_score: d.minimum_custom_format_score,
        order: d.order,
        tags: Some(d.tags.iter().map(|t| t.get()).collect()),
    }
}

/// `DelayProfileResourceMapper.ToModel`.
pub fn delay_profile_from_resource(r: &api::DelayProfileResource) -> core::DelayProfile {
    core::DelayProfile {
        id: DelayProfileId::new(r.id),
        enable_usenet: r.enable_usenet,
        enable_torrent: r.enable_torrent,
        preferred_protocol: protocol_from_api(r.preferred_protocol),
        usenet_delay: r.usenet_delay,
        torrent_delay: r.torrent_delay,
        order: r.order,
        bypass_if_highest_quality: r.bypass_if_highest_quality,
        bypass_if_above_custom_format_score: r.bypass_if_above_custom_format_score,
        minimum_custom_format_score: r.minimum_custom_format_score,
        tags: r.tags.iter().flatten().map(|t| TagId::new(*t)).collect(),
    }
}

/// `RestrictionResourceMapper.ToResource` (`indexerId` is the first of the
/// profile's indexer ids, or 0).
pub fn release_profile_resource(p: &core::ReleaseProfile) -> api::ReleaseProfileResource {
    let strings = |v: &[String]| {
        serde_json::Value::Array(v.iter().cloned().map(serde_json::Value::String).collect())
    };
    api::ReleaseProfileResource {
        id: p.id.get(),
        name: p.name.clone(),
        enabled: p.enabled,
        required: Some(strings(&p.required)),
        ignored: Some(strings(&p.ignored)),
        air_date_restriction: p.air_date_restriction,
        air_date_grace_period: p.air_date_grace_period,
        allow_season_pack_without_all_episodes_aired: p
            .allow_season_pack_without_all_episodes_aired,
        indexer_id: p.indexer_ids.first().map(|i| i.get()).unwrap_or(0),
        tags: Some(p.tags.iter().map(|t| t.get()).collect()),
        excluded_tags: Some(p.excluded_tags.iter().map(|t| t.get()).collect()),
    }
}

/// `ParseArray`: `required` / `ignored` may be a string array or a
/// comma-separated string (accepted for backward compatibility).
pub fn parse_term_list(
    value: Option<&serde_json::Value>,
    title: &str,
) -> Result<Vec<String>, ApiError> {
    let split = |s: &str| {
        s.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    match value {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(serde_json::Value::String(s)) => Ok(split(s)),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|i| match i {
                serde_json::Value::String(s) => Ok(s.clone()),
                _ => Err(()),
            })
            .collect::<Result<Vec<_>, ()>>()
            .map_err(|()| invalid_terms(title)),
        Some(_) => Err(invalid_terms(title)),
    }
}

fn invalid_terms(title: &str) -> ApiError {
    ApiError::BadRequest(format!(
        "Invalid field {title}, should be string or string array"
    ))
}

/// `RestrictionResourceMapper.ToModel` (`IndexerIds = [indexerId]`).
pub fn release_profile_from_resource(
    r: &api::ReleaseProfileResource,
) -> Result<core::ReleaseProfile, ApiError> {
    Ok(core::ReleaseProfile {
        id: ReleaseProfileId::new(r.id),
        name: r.name.clone(),
        enabled: r.enabled,
        required: parse_term_list(r.required.as_ref(), "required")?,
        ignored: parse_term_list(r.ignored.as_ref(), "ignored")?,
        air_date_restriction: r.air_date_restriction,
        air_date_grace_period: r.air_date_grace_period,
        allow_season_pack_without_all_episodes_aired: r
            .allow_season_pack_without_all_episodes_aired,
        indexer_ids: vec![IndexerId::new(r.indexer_id)],
        tags: r.tags.iter().flatten().map(|t| TagId::new(*t)).collect(),
        excluded_tags: r
            .excluded_tags
            .iter()
            .flatten()
            .map(|t| TagId::new(*t))
            .collect(),
    })
}

// ---- Custom formats ---------------------------------------------------------------

/// Schema details of one specification (`SchemaBuilder.ToSchema(spec)`
/// plus the specification's `ImplementationName` / `InfoLink`), supplied
/// by the custom-format service that knows each specification type.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecificationSchema {
    pub implementation_name: Option<String>,
    pub info_link: Option<String>,
    pub fields: Vec<api::Field>,
}

/// `CustomFormatSpecificationSchemaMapper.ToSchema`. Fields come from
/// `describe`.
pub fn custom_format_specification_schema(
    spec: &sonarr_core::custom_formats::Specification,
    describe: &dyn Fn(&sonarr_core::custom_formats::Specification) -> SpecificationSchema,
) -> api::CustomFormatSpecificationSchema {
    let details = describe(spec);
    api::CustomFormatSpecificationSchema {
        id: 0,
        name: Some(spec.name.clone()),
        implementation: Some(spec.kind.type_name().to_string()),
        implementation_name: details.implementation_name,
        info_link: details.info_link,
        negate: spec.negate,
        required: spec.required,
        fields: Some(details.fields),
        presets: None,
    }
}

/// `CustomFormatResourceMapper.ToResource(includeDetails)`.
pub fn custom_format_resource(
    cf: &core::CustomFormat,
    include_details: bool,
    describe: &dyn Fn(&sonarr_core::custom_formats::Specification) -> SpecificationSchema,
) -> api::CustomFormatResource {
    let mut resource = api::CustomFormatResource {
        id: cf.id.get(),
        name: Some(cf.name.clone()),
        include_custom_format_when_renaming: None,
        specifications: None,
    };
    if include_details {
        resource.include_custom_format_when_renaming = Some(cf.include_custom_format_when_renaming);
        resource.specifications = Some(
            cf.specifications
                .iter()
                .map(|s| custom_format_specification_schema(s, describe))
                .collect(),
        );
    }
    resource
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn runtime_format() {
        assert_eq!(format_runtime(Duration::from_secs(42 * 60 + 5)), "42:05");
        assert_eq!(
            format_runtime(Duration::from_secs(3600 + 2 * 60 + 3)),
            "1:02:03"
        );
        assert_eq!(format_runtime(Duration::from_secs(7)), "0:07");
    }

    #[test]
    fn term_lists_accept_string_or_array() {
        let v = serde_json::json!("a, b,,c");
        assert_eq!(
            parse_term_list(Some(&v), "required").unwrap(),
            vec!["a", "b", "c"]
        );
        let v = serde_json::json!(["x", "y"]);
        assert_eq!(
            parse_term_list(Some(&v), "required").unwrap(),
            vec!["x", "y"]
        );
        assert!(parse_term_list(Some(&serde_json::json!(3)), "ignored").is_err());
        assert!(parse_term_list(None, "ignored").unwrap().is_empty());
    }

    #[test]
    fn enum_conversions_keep_upstream_values() {
        assert_eq!(
            series_status_to_api(core::SeriesStatus::Deleted),
            api::SeriesStatusType::Deleted
        );
        assert_eq!(
            monitor_type_to_api(core::MonitorType::Skip),
            api::MonitorTypes::Skip
        );
        assert_eq!(
            quality_source_to_api(core::QualitySource::Dvd),
            api::QualitySource::Dvd
        );
        assert_eq!(
            protocol_from_api(api::DownloadProtocol::Torrent),
            core::DownloadProtocol::Torrent
        );
    }
}
