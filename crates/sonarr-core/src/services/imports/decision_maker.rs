//! Upstream `MediaFiles/EpisodeImport/ImportDecisionMaker.cs`: parses each
//! file, augments it and evaluates the import specifications.

use sonarr_download::DownloadClientItem;
use sonarr_parser::title::{parse_path, parse_title};

use super::aggregation::augment;
use super::env::ImportEnv;
use super::specifications::evaluate;
use super::types::{ImportDecision, ImportRejection, ImportRejectionReason as R};
use crate::disk::path_ext::{combine, is_parent_path, path_equals};
use crate::media_files::detect_sample::{is_sample_with_runtime, DetectSampleResult};
use crate::models::{LocalDownloadItem, LocalEpisode, ParsedEpisodeInfo, ReleaseType, Series};
use crate::services::activity::tracked;
use crate::services::episodes::EpisodeFileService;

/// The model's copy of a download client item.
pub fn local_download_item(item: &DownloadClientItem) -> LocalDownloadItem {
    LocalDownloadItem {
        download_id: item.download_id.clone(),
        title: item.title.clone(),
        category: item.category.clone(),
        output_path: item.output_path.clone(),
        download_client_name: item.client_info.name.clone(),
        download_client_type: item.client_info.type_name.clone(),
        can_move_files: item.can_move_files,
        can_be_removed: item.can_be_removed,
    }
}

/// Upstream `MediaFileService.FilterExistingFiles(files, seriesFiles,
/// series)`: drops files the series already has rows for.
pub fn filter_existing_files(
    files: Vec<String>,
    series_files: &[crate::models::EpisodeFile],
    series: &Series,
) -> Vec<String> {
    let existing: Vec<String> = series_files
        .iter()
        .map(|f| combine(&series.path, &f.relative_path))
        .collect();
    if existing.is_empty() {
        return files;
    }
    let mut out: Vec<String> = Vec::new();
    for f in files {
        if !existing.iter().any(|e| path_equals(e, &f)) && !out.iter().any(|o| path_equals(o, &f))
        {
            out.push(f);
        }
    }
    out
}

/// Inputs of [`get_import_decisions`].
#[derive(Debug, Clone, Default)]
pub struct DecisionRequest<'a> {
    pub download_client_item: Option<&'a DownloadClientItem>,
    pub folder_info: Option<ParsedEpisodeInfo>,
    pub scene_source: bool,
    pub filter_existing_files: bool,
}

async fn non_sample_video_file_count(
    env: &ImportEnv,
    files: &[String],
    series: &Series,
    download_client_info: Option<&ParsedEpisodeInfo>,
    folder_info: Option<&ParsedEpisodeInfo>,
) -> usize {
    let is_possible_special = download_client_info.is_some_and(|i| i.is_possible_special_episode())
        || folder_info.is_some_and(|i| i.is_possible_special_episode());
    let mut count = 0;
    for file in files {
        let runtime = env
            .media_info
            .media_info(file)
            .await
            .map(|m| m.run_time);
        if is_sample_with_runtime(series, file, is_possible_special, || runtime)
            != DetectSampleResult::Sample
        {
            count += 1;
        }
    }
    count
}

/// Upstream `GetImportDecisions(videoFiles, series, downloadClientItem,
/// folderInfo, sceneSource, filterExistingFiles)`.
pub async fn get_import_decisions(
    env: &ImportEnv,
    video_files: &[String],
    series: &Series,
    request: DecisionRequest<'_>,
) -> Vec<ImportDecision> {
    let new_files = if request.filter_existing_files {
        match EpisodeFileService::new(&env.ctx).by_series(series.id).await {
            Ok(files) => filter_existing_files(video_files.to_vec(), &files, series),
            Err(e) => {
                tracing::warn!("Unable to load existing files of {series}: {e}");
                video_files.to_vec()
            }
        }
    } else {
        video_files.to_vec()
    };

    tracing::debug!("Analyzing {}/{} files.", new_files.len(), video_files.len());

    let item = request.download_client_item;
    let download_client_info = item.and_then(|i| parse_title(&i.title));

    // If not importing from a scene source (series folder for example), then assume all files are not samples
    // to avoid using media info on every file needlessly (especially if Analyse Media Files is disabled).
    let non_sample_count = if request.scene_source {
        non_sample_video_file_count(
            env,
            &new_files,
            series,
            download_client_info.as_ref(),
            request.folder_info.as_ref(),
        )
        .await
    } else {
        video_files.len()
    };

    let mut decisions = Vec::with_capacity(new_files.len());
    for file in new_files {
        let local = LocalEpisode {
            series: Some(series.clone()),
            download_client_episode_info: download_client_info.clone(),
            download_item: item.map(local_download_item),
            folder_episode_info: request.folder_info.clone(),
            existing_file: is_parent_path(&series.path, &file),
            path: file,
            scene_source: request.scene_source,
            other_video_files: non_sample_count > 1,
            ..Default::default()
        };
        decisions.push(decide_file(env, local, item).await);
    }
    decisions
}

/// Upstream `GetDecision(localEpisode, downloadClientItem)`: evaluates the
/// specifications for an already augmented file.
pub async fn get_decision(
    env: &ImportEnv,
    local: LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> ImportDecision {
    let rejections = evaluate(env, &local, item).await;
    ImportDecision::new(local, rejections)
}

fn is_partial_season(local: &LocalEpisode) -> bool {
    [
        &local.download_client_episode_info,
        &local.folder_episode_info,
        &local.file_episode_info,
    ]
    .iter()
    .any(|i| i.as_ref().is_some_and(|i| i.is_partial_season))
}

fn is_season_extra(local: &LocalEpisode) -> bool {
    [
        &local.download_client_episode_info,
        &local.folder_episode_info,
        &local.file_episode_info,
    ]
    .iter()
    .any(|i| i.as_ref().is_some_and(|i| i.is_season_extra))
}

/// Upstream private `GetDecision(localEpisode, downloadClientItem,
/// otherFiles)`.
async fn decide_file(
    env: &ImportEnv,
    mut local: LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> ImportDecision {
    local.file_episode_info = parse_path(&local.path);
    local.size = env.file_size(&local.path).await;
    local.release_type = local
        .download_client_episode_info
        .as_ref()
        .or(local.folder_episode_info.as_ref())
        .or(local.file_episode_info.as_ref())
        .map(|i| i.release_type())
        .unwrap_or(ReleaseType::Unknown);

    if augment(env, &mut local, item).await.is_err() {
        let decision = ImportDecision::rejected(
            Some(local),
            ImportRejection::new(R::UnableToParse, "Unable to parse file"),
        );
        log_decision(&decision);
        return decision;
    }

    let decision = if local.episodes.is_empty() {
        let rejection = if is_partial_season(&local) {
            ImportRejection::new(R::PartialSeason, "Partial season packs are not supported")
        } else if is_season_extra(&local) {
            ImportRejection::new(R::SeasonExtra, "Extras are not supported")
        } else {
            ImportRejection::new(R::InvalidSeasonOrEpisode, "Invalid season or episode")
        };
        ImportDecision::rejected(Some(local), rejection)
    } else {
        if let Some(download_id) = item
            .map(|i| i.download_id.as_str())
            .filter(|d| !d.trim().is_empty())
        {
            if let Some(release) = tracked::store(&env.ctx)
                .find(download_id)
                .and_then(|t| t.remote_episode)
                .map(|r| r.release)
            {
                local.indexer_flags = release.indexer_flags;
            }
        }
        local.custom_formats = env.local_custom_formats(&local);
        local.custom_format_score = local
            .series
            .as_ref()
            .map(|s| env.score(s, &local.custom_formats))
            .unwrap_or(0);
        get_decision(env, local, item).await
    };
    log_decision(&decision);
    decision
}

fn log_decision(decision: &ImportDecision) {
    if decision.rejections.is_empty() {
        tracing::debug!("File accepted");
    } else {
        tracing::debug!(
            "File rejected for the following reasons: {}",
            decision
                .rejections
                .iter()
                .map(|r| r.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}
