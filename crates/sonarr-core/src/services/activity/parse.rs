//! Release-name parsing with series/episode matching (upstream
//! `ParseController` logic) and the manual-import folder listing.

use std::sync::Arc;

use super::error::ActivityResult;
use super::filesystem::media_files;
use super::lookup::parsing_service;
use crate::app::AppContext;
use crate::models::{ParsedEpisodeInfo, RemoteEpisode};
use crate::parsing::{NoIndexers, RemoteEpisodeAggregator};

/// The result of `GET /parse`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParseOutcome {
    pub parsed: Option<ParsedEpisodeInfo>,
    /// Set when the release could be mapped (the series may still be unknown).
    pub remote_episode: Option<RemoteEpisode>,
}

/// `ParseController.Parse(title, path)`.
pub async fn parse(
    ctx: &AppContext,
    title: &str,
    path: Option<&str>,
) -> ActivityResult<ParseOutcome> {
    let parsed = match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => sonarr_parser::title::parse_path(p),
        None => sonarr_parser::title::parse_title(title),
    };
    let Some(parsed) = parsed else {
        return Ok(ParseOutcome::default());
    };
    let parsing = parsing_service(ctx).await?;
    let mut remote = parsing.map(&parsed, 0, 0, None, None).await?;
    RemoteEpisodeAggregator::new(Arc::new(NoIndexers))
        .augment(&mut remote)
        .await;
    Ok(ParseOutcome {
        parsed: Some(remote.parsed_episode_info.clone()),
        remote_episode: Some(remote),
    })
}

/// A video file of a manual-import folder with its parse result.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualImportCandidate {
    pub path: String,
    pub relative_path: String,
    pub folder_name: String,
    pub name: String,
    pub size: i64,
    pub remote_episode: Option<RemoteEpisode>,
    pub parsed: Option<ParsedEpisodeInfo>,
}

/// A minimal `ManualImportService.GetMediaFiles(folder)`: the video files
/// of the folder, each parsed from its path and matched to a series.
/// Import decisions (rejections) are not evaluated yet.
pub async fn manual_import_candidates(
    ctx: &AppContext,
    folder: &str,
) -> ActivityResult<Vec<ManualImportCandidate>> {
    let files = media_files(folder).await?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let parsing = parsing_service(ctx).await?;
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        let size = tokio::fs::metadata(&f.path)
            .await
            .map(|m| i64::try_from(m.len()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let parsed = sonarr_parser::title::parse_path(&f.path);
        let remote = match &parsed {
            Some(p) => Some(parsing.map(p, 0, 0, None, None).await?),
            None => None,
        };
        let folder_name = std::path::Path::new(&f.path)
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push(ManualImportCandidate {
            path: f.path,
            relative_path: f.relative_path,
            folder_name,
            name: f.name,
            size,
            remote_episode: remote,
            parsed,
        });
    }
    Ok(out)
}
