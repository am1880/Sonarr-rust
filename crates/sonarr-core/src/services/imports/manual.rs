//! Upstream `MediaFiles/EpisodeImport/Manual/ManualImportService.cs`: the
//! items of `GET /manualimport`, reprocessing edited items
//! (`POST /manualimport`) and the `ManualImport` command.

use serde_json::Value;
use sonarr_download::DownloadClientItem;
use sonarr_parser::language::parse_languages;
use sonarr_parser::quality::parse_quality;
use sonarr_parser::title::{clean_series_title, parse_path, parse_release_group, parse_title};

use super::aggregation::augment;
use super::completed::{download_completed, local_item, output_path};
use super::decision_maker::{
    filter_existing_files, get_decision, get_import_decisions, local_download_item, DecisionRequest,
};
use super::downloaded::should_delete_folder;
use super::env::ImportEnv;
use super::error::{ImportError, ImportResultT};
use super::import_approved::import;
use super::types::{
    ImportDecision, ImportRejection, ImportRejectionReason as R, ImportResult, ImportResultType,
};
use crate::decision::ports::TrackedDownloadState;
use crate::disk::path_ext::{
    get_directory_name, get_file_name_without_extension, get_relative_path, is_parent_path,
    path_equals,
};
use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};
use crate::media_files::disk_scan::{filter_paths, get_video_files};
use crate::models::{
    CustomFormat, Episode, EpisodeFile, IndexerFlags, Language, LocalEpisode, Quality,
    QualityModel, ReleaseType, Revision, Series,
};
use crate::services::activity::tracked::{self, TrackedDownload};
use crate::services::commands::types::{ImportMode, ManualImport, ManualImportFile};
use crate::services::commands::{CommandError, CommandModel};
use crate::services::episodes::{EpisodeFileService, EpisodeService};
use crate::services::series::SeriesService;

/// Upstream `ManualImportItem`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManualImportItem {
    pub path: String,
    pub relative_path: String,
    pub folder_name: Option<String>,
    pub name: Option<String>,
    pub size: i64,
    pub series: Option<Series>,
    pub season_number: Option<i32>,
    pub episodes: Vec<Episode>,
    pub episode_file_id: Option<EpisodeFileId>,
    pub release_group: Option<String>,
    pub quality: Option<QualityModel>,
    pub languages: Option<Vec<Language>>,
    pub download_id: Option<String>,
    pub custom_formats: Vec<CustomFormat>,
    pub custom_format_score: i32,
    pub indexer_flags: i32,
    pub release_type: ReleaseType,
    pub rejections: Vec<ImportRejection>,
}

fn relative(root: &str, path: &str) -> String {
    get_relative_path(root, path).unwrap_or_else(|_| path.to_string())
}

/// `SceneSource(series, folder)`.
fn scene_source(series: &Series, folder: &str) -> bool {
    !(path_equals(&series.path, folder) || is_parent_path(&series.path, folder))
}

/// The tracked download's item, with a local output path.
async fn tracked_item(env: &ImportEnv, t: &TrackedDownload) -> DownloadClientItem {
    match &t.import_item {
        Some(i) => i.clone(),
        None => local_item(&env.ctx, &t.download_item).await,
    }
}

fn find_tracked(env: &ImportEnv, download_id: Option<&str>) -> Option<TrackedDownload> {
    download_id
        .filter(|d| !d.trim().is_empty())
        .and_then(|d| tracked::store(&env.ctx).find(d))
}

async fn get_series(env: &ImportEnv, title: &str) -> Option<Series> {
    match env.parsing.get_series(title).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Unable to find series from title: {e}");
            None
        }
    }
}

/// `MapItem(ImportDecision, rootFolder, downloadId, folderName)`.
async fn map_decision(
    env: &ImportEnv,
    decision: &ImportDecision,
    root_folder: &str,
    download_id: Option<&str>,
    folder_name: Option<&str>,
) -> ManualImportItem {
    let local = decision.local_episode.clone().unwrap_or_default();
    let mut item = ManualImportItem {
        path: local.path.clone(),
        folder_name: folder_name.map(str::to_string),
        relative_path: relative(root_folder, &local.path),
        name: Some(get_file_name_without_extension(&local.path).to_string()),
        download_id: download_id.map(str::to_string),
        ..Default::default()
    };
    if !local.episodes.is_empty() {
        if let Some(season) = local.season_number() {
            item.season_number = Some(season);
            item.episodes = local.episodes.clone();
        }
    }
    item.release_group = local.release_group.clone();
    item.quality = Some(local.quality);
    item.languages = Some(local.languages.clone());
    item.size = env.file_size(&local.path).await;
    item.rejections = decision.rejections.clone();
    item.indexer_flags = local.indexer_flags.bits();
    item.release_type = local.release_type;
    if let Some(series) = &local.series {
        item.custom_formats = env.local_custom_formats(&local);
        item.custom_format_score = env.score(series, &item.custom_formats);
        item.series = Some(series.clone());
    }
    item
}

/// `MapItem(EpisodeFile, series, folderName, episodes)`.
async fn map_file(
    env: &ImportEnv,
    file: &EpisodeFile,
    series: &Series,
    folder_name: &str,
    episodes: &[Episode],
) -> ManualImportItem {
    let path = crate::disk::path_ext::combine(&series.path, &file.relative_path);
    let custom_formats = env.file_custom_formats(file, series);
    ManualImportItem {
        size: env.file_size(&path).await,
        path,
        folder_name: Some(folder_name.to_string()),
        relative_path: file.relative_path.clone(),
        // Upstream reads the unpersisted `EpisodeFile.Path` here.
        name: None,
        series: Some(series.clone()),
        season_number: Some(file.season_number),
        episodes: episodes
            .iter()
            .filter(|e| e.episode_file_id == file.id)
            .cloned()
            .collect(),
        release_group: file.release_group.clone(),
        quality: Some(file.quality),
        languages: Some(file.languages.clone()),
        indexer_flags: file.indexer_flags.bits(),
        release_type: file.release_type,
        rejections: Vec::new(),
        episode_file_id: Some(file.id),
        custom_format_score: env.score(series, &custom_formats),
        custom_formats,
        download_id: None,
    }
}

/// `GetMediaFiles(seriesId, seasonNumber)`.
pub async fn media_files_for_series(
    env: &ImportEnv,
    series_id: SeriesId,
    season_number: Option<i32>,
) -> ImportResultT<Vec<ManualImportItem>> {
    let series = SeriesService::new(&env.ctx).get(series_id).await?;
    let folder_name =
        crate::disk::path_ext::get_file_name(series.path.trim_end_matches('/')).to_string();
    let all_files = EpisodeFileService::new(&env.ctx)
        .by_series(series_id)
        .await?;
    let series_files: Vec<EpisodeFile> = match season_number {
        Some(season) => all_files
            .iter()
            .filter(|f| f.season_number == season)
            .cloned()
            .collect(),
        None => all_files.clone(),
    };
    let episodes = EpisodeService::new(&env.ctx).by_series(series_id).await?;

    let mut items = Vec::new();
    for file in &series_files {
        items.push(map_file(env, file, &series, &folder_name, &episodes).await);
    }

    if season_number.is_none() && env.folder_exists(&series.path).await {
        let path = series.path.clone();
        let media_files = env
            .disk(move |d| Ok(filter_paths(&path, get_video_files(d, &path, true)?, true)))
            .await?;
        for file in filter_existing_files(media_files, &series_files, &series) {
            items.push(ManualImportItem {
                path: file.clone(),
                folder_name: Some(folder_name.clone()),
                relative_path: relative(&series.path, &file),
                name: Some(get_file_name_without_extension(&file).to_string()),
                series: Some(series.clone()),
                season_number: None,
                episodes: Vec::new(),
                release_group: Some(String::new()),
                quality: Some(QualityModel::new(Quality::UNKNOWN, Revision::default())),
                languages: Some(vec![Language::UNKNOWN]),
                size: env.file_size(&file).await,
                ..Default::default()
            });
        }
    }
    Ok(items)
}

/// `GetMediaFiles(path, downloadId, seriesId, filterExistingFiles)`.
pub async fn media_files(
    env: &ImportEnv,
    path: Option<&str>,
    download_id: Option<&str>,
    series_id: Option<SeriesId>,
    filter_existing_files: bool,
) -> ImportResultT<Vec<ManualImportItem>> {
    let mut path = path.unwrap_or_default().to_string();
    let download_id = download_id.filter(|d| !d.trim().is_empty());
    if let Some(id) = download_id {
        let Some(t) = tracked::store(&env.ctx).find(id) else {
            return Ok(Vec::new());
        };
        path = match output_path(&t) {
            Some(p) => p,
            None => local_item(&env.ctx, &t.download_item)
                .await
                .output_path
                .unwrap_or_default(),
        };
    }

    if path.trim().is_empty() {
        return Ok(Vec::new());
    }

    if !env.folder_exists(&path).await {
        if !env.file_exists(&path).await {
            return Ok(Vec::new());
        }
        let root = get_directory_name(&path).unwrap_or_default();
        return Ok(vec![
            process_file(env, &root, &root, &path, download_id, None).await,
        ]);
    }
    Ok(process_folder(
        env,
        &path,
        &path,
        download_id,
        series_id,
        filter_existing_files,
    )
    .await)
}

async fn process_folder(
    env: &ImportEnv,
    root_folder: &str,
    base_folder: &str,
    download_id: Option<&str>,
    series_id: Option<SeriesId>,
    filter_existing: bool,
) -> Vec<ManualImportItem> {
    let dir_name =
        crate::disk::path_ext::get_file_name(base_folder.trim_end_matches('/')).to_string();
    let mut series = match series_id {
        Some(id) => SeriesService::new(&env.ctx).find(id).await.ok().flatten(),
        None => get_series(env, &dir_name).await,
    };

    let mut item: Option<DownloadClientItem> = None;
    if let Some(t) = find_tracked(env, download_id) {
        item = Some(tracked_item(env, &t).await);
        if series.is_none() {
            series = t.remote_episode.and_then(|r| r.series);
        }
    }

    let Some(series) = series else {
        // Filter paths based on the rootFolder, so files in subfolders that should be ignored are ignored.
        let root = root_folder.to_string();
        let base = base_folder.to_string();
        let listing = env
            .disk(move |d| {
                let files = filter_paths(&root, get_video_files(d, &base, false)?, true);
                let dirs = filter_paths(&root, d.get_directories(&base)?, true);
                Ok((files, dirs))
            })
            .await;
        let (files, subfolders) = match listing {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("Unable to list {base_folder}: {e}");
                return Vec::new();
            }
        };
        if files.len() > 100 {
            tracing::warn!("Unable to determine series from folder name and found more than 100 files. Skipping parsing");
            return process_download_directory(env, root_folder, &files).await;
        }
        let mut items = Vec::new();
        for file in &files {
            items.push(process_file(env, root_folder, base_folder, file, download_id, None).await);
        }
        for sub in &subfolders {
            items.extend(
                Box::pin(process_folder(
                    env,
                    root_folder,
                    sub,
                    download_id,
                    None,
                    filter_existing,
                ))
                .await,
            );
        }
        return items;
    };

    let folder_info = parse_title(&dir_name);
    let root = root_folder.to_string();
    let base = base_folder.to_string();
    let series_files = env
        .disk(move |d| Ok(filter_paths(&root, get_video_files(d, &base, true)?, true)))
        .await
        .unwrap_or_default();
    let decisions = get_import_decisions(
        env,
        &series_files,
        &series,
        DecisionRequest {
            download_client_item: item.as_ref(),
            folder_info,
            scene_source: scene_source(&series, base_folder),
            filter_existing_files: filter_existing,
        },
    )
    .await;
    let mut items = Vec::with_capacity(decisions.len());
    for d in &decisions {
        items.push(map_decision(env, d, root_folder, download_id, Some(&dir_name)).await);
    }
    items
}

async fn find_by_title(env: &ImportEnv, title: &str) -> Option<Series> {
    let rows = sonarr_db::repositories::media::SeriesRepository::new(env.ctx.main_db().pool())
        .find_by_clean_title(&clean_series_title(title))
        .await
        .ok()?;
    match rows.as_slice() {
        [one] => Some(crate::services::episodes::mapping::series_from_row(one)),
        _ => None,
    }
}

async fn process_file(
    env: &ImportEnv,
    root_folder: &str,
    base_folder: &str,
    file: &str,
    download_id: Option<&str>,
    series: Option<Series>,
) -> ManualImportItem {
    let tracked = find_tracked(env, download_id);
    let relative_file = relative(base_folder, file);
    let mut series = series;
    if series.is_none() {
        series = get_series(env, &relative_file).await;
    }
    if series.is_none() {
        series = tracked
            .as_ref()
            .and_then(|t| t.remote_episode.as_ref())
            .and_then(|r| r.series.clone());
    }
    if series.is_none() {
        if let Some(info) = parse_path(&relative_file) {
            series = find_by_title(env, &info.series_title).await;
        }
    }

    let Some(series) = series else {
        let local = LocalEpisode {
            path: file.to_string(),
            release_group: parse_release_group(file),
            quality: parse_quality(file),
            languages: parse_languages(file),
            size: env.file_size(file).await,
            ..Default::default()
        };
        let decision = ImportDecision::rejected(
            Some(local),
            ImportRejection::new(R::UnknownSeries, "Unknown Series"),
        );
        return map_decision(env, &decision, root_folder, download_id, None).await;
    };

    let item = match &tracked {
        Some(t) => Some(tracked_item(env, t).await),
        None => None,
    };
    let decisions = get_import_decisions(
        env,
        &[file.to_string()],
        &series,
        DecisionRequest {
            download_client_item: item.as_ref(),
            folder_info: None,
            scene_source: scene_source(&series, base_folder),
            filter_existing_files: true,
        },
    )
    .await;
    if let Some(first) = decisions.first() {
        return map_decision(env, first, root_folder, download_id, None).await;
    }

    ManualImportItem {
        download_id: download_id.map(str::to_string),
        path: file.to_string(),
        relative_path: relative(root_folder, file),
        name: Some(get_file_name_without_extension(file).to_string()),
        size: env.file_size(file).await,
        ..Default::default()
    }
}

async fn process_download_directory(
    env: &ImportEnv,
    root_folder: &str,
    files: &[String],
) -> Vec<ManualImportItem> {
    let mut items = Vec::new();
    for file in files {
        let local = LocalEpisode {
            path: file.clone(),
            quality: QualityModel::new(Quality::UNKNOWN, Revision::default()),
            languages: vec![Language::UNKNOWN],
            size: env.file_size(file).await,
            ..Default::default()
        };
        let decision = ImportDecision::new(local, Vec::new());
        items.push(map_decision(env, &decision, root_folder, None, None).await);
    }
    items
}

/// The edited values of a reprocessed item.
#[derive(Debug, Clone, Default)]
pub struct ReprocessRequest {
    pub path: String,
    pub download_id: Option<String>,
    pub series_id: SeriesId,
    pub season_number: Option<i32>,
    pub episode_ids: Vec<EpisodeId>,
    pub release_group: Option<String>,
    pub quality: QualityModel,
    pub languages: Option<Vec<Language>>,
    pub indexer_flags: i32,
    pub release_type: ReleaseType,
}

fn unknown_languages(languages: Option<&[Language]>) -> bool {
    match languages {
        None => true,
        Some(l) => {
            l.len() <= 1 && l.first().copied().unwrap_or(Language::UNKNOWN) == Language::UNKNOWN
        }
    }
}

/// `ReprocessItem`.
pub async fn reprocess_item(
    env: &ImportEnv,
    r: &ReprocessRequest,
) -> ImportResultT<ManualImportItem> {
    let root_folder = get_directory_name(&r.path).unwrap_or_default();
    let series = SeriesService::new(&env.ctx).find(r.series_id).await?;
    let mut language_parse = parse_languages(&r.path);
    if language_parse.len() <= 1
        && language_parse.first().copied().unwrap_or(Language::UNKNOWN) == Language::UNKNOWN
    {
        if let Some(s) = &series {
            language_parse = vec![s.original_language];
            tracing::debug!("Language couldn't be parsed from release, falling back to series original language: {}", s.original_language);
        }
    }
    let download_id = r.download_id.as_deref().filter(|d| !d.trim().is_empty());
    let tracked = find_tracked(env, download_id);
    let item = match &tracked {
        Some(t) => Some(tracked_item(env, t).await),
        None => None,
    };

    let Some(series) = series else {
        return Ok(process_file(env, &root_folder, &root_folder, &r.path, download_id, None).await);
    };

    let release_group = r
        .release_group
        .clone()
        .filter(|g| !g.trim().is_empty())
        .or_else(|| parse_release_group(&r.path));
    let quality = if r.quality.quality == Quality::UNKNOWN {
        parse_quality(&r.path)
    } else {
        r.quality
    };

    if !r.episode_ids.is_empty() {
        let episodes = EpisodeService::new(&env.ctx)
            .get_many(&r.episode_ids)
            .await?;
        let languages = if unknown_languages(r.languages.as_deref()) {
            language_parse
        } else {
            r.languages.clone().unwrap_or_default()
        };
        let mut local = LocalEpisode {
            series: Some(series.clone()),
            episodes: episodes.clone(),
            file_episode_info: parse_path(&r.path),
            download_client_episode_info: item.as_ref().and_then(|i| parse_title(&i.title)),
            download_item: item.as_ref().map(local_download_item),
            path: r.path.clone(),
            scene_source: scene_source(&series, &root_folder),
            existing_file: is_parent_path(&series.path, &r.path),
            size: env.file_size(&r.path).await,
            release_group: release_group.clone(),
            languages: languages.clone(),
            quality,
            indexer_flags: IndexerFlags(r.indexer_flags),
            release_type: r.release_type,
            ..Default::default()
        };
        local.custom_formats = env.local_custom_formats(&local);
        local.custom_format_score = env.score(&series, &local.custom_formats);

        // Augment episode file so imported files have all additional information an automatic import would
        let _ = augment(env, &mut local, item.as_ref()).await;

        // Reapply the user-chosen values.
        local.series = Some(series.clone());
        local.episodes = episodes;
        local.release_group = release_group;
        local.quality = quality;
        local.languages = languages;
        local.indexer_flags = IndexerFlags(r.indexer_flags);
        local.release_type = r.release_type;

        let decision = get_decision(env, local, item.as_ref()).await;
        return Ok(map_decision(env, &decision, &root_folder, download_id, None).await);
    }

    // This case will happen if the user selected a season, but didn't select the episodes in the season then changed the language or quality.
    // Instead of overriding their season selection let it persist and reject it with an appropriate error.
    if r.season_number.is_some() {
        let languages = if unknown_languages(r.languages.as_deref()) {
            parse_languages(&r.path)
        } else {
            r.languages.clone().unwrap_or_default()
        };
        let local = LocalEpisode {
            series: Some(series.clone()),
            episodes: Vec::new(),
            file_episode_info: parse_path(&r.path),
            download_client_episode_info: item.as_ref().and_then(|i| parse_title(&i.title)),
            download_item: item.as_ref().map(local_download_item),
            path: r.path.clone(),
            scene_source: scene_source(&series, &root_folder),
            existing_file: is_parent_path(&series.path, &r.path),
            size: env.file_size(&r.path).await,
            release_group,
            languages,
            quality,
            indexer_flags: IndexerFlags(r.indexer_flags),
            release_type: r.release_type,
            ..Default::default()
        };
        let decision = ImportDecision::rejected(
            Some(local),
            ImportRejection::new(R::NoEpisodes, "Episodes not selected"),
        );
        return Ok(map_decision(env, &decision, &root_folder, download_id, None).await);
    }

    Ok(process_file(
        env,
        &root_folder,
        &root_folder,
        &r.path,
        download_id,
        Some(series),
    )
    .await)
}

/// `ManualImportController.AddQualityWeight`: the default definition's
/// weight plus `real * 10 + version`.
pub fn quality_weight(q: &QualityModel) -> i32 {
    sonarr_parser::quality::default_weight(q.quality) + q.revision.real * 10 + q.revision.version
}

// ---- API JSON values of the command ----------------------------------------

/// A `QualityModel` resource (`{"quality":{"id":..},"revision":{..}}`).
pub fn quality_from_json(value: Option<&Value>) -> QualityModel {
    let Some(v) = value else {
        return QualityModel::new(Quality::UNKNOWN, Revision::default());
    };
    let quality = v
        .get("quality")
        .and_then(|q| q.get("id").or(Some(q)))
        .and_then(Value::as_i64)
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Quality::find_by_id)
        .unwrap_or(Quality::UNKNOWN);
    let rev = v.get("revision");
    let int = |key: &str, default: i32| {
        rev.and_then(|r| r.get(key))
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or(default)
    };
    let is_repack = rev
        .and_then(|r| r.get("isRepack"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    QualityModel::new(
        quality,
        Revision::new(int("version", 1), int("real", 0), is_repack),
    )
}

/// A list of `Language` resources (`[{"id":1,"name":"English"}]`).
pub fn languages_from_json(value: Option<&Value>) -> Vec<Language> {
    value
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|l| l.get("id").or(Some(l)).and_then(Value::as_i64))
                .filter_map(|id| i32::try_from(id).ok().and_then(Language::find_by_id))
                .collect()
        })
        .unwrap_or_default()
}

/// A `ReleaseType` (camelCase name or integer).
pub fn release_type_from_json(value: Option<&Value>) -> ReleaseType {
    match value {
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .and_then(ReleaseType::from_i32)
            .unwrap_or_default(),
        Some(Value::String(s)) => serde_json::from_value(Value::String(s.clone()))
            .ok()
            .or_else(|| s.parse::<i32>().ok().and_then(ReleaseType::from_i32))
            .unwrap_or_default(),
        _ => ReleaseType::Unknown,
    }
}

// ---- ManualImportCommand ---------------------------------------------------

struct ManuallyImportedFile {
    tracked: TrackedDownload,
    result: ImportResult,
}

/// `Execute(ManualImportCommand)`.
pub async fn manual_import(env: &ImportEnv, command: &CommandModel) -> Result<(), CommandError> {
    let body: ManualImport = command.body.typed()?;
    let files = body.files.unwrap_or_default();
    tracing::trace!(
        "Manually importing {} files using mode {}",
        files.len(),
        body.import_mode.as_str()
    );

    let mut imported: Vec<ImportResult> = Vec::new();
    let mut tracked_imports: Vec<ManuallyImportedFile> = Vec::new();
    // Index in `imported` of every tracked import.
    let mut tracked_indices: Vec<usize> = Vec::new();

    for file in &files {
        match import_file(env, file, body.import_mode).await {
            Ok((result, Some(t))) => {
                tracked_indices.push(imported.len());
                imported.push(result.clone());
                tracked_imports.push(ManuallyImportedFile { tracked: t, result });
            }
            Ok((result, None)) => imported.push(result),
            Err(e) => {
                tracing::warn!(
                    "Unable to import {}: {e}",
                    file.path.as_deref().unwrap_or_default()
                );
                return Err(e.into());
            }
        }
    }

    untracked_download_completed(env, &imported, &tracked_indices);

    // Group the tracked imports by download.
    let mut groups: Vec<Vec<ManuallyImportedFile>> = Vec::new();
    for f in tracked_imports {
        match groups
            .iter_mut()
            .find(|g| g[0].tracked.download_item.download_id == f.tracked.download_item.download_id)
        {
            Some(g) => g.push(f),
            None => groups.push(vec![f]),
        }
    }

    let imported_series = imported
        .first()
        .and_then(|r| r.local_episode())
        .and_then(|l| l.series.clone());
    for group in groups {
        let mut t = group[0].tracked.clone();
        let Some(series) = imported_series.clone() else {
            continue;
        };
        let item = tracked_item(env, &t).await;
        if let Some(output) = item.output_path.clone().filter(|p| !p.trim().is_empty()) {
            if env.folder_exists(&output).await
                && should_delete_folder(env, &output, &series).await
                && t.download_item.can_move_files
            {
                let path = output.clone();
                if let Err(e) = env.disk(move |d| d.delete_folder(&path, true)).await {
                    tracing::debug!("Unable to delete folder after importing: {e}");
                }
            }
        }

        let results: Vec<&ImportResult> = group
            .iter()
            .map(|g| &g.result)
            .filter(|r| r.result() == ImportResultType::Imported)
            .collect();
        let imported_episodes: usize = results
            .iter()
            .filter_map(|r| r.local_episode())
            .map(|l| l.episodes.len())
            .sum();
        let expected = t
            .remote_episode
            .as_ref()
            .map_or(1, |r| r.episodes.len())
            .max(1);
        if imported_episodes >= expected {
            let files: Vec<EpisodeFile> = results
                .iter()
                .filter_map(|r| r.episode_file.clone())
                .collect();
            let release = results
                .first()
                .and_then(|r| r.local_episode())
                .and_then(|l| l.release.clone());
            t.state = TrackedDownloadState::Imported;
            download_completed(env, &mut t, Some(series.id), &files, release.as_ref()).await;
            tracked::store(&env.ctx).set(t);
        }
    }

    if imported
        .iter()
        .any(|r| r.result() == ImportResultType::Imported)
    {
        let _ = tracked::publish_trackable(&env.ctx).await;
    }
    Ok(())
}

async fn import_file(
    env: &ImportEnv,
    file: &ManualImportFile,
    import_mode: ImportMode,
) -> ImportResultT<(ImportResult, Option<TrackedDownload>)> {
    let path = file
        .path
        .clone()
        .ok_or_else(|| ImportError::BadRequest("A file path is required".into()))?;
    let series = SeriesService::new(&env.ctx).get(file.series_id).await?;
    let episode_ids = file.episode_ids.clone().unwrap_or_default();
    let episodes = EpisodeService::new(&env.ctx).get_many(&episode_ids).await?;
    let file_episode_info = parse_path(&path).unwrap_or_default();
    let existing_file = is_parent_path(&series.path, &path);

    let quality = quality_from_json(file.quality.as_ref());
    let languages = languages_from_json(file.languages.as_ref());
    let release_type = release_type_from_json(file.release_type.as_ref());

    let mut local = LocalEpisode {
        existing_file,
        episodes: episodes.clone(),
        file_episode_info: Some(file_episode_info),
        path: path.clone(),
        release_group: file.release_group.clone(),
        quality,
        languages: languages.clone(),
        indexer_flags: IndexerFlags(file.indexer_flags),
        release_type,
        series: Some(series.clone()),
        size: 0,
        ..Default::default()
    };

    let tracked = find_tracked(env, file.download_id.as_deref());
    let item = match &tracked {
        Some(t) => {
            local.download_client_episode_info = t
                .remote_episode
                .as_ref()
                .map(|r| r.parsed_episode_info.clone());
            let item = tracked_item(env, t).await;
            local.download_item = Some(local_download_item(&item));
            Some(item)
        }
        None => None,
    };

    if let Some(folder) = file.folder_name.as_deref().filter(|f| !f.trim().is_empty()) {
        local.folder_episode_info = parse_title(folder);
        local.scene_source = !existing_file;
    }

    // Augment episode file so imported files have all additional information an automatic import would
    let _ = augment(env, &mut local, item.as_ref()).await;

    // Apply the user-chosen values.
    local.series = Some(series.clone());
    local.episodes = episodes;
    local.release_group = file.release_group.clone();
    local.quality = quality;
    local.languages = languages;
    local.indexer_flags = IndexerFlags(file.indexer_flags);
    local.release_type = release_type;
    local.custom_formats = env.local_custom_formats(&local);
    local.custom_format_score = env.score(&series, &local.custom_formats);

    let decision = ImportDecision::new(local, Vec::new());
    match tracked {
        None => {
            let result = import(env, vec![decision], !existing_file, None, import_mode)
                .await
                .into_iter()
                .next()
                .ok_or_else(|| ImportError::Other("No import result".into()))?;
            Ok((result, None))
        }
        Some(t) => {
            let result = import(env, vec![decision], true, item.as_ref(), import_mode)
                .await
                .into_iter()
                .next()
                .ok_or_else(|| ImportError::Other("No import result".into()))?;
            Ok((result, Some(t)))
        }
    }
}

/// Upstream `ManualImportService`'s `UntrackedDownloadCompletedEvent`: the
/// imported files that are not part of a tracked download, per series and
/// season, notify `OnImportComplete` (with upstream's selection: an import
/// counts as untracked when no *other* import is tracked).
fn untracked_download_completed(
    env: &ImportEnv,
    imported: &[ImportResult],
    tracked_indices: &[usize],
) {
    let untracked: Vec<&ImportResult> = imported
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            r.result() == ImportResultType::Imported
                && r.episode_file.is_some()
                && tracked_indices.iter().all(|t| t == i)
        })
        .map(|(_, r)| r)
        .collect();
    let mut groups: Vec<((SeriesId, i32), Vec<&ImportResult>)> = Vec::new();
    for r in untracked {
        let Some(file) = r.episode_file.as_ref() else {
            continue;
        };
        let key = (file.series_id, file.season_number);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    for (_, group) in groups {
        let locals: Vec<&LocalEpisode> = group.iter().filter_map(|r| r.local_episode()).collect();
        let Some(first) = locals.first() else {
            continue;
        };
        let Some(series) = first.series.clone() else {
            continue;
        };
        let Some(parsed) = first
            .folder_episode_info
            .clone()
            .or_else(|| first.file_episode_info.clone())
        else {
            continue;
        };
        let paths: Vec<String> = locals.iter().map(|l| l.path.clone()).collect();
        let input = crate::services::maintenance::notifications::ImportCompleteInput {
            series,
            episodes: locals.iter().flat_map(|l| l.episodes.clone()).collect(),
            episode_files: group
                .iter()
                .filter_map(|r| r.episode_file.clone())
                .collect(),
            source_title: Some(parsed.release_title.clone()),
            parsed_episode_info: parsed,
            download_client: None,
            download_id: None,
            release: None,
            source_path: crate::disk::path_ext::get_longest_common_path(&paths),
        };
        let dispatcher =
            crate::services::maintenance::notifications::NotificationDispatcher::new(&env.ctx);
        crate::services::maintenance::notifications::dispatch_in_background(&env.ctx, async move {
            dispatcher.on_import_complete(&input).await;
        });
    }
}
