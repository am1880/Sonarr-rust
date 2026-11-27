//! Upstream `MediaFiles/DownloadedEpisodesImportService.cs` and
//! `DownloadedEpisodesCommandService.cs` (`DownloadedEpisodesScanCommand`).
//!
//! Data safety: an imported download folder is only deleted after a move
//! import when every video file left in it is a confirmed sample and no
//! RAR file over 10 MB remains (upstream `ShouldDeleteFolder`); folders
//! that are a series folder are never processed.

use sonarr_download::DownloadClientItem;
use sonarr_parser::title::parse_title;

use super::decision_maker::{get_import_decisions, DecisionRequest};
use super::env::ImportEnv;
use super::import_approved::import;
use super::types::{ImportDecision, ImportRejection, ImportRejectionReason as R, ImportResult};
use crate::disk::path_ext::{get_extension, get_file_name, get_file_name_without_extension};
use crate::media_files::detect_sample::{is_sample_with_runtime, DetectSampleResult};
use crate::media_files::disk_scan::{filter_paths, get_video_files};
use crate::media_files::extensions::{
    is_archive_extension, is_dangerous_extension, is_executable_extension, is_video_extension,
};
use crate::models::{LocalEpisode, Series};
use crate::services::commands::types::ImportMode;

fn rejection_result(reason: R, message: &str) -> ImportResult {
    ImportResult::error(
        ImportDecision::rejected(None, ImportRejection::new(reason, message)),
        message,
    )
}

fn file_result(path: &str, reason: R, message: &str) -> ImportResult {
    let local = LocalEpisode {
        path: path.to_string(),
        ..Default::default()
    };
    ImportResult::error(
        ImportDecision::rejected(Some(local), ImportRejection::new(reason, message)),
        message,
    )
}

fn unknown_series_result(message: &str, video_file: Option<&str>) -> ImportResult {
    let local = video_file.map(|p| LocalEpisode {
        path: p.to_string(),
        ..Default::default()
    });
    ImportResult::error(
        ImportDecision::rejected(
            local,
            ImportRejection::new(R::UnknownSeries, "Unknown Series"),
        ),
        message,
    )
}

fn file_is_locked_result(path: &str) -> ImportResult {
    tracing::debug!("[{path}] is currently locked by another process, skipping");
    file_result(path, R::FileLocked, "Locked file, try again later")
}

async fn get_series(env: &ImportEnv, title: &str) -> Option<Series> {
    match env.parsing.get_series(title).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Unable to find series from title {title}: {e}");
            None
        }
    }
}

/// `ProcessPath(path, importMode, series, downloadClientItem)`.
pub async fn process_path(
    env: &ImportEnv,
    path: &str,
    import_mode: ImportMode,
    series: Option<&Series>,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportResult> {
    tracing::debug!("Processing path: {path}");
    if env.folder_exists(path).await {
        return match series {
            Some(s) => process_folder(env, path, import_mode, s, item).await,
            None => process_folder_unknown(env, path, import_mode, item).await,
        };
    }
    if env.file_exists(path).await {
        return match series {
            Some(s) => process_file(env, path, import_mode, s, item).await,
            None => process_file_unknown(env, path, import_mode, item).await,
        };
    }
    tracing::error!("Import failed, path does not exist or is not accessible by Sonarr: {path}. Ensure the path exists and the user running Sonarr has the correct permissions to access this file/folder");
    Vec::new()
}

/// Upstream `ShouldDeleteFolder`.
pub async fn should_delete_folder(env: &ImportEnv, folder: &str, series: &Series) -> bool {
    let path = folder.to_string();
    let listing = env
        .disk(move |d| {
            let videos = get_video_files(d, &path, true)?;
            let rars: Vec<(String, u64)> = d
                .get_files(&path, true)?
                .into_iter()
                .filter(|f| get_extension(f).eq_ignore_ascii_case(".rar"))
                .map(|f| {
                    let size = d.get_file_size(&f).unwrap_or(u64::MAX);
                    (f, size)
                })
                .collect();
            Ok((videos, rars))
        })
        .await;
    let (videos, rars) = match listing {
        Ok(v) => v,
        Err(e) => {
            tracing::debug!("Unable to determine whether folder {folder} should be removed: {e}");
            return false;
        }
    };

    for video in &videos {
        let Some(parsed) = parse_title(get_file_name(video)) else {
            tracing::warn!("Unable to parse file on import: [{video}]");
            return false;
        };
        let runtime = env.media_info.media_info(video).await.map(|m| m.run_time);
        if is_sample_with_runtime(series, video, parsed.is_possible_special_episode(), || {
            runtime
        }) != DetectSampleResult::Sample
        {
            tracing::warn!("Non-sample file detected: [{video}]");
            return false;
        }
    }

    if rars.iter().any(|(_, size)| *size > 10 * 1024 * 1024) {
        tracing::warn!("RAR file detected, will require manual cleanup");
        return false;
    }
    true
}

fn cleaned_up_folder_name(folder: &str) -> String {
    folder.replace("_UNPACK_", "").replace("_FAILED_", "")
}

async fn process_folder_unknown(
    env: &ImportEnv,
    folder: &str,
    import_mode: ImportMode,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportResult> {
    let cleaned = cleaned_up_folder_name(get_file_name(folder.trim_end_matches(['/', '\\'])));
    let Some(series) = get_series(env, &cleaned).await else {
        tracing::debug!("Unknown Series {cleaned}");
        return vec![unknown_series_result("Unknown Series", None)];
    };
    process_folder(env, folder, import_mode, &series, item).await
}

async fn process_folder(
    env: &ImportEnv,
    folder: &str,
    mut import_mode: ImportMode,
    series: &Series,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportResult> {
    let mapped_to_series =
        sonarr_db::repositories::media::SeriesRepository::new(env.ctx.main_db().pool())
            .series_path_exists(folder.trim_end_matches(['/', '\\']))
            .await
            .unwrap_or(true);
    if mapped_to_series {
        tracing::warn!("Unable to process folder that is mapped to an existing series");
        return vec![rejection_result(
            R::SeriesFolder,
            "Import path is mapped to a series folder",
        )];
    }

    let folder_name = get_file_name(folder.trim_end_matches(['/', '\\'])).to_string();
    let folder_info = parse_title(&folder_name);
    let path = folder.to_string();
    let video_files = match env
        .disk(move |d| Ok(filter_paths(&path, get_video_files(d, &path, true)?, true)))
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("Unable to list video files in {folder}: {e}");
            return Vec::new();
        }
    };

    if item.is_none() {
        for video in &video_files {
            let v = video.clone();
            if env
                .disk(move |d| Ok(d.is_file_locked(&v)))
                .await
                .unwrap_or(false)
            {
                return vec![file_is_locked_result(video)];
            }
        }
    }

    let decisions = get_import_decisions(
        env,
        &video_files,
        series,
        DecisionRequest {
            download_client_item: item,
            folder_info,
            scene_source: true,
            filter_existing_files: true,
        },
    )
    .await;
    let mut results = import(env, decisions, true, item, import_mode).await;

    if import_mode == ImportMode::Auto {
        import_mode = if item.is_none_or(|i| i.can_move_files) {
            ImportMode::Move
        } else {
            ImportMode::Copy
        };
    }

    let any_imported = results
        .iter()
        .any(|r| r.result() == super::types::ImportResultType::Imported);
    if import_mode == ImportMode::Move
        && any_imported
        && should_delete_folder(env, folder, series).await
    {
        tracing::debug!("Deleting folder after importing valid files");
        let path = folder.to_string();
        if let Err(e) = env.disk(move |d| d.delete_folder(&path, true)).await {
            tracing::debug!("Unable to delete folder after importing: {e}");
        }
    } else if results.is_empty() {
        if let Some(r) = check_empty_result_for_issue(env, folder).await {
            results.push(r);
        }
    }
    results
}

async fn process_file_unknown(
    env: &ImportEnv,
    path: &str,
    import_mode: ImportMode,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportResult> {
    let name = get_file_name(path).to_string();
    let Some(series) = get_series(env, get_file_name_without_extension(&name)).await else {
        tracing::debug!("Unknown Series for file: {name}");
        return vec![unknown_series_result(
            &format!("Unknown Series for file: {name}"),
            Some(path),
        )];
    };
    process_file(env, path, import_mode, &series, item).await
}

async fn process_file(
    env: &ImportEnv,
    path: &str,
    import_mode: ImportMode,
    series: &Series,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportResult> {
    let name = get_file_name(path);
    if get_file_name_without_extension(name).starts_with("._") {
        tracing::debug!("[{path}] starts with '._', skipping");
        return vec![file_result(
            path,
            R::InvalidFilePath,
            "Invalid video file, filename starts with '._'",
        )];
    }

    let extension = get_extension(name);
    if is_dangerous_extension(extension) {
        let message =
            format!("Caution: Found potentially dangerous file with extension: {extension}");
        return vec![file_result(path, R::DangerousFile, &message)];
    }
    if is_executable_extension(extension) {
        let message = format!("Caution: Found executable file with extension: '{extension}'");
        return vec![file_result(path, R::ExecutableFile, &message)];
    }
    if extension.trim().is_empty() || !is_video_extension(extension) {
        tracing::debug!("[{path}] has an unsupported extension: '{extension}'");
        let message = format!("Invalid video file, unsupported extension: '{extension}'");
        return vec![file_result(path, R::UnsupportedExtension, &message)];
    }

    if item.is_none() {
        let p = path.to_string();
        if env
            .disk(move |d| Ok(d.is_file_locked(&p)))
            .await
            .unwrap_or(false)
        {
            return vec![file_is_locked_result(path)];
        }
    }

    let decisions = get_import_decisions(
        env,
        &[path.to_string()],
        series,
        DecisionRequest {
            download_client_item: item,
            folder_info: None,
            scene_source: true,
            filter_existing_files: true,
        },
    )
    .await;
    import(env, decisions, true, item, import_mode).await
}

async fn check_empty_result_for_issue(env: &ImportEnv, folder: &str) -> Option<ImportResult> {
    let path = folder.to_string();
    let files = env.disk(move |d| d.get_files(&path, true)).await.ok()?;
    if files
        .iter()
        .any(|f| is_dangerous_extension(get_extension(f)))
    {
        return Some(rejection_result(
            R::DangerousFile,
            "Caution: Found potentially dangerous file",
        ));
    }
    if files
        .iter()
        .any(|f| is_executable_extension(get_extension(f)))
    {
        return Some(rejection_result(
            R::ExecutableFile,
            "Caution: Found executable file",
        ));
    }
    if files.iter().any(|f| is_archive_extension(get_extension(f))) {
        return Some(rejection_result(
            R::ArchiveFile,
            "Found archive file, might need to be extracted",
        ));
    }
    None
}
