//! Upstream `MediaFiles/EpisodeImport/Specifications/*`: the checks a file
//! must pass to be imported, with upstream's rejection reasons and
//! messages. Every specification is evaluated; failures become
//! `DecisionError` rejections (upstream `EvaluateSpec`).

use chrono::{DateTime, Duration, Utc};
use sonarr_download::DownloadClientItem;

use super::env::ImportEnv;
use super::types::{ImportRejection, ImportRejectionReason as R};
use crate::decision::ports::EpisodeHistoryEventType;
use crate::decision::quality_comparer::QualityModelComparer;
use crate::decision::types::ProperDownloadTypes;
use crate::disk::path_ext::{get_file_name, get_parent_path};
use crate::ids::EpisodeFileId;
use crate::media_files::detect_sample::{is_local_episode_sample, DetectSampleResult};
use crate::models::{CustomFormat, Episode, LocalEpisode, SeriesType};
use crate::services::activity::history::HistoryService;
use crate::services::episodes::{EpisodeFileService, EpisodeService};

type SpecResult = Result<Option<ImportRejection>, String>;

fn reject(reason: R, message: impl Into<String>) -> SpecResult {
    Ok(Some(ImportRejection::new(reason, message)))
}

fn accept() -> SpecResult {
    Ok(None)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `FormatEpisode`: `1x01, 1x02`.
fn format_episodes(episodes: &[&Episode]) -> String {
    episodes
        .iter()
        .map(|e| format!("{}x{:02}", e.season_number, e.episode_number))
        .collect::<Vec<_>>()
        .join(", ")
}

/// .NET `CustomFormat.ConcatToString()` of a list: names joined by `", "`.
fn concat(formats: &[CustomFormat]) -> String {
    formats
        .iter()
        .map(|f| f.name.clone())
        .collect::<Vec<_>>()
        .join(", ")
}

/// .NET `DateTime.ToString()` (invariant culture) of a local time.
fn local_date_string(date: DateTime<Utc>) -> String {
    date.with_timezone(&chrono::Local)
        .format("%m/%d/%Y %H:%M:%S")
        .to_string()
}

/// Upstream `AbsoluteEpisodeNumberSpecification`.
pub fn absolute_episode_number(
    env: &ImportEnv,
    local: &LocalEpisode,
    now: DateTime<Utc>,
) -> SpecResult {
    let Some(series) = &local.series else {
        return accept();
    };
    if series.series_type != SeriesType::Anime {
        tracing::debug!("Series type is not Anime, skipping check");
        return accept();
    }
    if !env.file_name_builder().requires_absolute_episode_number() {
        tracing::debug!(
            "File name format does not require absolute episode number, skipping check"
        );
        return accept();
    }
    for episode in &local.episodes {
        if episode
            .air_date_utc
            .is_some_and(|d| d < now - Duration::days(1))
        {
            tracing::debug!("Episode aired more than 1 day ago");
            continue;
        }
        if episode.absolute_episode_number.is_none() {
            tracing::debug!("Episode does not have an absolute episode number and recently aired");
            return reject(
                R::MissingAbsoluteEpisodeNumber,
                "Episode does not have an absolute episode number and recently aired",
            );
        }
    }
    accept()
}

/// Upstream `AlreadyImportedSpecification`.
pub async fn already_imported(
    env: &ImportEnv,
    local: &LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> SpecResult {
    let Some(item) = item else {
        tracing::debug!("No download client information is available, skipping");
        return accept();
    };
    let history = HistoryService::new(&env.ctx);
    for episode in &local.episodes {
        if !episode.has_file() {
            tracing::debug!("Skipping already imported check for episode without file");
            continue;
        }
        // Newest first, as upstream's repository orders it.
        let mut episode_history = history.find_by_episode_id(episode.id).await.map_err(err)?;
        episode_history.sort_by_key(|h| std::cmp::Reverse(h.date));
        let matches = |h: &&crate::services::activity::history::EpisodeHistory,
                       event: EpisodeHistoryEventType| {
            h.download_id.as_deref() == Some(item.download_id.as_str()) && h.event_type == event
        };
        let last_imported = episode_history
            .iter()
            .find(|h| matches(h, EpisodeHistoryEventType::DownloadFolderImported));
        let last_grabbed = episode_history
            .iter()
            .find(|h| matches(h, EpisodeHistoryEventType::Grabbed));

        let Some(last_imported) = last_imported else {
            tracing::trace!("Episode file has not been imported");
            continue;
        };

        if let Some(last_grabbed) = last_grabbed {
            // If the release was grabbed again after importing don't reject it
            if last_grabbed.date > last_imported.date {
                tracing::trace!("Episode file was grabbed again after importing");
                continue;
            }
            // If the release was imported after the last grab reject it
            if last_imported.date > last_grabbed.date {
                tracing::debug!("Episode file previously imported at {}", last_imported.date);
                return reject(
                    R::EpisodeAlreadyImported,
                    format!(
                        "Episode file already imported at {}",
                        local_date_string(last_imported.date)
                    ),
                );
            }
        } else {
            tracing::debug!("Episode file previously imported at {}", last_imported.date);
            return reject(
                R::EpisodeAlreadyImported,
                format!(
                    "Episode file already imported at {}",
                    local_date_string(last_imported.date)
                ),
            );
        }
    }
    accept()
}

/// Upstream `EpisodeTitleSpecification`.
pub async fn episode_title(
    env: &ImportEnv,
    local: &LocalEpisode,
    now: DateTime<Utc>,
) -> SpecResult {
    if local.existing_file {
        tracing::debug!("{} is in series folder, skipping check", local.path);
        return accept();
    }
    // EpisodeTitleRequiredType: Always = 0, BulkSeasonReleases = 1, Never = 2.
    let required = env.config.episode_title_required;
    if required == 2 {
        tracing::debug!("Episode titles are never required, skipping check");
        return accept();
    }
    let Some(series) = &local.series else {
        return accept();
    };
    if !env
        .file_name_builder()
        .requires_episode_title(series, &local.episodes)
    {
        tracing::debug!("File name format does not require episode title, skipping check");
        return accept();
    }
    let Some(first) = local.episodes.first() else {
        return accept();
    };
    // Upstream passes the episode number as the season number here.
    let episodes_in_season = EpisodeService::new(&env.ctx)
        .by_season(first.series_id, first.episode_number)
        .await
        .map_err(err)?;
    let first_air = first.air_date_utc;
    let all_same_day = first_air.is_some()
        && local
            .episodes
            .iter()
            .all(|e| e.air_date_utc.is_none() || e.air_date_utc == first_air);
    if required == 1
        && all_same_day
        && episodes_in_season
            .iter()
            .filter(|e| e.air_date_utc.is_none() || e.air_date_utc == first_air)
            .count()
            < 4
    {
        tracing::debug!("Episode title only required for bulk season releases");
        return accept();
    }

    for episode in &local.episodes {
        if episode
            .air_date_utc
            .is_some_and(|d| d < now - Duration::hours(48))
        {
            tracing::debug!("Episode aired more than 48 hours ago");
            continue;
        }
        if episode.title.trim().is_empty() {
            tracing::debug!("Episode does not have a title and recently aired");
            return reject(
                R::TitleMissing,
                "Episode does not have a title and recently aired",
            );
        }
        if episode.title == "TBA" {
            tracing::debug!("Episode has a TBA title and recently aired");
            return reject(R::TitleTba, "Episode has a TBA title and recently aired");
        }
    }
    accept()
}

/// Upstream `FreeSpaceSpecification`.
pub async fn free_space(env: &ImportEnv, local: &LocalEpisode) -> SpecResult {
    if env.config.skip_free_space_check_when_importing {
        tracing::debug!("Skipping free space check when importing");
        return accept();
    }
    if local.existing_file {
        tracing::debug!("Skipping free space check for existing episode");
        return accept();
    }
    let Some(series) = &local.series else {
        return accept();
    };
    let Some(parent) = get_parent_path(&series.path) else {
        return accept();
    };
    let lookup = parent.clone();
    let free = env
        .disk(move |d| Ok(d.get_available_space(&lookup)))
        .await
        .ok()
        .flatten();
    let Some(free) = free else {
        tracing::debug!("Free space check returned an invalid result for: {parent}");
        return accept();
    };
    let minimum = i64::from(env.config.minimum_free_space_when_importing) * 1024 * 1024;
    let free = i64::try_from(free).unwrap_or(i64::MAX);
    if free < local.size.saturating_add(minimum) {
        tracing::warn!(
            "Not enough free space ({free}) to import: {} ({})",
            local.path,
            local.size
        );
        return reject(R::MinimumFreeSpace, "Not enough free space");
    }
    accept()
}

/// Upstream `FullSeasonSpecification`.
pub fn full_season(local: &LocalEpisode) -> SpecResult {
    if local
        .file_episode_info
        .as_ref()
        .is_some_and(|i| i.full_season)
    {
        tracing::debug!("Single episode file detected as containing all episodes in the season due to no episode parsed from the file name.");
        return reject(
            R::FullSeason,
            "Single episode file contains all episodes in seasons. Review file name or manually import",
        );
    }
    accept()
}

/// Upstream `HasAudioTrackSpecification`.
pub fn has_audio_track(local: &LocalEpisode) -> SpecResult {
    let Some(mi) = &local.media_info else {
        tracing::debug!("Failed to get media info from the file, make sure ffprobe is available, skipping check");
        return accept();
    };
    if mi.audio_streams.is_empty() {
        tracing::debug!("No audio tracks found in file");
        return reject(R::NoAudio, "No audio tracks detected");
    }
    accept()
}

/// Upstream `MatchesFolderSpecification`.
pub async fn matches_folder(env: &ImportEnv, local: &LocalEpisode) -> SpecResult {
    if local.existing_file {
        return accept();
    }
    let Some(series) = &local.series else {
        return accept();
    };
    let mut file_info = local.file_episode_info.clone();
    let mut folder_info = local.folder_episode_info.clone();

    if let Some(info) = file_info
        .clone()
        .filter(|i| i.is_possible_scene_season_special())
    {
        file_info = env
            .parsing
            .parse_special_episode_title(
                Some(&info),
                &info.release_title,
                series.tvdb_id,
                0,
                None,
                None,
            )
            .await
            .map_err(err)?;
    }
    if let Some(info) = folder_info
        .clone()
        .filter(|i| i.is_possible_scene_season_special())
    {
        folder_info = env
            .parsing
            .parse_special_episode_title(
                Some(&info),
                &info.release_title,
                series.tvdb_id,
                0,
                None,
                None,
            )
            .await
            .map_err(err)?;
    }

    let Some(folder_info) = folder_info else {
        tracing::debug!("No folder ParsedEpisodeInfo, skipping check");
        return accept();
    };
    let Some(file_info) = file_info else {
        tracing::debug!("No file ParsedEpisodeInfo, skipping check");
        return accept();
    };

    let folder_episodes = env
        .parsing
        .get_episodes(&folder_info, series, true, None)
        .await
        .map_err(err)?;
    let file_episodes = env
        .parsing
        .get_episodes(&file_info, series, true, None)
        .await
        .map_err(err)?;

    if folder_episodes.is_empty() {
        tracing::debug!("No episode numbers in folder ParsedEpisodeInfo, skipping check");
        return accept();
    }

    let unexpected: Vec<&Episode> = file_episodes
        .iter()
        .filter(|e| folder_episodes.iter().all(|o| o.id != e.id))
        .collect();
    if unexpected.is_empty() {
        return accept();
    }
    tracing::debug!(
        "Unexpected episode(s) in file: {}",
        format_episodes(&unexpected)
    );
    if unexpected.len() == 1 {
        return reject(
            R::EpisodeUnexpected,
            format!(
                "Episode {} was unexpected considering the {} folder name",
                format_episodes(&unexpected),
                folder_info.release_title
            ),
        );
    }
    reject(
        R::EpisodeUnexpected,
        format!(
            "Episodes {} were unexpected considering the {} folder name",
            format_episodes(&unexpected),
            folder_info.release_title
        ),
    )
}

/// Upstream `MatchesGrabSpecification`.
pub fn matches_grab(local: &LocalEpisode) -> SpecResult {
    if local.existing_file {
        return accept();
    }
    let Some(release) = local.release.as_ref().filter(|r| !r.episode_ids.is_empty()) else {
        return accept();
    };
    let unexpected: Vec<&Episode> = local
        .episodes
        .iter()
        .filter(|e| release.episode_ids.iter().all(|o| *o != e.id))
        .collect();
    if unexpected.is_empty() {
        return accept();
    }
    tracing::debug!(
        "Unexpected episode(s) in file: {}",
        format_episodes(&unexpected)
    );
    if unexpected.len() == 1 {
        return reject(
            R::EpisodeNotFoundInRelease,
            format!(
                "Episode {} was not found in the grabbed release: {}",
                format_episodes(&unexpected),
                release.title
            ),
        );
    }
    reject(
        R::EpisodeNotFoundInRelease,
        format!(
            "Episodes {} were not found in the grabbed release: {}",
            format_episodes(&unexpected),
            release.title
        ),
    )
}

/// Upstream `NotSampleSpecification`.
pub fn not_sample(local: &LocalEpisode) -> SpecResult {
    if local.existing_file {
        tracing::debug!("Existing file, skipping sample check");
        return accept();
    }
    if local.season_number().is_none() && !local.episodes.is_empty() {
        // Upstream's `InvalidSeasonException`: logged, accepted.
        tracing::warn!("Invalid season detected during sample check");
        return accept();
    }
    match is_local_episode_sample(local) {
        DetectSampleResult::Sample => reject(R::Sample, "Sample"),
        DetectSampleResult::Indeterminate => reject(
            R::SampleIndeterminate,
            "Unable to determine if file is a sample",
        ),
        DetectSampleResult::NotSample => accept(),
    }
}

/// Upstream `NotUnpackingSpecification` (Linux: any ancestor folder whose
/// name starts with a working-folder prefix means the file is unpacking).
pub fn not_unpacking(env: &ImportEnv, local: &LocalEpisode) -> SpecResult {
    if local.existing_file {
        tracing::debug!(
            "{} is in series folder, skipping unpacking check",
            local.path
        );
        return accept();
    }
    for working_folder in env
        .config
        .download_client_working_folders
        .split('|')
        .filter(|w| !w.is_empty())
    {
        let mut parent = get_parent_path(&local.path);
        while let Some(folder) = parent {
            if get_file_name(&folder).starts_with(working_folder) {
                tracing::debug!("{} is still being unpacked", local.path);
                return reject(R::Unpacking, "File is still being unpacked");
            }
            parent = get_parent_path(&folder);
        }
    }
    accept()
}

/// Upstream `SameEpisodesImportSpecification`.
pub async fn same_episodes(env: &ImportEnv, local: &LocalEpisode) -> SpecResult {
    let ids: Vec<_> = local.episodes.iter().map(|e| e.id).collect();
    let mut file_ids: Vec<EpisodeFileId> = Vec::new();
    for e in &local.episodes {
        if e.episode_file_id.get() != 0 && !file_ids.contains(&e.episode_file_id) {
            file_ids.push(e.episode_file_id);
        }
    }
    let episodes = EpisodeService::new(&env.ctx);
    for file_id in file_ids {
        let in_file = episodes.by_file_id(file_id).await.map_err(err)?;
        if in_file.iter().any(|e| !ids.contains(&e.id)) {
            tracing::debug!("Episode file on disk contains more episodes than this file contains");
            return reject(
                R::ExistingFileHasMoreEpisodes,
                "Episode file on disk contains more episodes than this file contains",
            );
        }
    }
    accept()
}

/// Upstream `SplitEpisodeSpecification`.
pub fn split_episode(local: &LocalEpisode) -> SpecResult {
    if local
        .file_episode_info
        .as_ref()
        .is_some_and(|i| i.is_split_episode)
    {
        tracing::debug!("Single episode split into multiple files");
        return reject(R::SplitEpisode, "Single episode split into multiple files");
    }
    accept()
}

/// Upstream `UnverifiedSceneNumberingSpecification`.
pub fn unverified_scene_numbering(local: &LocalEpisode) -> SpecResult {
    if local.existing_file {
        tracing::debug!("Skipping scene numbering check for existing episode");
        return accept();
    }
    if local.episodes.iter().any(|e| e.unverified_scene_numbering) {
        tracing::debug!("This file uses unverified scene numbers, will not auto-import until numbering is confirmed on TheXEM. Skipping {}", local.path);
        return reject(
            R::UnverifiedSceneMapping,
            "This show has individual episode mappings on TheXEM but the mapping for this episode has not been confirmed yet by their administrators. TheXEM needs manual input.",
        );
    }
    accept()
}

/// Upstream `UpgradeSpecification`.
pub async fn upgrade(env: &ImportEnv, local: &LocalEpisode) -> SpecResult {
    let Some(series) = &local.series else {
        return accept();
    };
    let Some(profile) = env.profile(series) else {
        return Err(format!(
            "Quality profile {} does not exist",
            series.quality_profile_id
        ));
    };
    let comparer = QualityModelComparer::new(profile);
    let proper = env.config.proper_download_type();
    let files = EpisodeFileService::new(&env.ctx);

    for episode in local
        .episodes
        .iter()
        .filter(|e| e.episode_file_id.get() > 0)
    {
        let Some(file) = files.find(episode.episode_file_id).await.map_err(err)? else {
            tracing::trace!(
                "Unable to get episode file details from the DB. EpisodeId: {} EpisodeFileId: {}",
                episode.id,
                episode.episode_file_id
            );
            continue;
        };

        let quality_compare =
            comparer.compare_quality(local.quality.quality, file.quality.quality, false);
        if quality_compare.is_lt() {
            tracing::debug!("This file isn't a quality upgrade for all episodes. Existing quality: {}. New Quality {}. Skipping {}", file.quality.quality, local.quality.quality, local.path);
            return reject(
                R::NotQualityUpgrade,
                format!(
                    "Not an upgrade for existing episode file(s). Existing quality: {}. New Quality {}.",
                    file.quality.quality, local.quality.quality
                ),
            );
        }

        if quality_compare.is_eq()
            && proper != ProperDownloadTypes::DoNotPrefer
            && local.quality.revision < file.quality.revision
        {
            tracing::debug!(
                "This file isn't a quality revision upgrade for all episodes. Skipping {}",
                local.path
            );
            return reject(
                R::NotRevisionUpgrade,
                "Not a quality revision upgrade for existing episode file(s)",
            );
        }

        let current_formats = env.file_custom_formats(&file, series);
        let current_score = env.score(series, &current_formats);
        let new_score = local.custom_format_score;

        if quality_compare.is_eq() && new_score < current_score {
            tracing::debug!(
                "New item's custom formats [{}] ({}) do not improve on [{}] ({}), skipping",
                concat(&local.custom_formats),
                new_score,
                concat(&current_formats),
                current_score
            );
            return reject(
                R::NotCustomFormatUpgrade,
                format!(
                    "Not a Custom Format upgrade for existing episode file(s). New: [{}] ({}) do not improve on Existing: [{}] ({})",
                    concat(&local.custom_formats),
                    new_score,
                    concat(&current_formats),
                    current_score
                ),
            );
        }
    }
    accept()
}

/// Evaluates every specification (upstream `GetDecision(localEpisode,
/// downloadClientItem)`).
pub async fn evaluate(
    env: &ImportEnv,
    local: &LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> Vec<ImportRejection> {
    let now = Utc::now();
    let results: Vec<(&str, SpecResult)> = vec![
        (
            "AbsoluteEpisodeNumberSpecification",
            absolute_episode_number(env, local, now),
        ),
        (
            "AlreadyImportedSpecification",
            already_imported(env, local, item).await,
        ),
        (
            "EpisodeTitleSpecification",
            episode_title(env, local, now).await,
        ),
        ("FreeSpaceSpecification", free_space(env, local).await),
        ("FullSeasonSpecification", full_season(local)),
        ("HasAudioTrackSpecification", has_audio_track(local)),
        (
            "MatchesFolderSpecification",
            matches_folder(env, local).await,
        ),
        ("MatchesGrabSpecification", matches_grab(local)),
        ("NotSampleSpecification", not_sample(local)),
        ("NotUnpackingSpecification", not_unpacking(env, local)),
        (
            "SameEpisodesImportSpecification",
            same_episodes(env, local).await,
        ),
        ("SplitEpisodeSpecification", split_episode(local)),
        (
            "UnverifiedSceneNumberingSpecification",
            unverified_scene_numbering(local),
        ),
        ("UpgradeSpecification", upgrade(env, local).await),
    ];

    let mut rejections = Vec::new();
    for (name, result) in results {
        match result {
            Ok(Some(rejection)) => rejections.push(rejection),
            Ok(None) => {}
            Err(e) => {
                tracing::error!("Couldn't evaluate decision on {}: {e}", local.path);
                rejections.push(ImportRejection::new(
                    R::DecisionError,
                    format!("{name}: {e}"),
                ));
            }
        }
    }
    rejections
}
