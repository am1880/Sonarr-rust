//! Upstream `MediaFiles/EpisodeImport/Aggregation/**`: fills a
//! [`LocalEpisode`] from its file, folder and download-client names, its
//! media info and the grab history (`AggregationService` and the
//! `Aggregate*` / `Augment*` classes, in upstream's order).
//!
//! `AggregateSubtitleInfo` only applies to subtitle files, which are extra
//! files; it is not ported with them.

use sonarr_download::DownloadClientItem;
use sonarr_parser::language::{iso, parse_languages};
use sonarr_parser::quality::{
    find_by_source_and_resolution, parse_quality, parse_quality_name, QualityDetectionSource,
};
use sonarr_parser::title::{is_scene_title, remove_file_extension};

use super::env::ImportEnv;
use crate::decision::ports::EpisodeHistoryEventType;
use crate::disk::path_ext::{get_extension, get_file_name_without_extension};
use crate::media_files::extensions::is_video_extension;
use crate::models::{
    Episode, GrabbedReleaseInfo, Language, LocalEpisode, ParsedEpisodeInfo, QualityModel,
    QualitySource, Revision,
};
use crate::parsing::validate_for_series_type;
use crate::services::activity::blocklist::parse_release_type;
use crate::services::activity::download_history::DownloadHistoryService;
use crate::services::activity::history::{EpisodeHistory, HistoryService};

/// Upstream `AugmentingFailedException`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Unable to parse episode info from path: {0}")]
pub struct AugmentingFailed(pub String);

/// `GrabbedReleaseInfo(grabbedHistories)`: the newest grab's title, indexer,
/// size and release type, with every grabbed episode id.
pub fn grabbed_release_info(grabbed: &[EpisodeHistory]) -> Option<GrabbedReleaseInfo> {
    let newest = grabbed.iter().max_by_key(|h| h.date)?;
    let mut episode_ids = Vec::new();
    for h in grabbed {
        if !episode_ids.contains(&h.episode_id) {
            episode_ids.push(h.episode_id);
        }
    }
    Some(GrabbedReleaseInfo {
        title: newest.source_title.clone(),
        indexer: newest.data_value("indexer").unwrap_or_default().to_string(),
        size: newest
            .data_value("size")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        indexer_flags: Default::default(),
        release_type: newest
            .data_value("releaseType")
            .and_then(parse_release_type)
            .unwrap_or_default(),
        episode_ids,
    })
}

/// `AggregationService.Augment`.
pub async fn augment(
    env: &ImportEnv,
    local: &mut LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> Result<(), AugmentingFailed> {
    let is_media_file = is_video_extension(get_extension(&local.path));

    if local.download_client_episode_info.is_none()
        && local.folder_episode_info.is_none()
        && local.file_episode_info.is_none()
        && is_media_file
    {
        return Err(AugmentingFailed(local.path.clone()));
    }

    local.size = env.file_size(&local.path).await;
    local.scene_name = if local.scene_source {
        scene_name(local)
    } else {
        None
    };

    if is_media_file && (!local.existing_file || env.config.enable_media_info) {
        local.media_info = env.media_info.media_info(&local.path).await;
    }

    // Order 1, in upstream's registration order.
    if let Err(e) = aggregate_episodes(env, local).await {
        warn_augment(local, &e);
    }
    aggregate_languages(local);
    if let Err(e) = aggregate_quality(env, local, item).await {
        warn_augment(local, &e);
    }
    aggregate_release_group(local);
    aggregate_release_hash(local);
    if let Err(e) = aggregate_release_info(env, local, item).await {
        warn_augment(local, &e);
    }
    Ok(())
}

fn warn_augment(local: &LocalEpisode, e: &dyn std::fmt::Display) {
    let series = local
        .series
        .as_ref()
        .map(|s| s.to_string())
        .unwrap_or_default();
    tracing::warn!(
        "Unable to augment information for file: '{}'. Series: {} Error: {}",
        local.path,
        series,
        e
    );
}

/// `SceneNameCalculator.GetSceneName`.
pub fn scene_name(local: &LocalEpisode) -> Option<String> {
    let other_video_files = local.other_video_files;
    if let Some(info) = &local.download_client_episode_info {
        if !other_video_files && !info.full_season {
            return Some(remove_file_extension(&info.release_title));
        }
    }

    let file_name = get_file_name_without_extension(local.path.trim_end_matches(['/', '\\']));
    if is_scene_title(file_name) {
        return Some(file_name.to_string());
    }

    if let Some(folder) = &local.folder_episode_info {
        let title = folder.release_title.as_str();
        if !other_video_files
            && !folder.full_season
            && !title.trim().is_empty()
            && is_scene_title(title)
        {
            return Some(title.to_string());
        }
    }
    None
}

// ---- AggregateEpisodes ----------------------------------------------------

fn prefer_other_episode_info(file: Option<&ParsedEpisodeInfo>, other: &ParsedEpisodeInfo) -> bool {
    let Some(file) = file else {
        return true;
    };
    // When the files episode info is not absolute prefer it over a parsed episode info that is absolute
    !(!file.is_absolute_numbering() && other.is_absolute_numbering())
}

async fn special_episode_info(
    env: &ImportEnv,
    local: &LocalEpisode,
    parsed: Option<&ParsedEpisodeInfo>,
) -> Result<Option<ParsedEpisodeInfo>, crate::parsing::ports::PortError> {
    let Some(series) = &local.series else {
        return Ok(None);
    };
    let title = get_file_name_without_extension(&local.path);
    env.parsing
        .parse_special_episode_title_for_series(parsed, title, series)
        .await
}

async fn best_episode_info(
    env: &ImportEnv,
    local: &LocalEpisode,
) -> Result<Option<ParsedEpisodeInfo>, crate::parsing::ports::PortError> {
    let mut parsed = local.file_episode_info.clone();

    if !local.other_video_files && !is_scene_title(get_file_name_without_extension(&local.path)) {
        if let Some(dl) = local
            .download_client_episode_info
            .as_ref()
            .filter(|i| !i.full_season && prefer_other_episode_info(parsed.as_ref(), i))
        {
            parsed = Some(dl.clone());
        } else if let Some(folder) = local
            .folder_episode_info
            .as_ref()
            .filter(|i| !i.full_season && prefer_other_episode_info(parsed.as_ref(), i))
        {
            parsed = Some(folder.clone());
        }
    }

    if parsed.is_none() {
        parsed = special_episode_info(env, local, None).await?;
    }
    Ok(parsed)
}

async fn aggregate_episodes(
    env: &ImportEnv,
    local: &mut LocalEpisode,
) -> Result<(), crate::parsing::ports::PortError> {
    local.episodes = episodes_for(env, local).await?;
    Ok(())
}

async fn episodes_for(
    env: &ImportEnv,
    local: &LocalEpisode,
) -> Result<Vec<Episode>, crate::parsing::ports::PortError> {
    let Some(series) = local.series.clone() else {
        return Ok(Vec::new());
    };
    let Some(best) = best_episode_info(env, local).await? else {
        return Ok(Vec::new());
    };
    let is_media_file = is_video_extension(get_extension(&local.path));
    if !validate_for_series_type(&best, &series, is_media_file) {
        return Ok(Vec::new());
    }

    let mut episodes = env
        .parsing
        .get_episodes(&best, &series, local.scene_source, None)
        .await?;
    if episodes.is_empty() && best.is_possible_special_episode() {
        if let Some(special) = special_episode_info(env, local, Some(&best)).await? {
            episodes = env
                .parsing
                .get_episodes(&special, &series, local.scene_source, None)
                .await?;
        }
    }
    Ok(episodes)
}

// ---- AggregateLanguage ----------------------------------------------------

/// `languages.Except(LanguageParser.ParseLanguages(episode.Title))` for
/// every episode (`Except` also removes duplicates).
fn without_episode_title_languages(languages: &[Language], episodes: &[Episode]) -> Vec<Language> {
    let mut out: Vec<Language> = Vec::new();
    for l in languages {
        if !out.contains(l) {
            out.push(*l);
        }
    }
    for episode in episodes {
        let title_languages = parse_languages(&episode.title);
        out.retain(|l| !title_languages.contains(l));
    }
    out
}

fn media_info_languages(local: &LocalEpisode) -> Option<Vec<Language>> {
    let mi = local.media_info.as_ref()?;
    let mut codes: Vec<String> = Vec::new();
    for stream in &mi.audio_streams {
        if let Some(code) = stream.language.as_deref() {
            if !codes.iter().any(|c| c == code) {
                codes.push(code.to_string());
            }
        }
    }
    let languages: Vec<Language> = codes
        .iter()
        .filter_map(|c| iso::find(c).map(|l| l.language))
        .collect();
    (!languages.is_empty()).then_some(languages)
}

/// `AggregateLanguage`.
pub fn aggregate_languages(local: &mut LocalEpisode) {
    let mut languages = vec![local
        .series
        .as_ref()
        .map_or(Language::UNKNOWN, |s| s.original_language)];

    let candidates = [
        local
            .file_episode_info
            .as_ref()
            .map(|i| without_episode_title_languages(&i.languages, &local.episodes)),
        local
            .folder_episode_info
            .as_ref()
            .map(|i| without_episode_title_languages(&i.languages, &local.episodes)),
        local
            .download_client_episode_info
            .as_ref()
            .map(|i| without_episode_title_languages(&i.languages, &local.episodes)),
        media_info_languages(local),
    ];

    for candidate in candidates.into_iter().flatten() {
        if !candidate.is_empty() && !(candidate.len() == 1 && candidate[0] == Language::UNKNOWN) {
            languages = candidate;
        }
    }

    tracing::debug!(
        "Selected languages: {}",
        languages
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    local.languages = languages;
}

// ---- AggregateQuality -----------------------------------------------------

/// Upstream quality `Confidence` (ordered).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Fallback,
    Default,
    Tag,
    MediaInfo,
}

/// `AugmentQualityResult`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AugmentQualityResult {
    pub source: QualitySource,
    pub source_confidence: Confidence,
    pub resolution: i32,
    pub resolution_confidence: Confidence,
    pub revision: Option<Revision>,
    pub revision_confidence: Confidence,
}

fn confidence(source: QualityDetectionSource) -> Confidence {
    if source == QualityDetectionSource::Name {
        Confidence::Tag
    } else {
        Confidence::Fallback
    }
}

fn from_quality_model(q: &QualityModel) -> AugmentQualityResult {
    AugmentQualityResult {
        source: q.quality.source,
        source_confidence: confidence(q.source_detection_source),
        resolution: q.quality.resolution,
        resolution_confidence: confidence(q.resolution_detection_source),
        revision: Some(q.revision),
        revision_confidence: confidence(q.revision_detection_source),
    }
}

/// `AugmentQualityFromMediaInfo`.
pub fn quality_from_media_info(local: &LocalEpisode) -> Option<AugmentQualityResult> {
    let mi = local.media_info.as_ref()?;
    let (width, height) = (mi.width, mi.height);
    let mut source = QualitySource::Unknown;
    let mut source_confidence = Confidence::Default;

    if let Some(title) = mi.title.as_deref().filter(|t| !t.trim().is_empty()) {
        let parsed = parse_quality_name(title.trim());
        if parsed.quality.source != QualitySource::Unknown
            && parsed.source_detection_source == QualityDetectionSource::Name
        {
            source = parsed.quality.source;
            source_confidence = Confidence::MediaInfo;
        }
    }

    let resolution = if width >= 3200 || height >= 2100 {
        2160
    } else if width >= 1800 || height >= 1000 {
        1080
    } else if width >= 1200 || height >= 700 {
        720
    } else if width >= 1000 || height >= 560 {
        576
    } else if width > 0 && height > 0 {
        480
    } else {
        return None;
    };

    Some(AugmentQualityResult {
        source,
        source_confidence,
        resolution,
        resolution_confidence: Confidence::MediaInfo,
        revision: None,
        revision_confidence: Confidence::Default,
    })
}

/// `AggregateQuality.Aggregate` over already computed augmenter results
/// (in upstream's order: file name, folder, download client item, media
/// info, release name).
pub fn combine_quality(results: &[AugmentQualityResult]) -> QualityModel {
    let mut source = QualitySource::Unknown;
    let mut source_confidence = Confidence::Default;
    let mut resolution = 0;
    let mut resolution_confidence = Confidence::Default;
    let mut revision = Revision::new(1, 0, false);
    let mut revision_confidence = Confidence::Default;

    for r in results {
        if source == QualitySource::Unknown
            || (r.source_confidence > source_confidence && r.source != QualitySource::Unknown)
        {
            source = r.source;
            source_confidence = r.source_confidence;
        }

        if resolution == 0 || (r.resolution_confidence > resolution_confidence && r.resolution > 0)
        {
            resolution = r.resolution;
            resolution_confidence = r.resolution_confidence;
        }

        if let Some(rev) = r.revision {
            if r.revision_confidence > revision_confidence
                || (r.revision_confidence == revision_confidence && rev > revision)
            {
                revision = rev;
                revision_confidence = r.revision_confidence;
            }
        }
    }

    let mut quality =
        QualityModel::new(find_by_source_and_resolution(source, resolution), revision);
    quality.resolution_detection_source = match resolution_confidence {
        Confidence::MediaInfo => QualityDetectionSource::MediaInfo,
        Confidence::Fallback => QualityDetectionSource::Extension,
        _ => QualityDetectionSource::Name,
    };
    quality.source_detection_source = if source_confidence == Confidence::Fallback {
        QualityDetectionSource::Extension
    } else {
        QualityDetectionSource::Name
    };
    quality.revision_detection_source = if revision_confidence == Confidence::Tag {
        QualityDetectionSource::Name
    } else {
        QualityDetectionSource::Unknown
    };
    tracing::debug!("Using quality: {}", quality);
    quality
}

async fn aggregate_quality(
    env: &ImportEnv,
    local: &mut LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> Result<(), crate::services::activity::ActivityError> {
    let mut results = Vec::new();
    if let Some(q) = local.file_episode_info.as_ref().map(|i| i.quality) {
        results.push(from_quality_model(&q));
    }
    if let Some(q) = local.folder_episode_info.as_ref().map(|i| i.quality) {
        results.push(from_quality_model(&q));
    }
    if let Some(q) = local
        .download_client_episode_info
        .as_ref()
        .map(|i| i.quality)
    {
        results.push(from_quality_model(&q));
    }
    if let Some(r) = quality_from_media_info(local) {
        results.push(r);
    }
    // AugmentQualityFromReleaseName
    if let Some(item) = item {
        if let Some(grab) = DownloadHistoryService::new(&env.ctx)
            .latest_grab(&item.download_id)
            .await?
        {
            results.push(from_quality_model(&parse_quality(&grab.source_title)));
        }
    }
    local.quality = combine_quality(&results);
    Ok(())
}

// ---- AggregateReleaseGroup / AggregateReleaseHash ---------------------------

fn release_group_of(info: Option<&ParsedEpisodeInfo>, skip_full_season: bool) -> Option<String> {
    let info = info?;
    if info.full_season && skip_full_season {
        return None;
    }
    info.release_group.clone()
}

fn non_blank(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty())
}

/// `AggregateReleaseGroup`.
pub fn aggregate_release_group(local: &mut LocalEpisode) {
    let dl = local.download_client_episode_info.as_ref();
    let folder = local.folder_episode_info.as_ref();
    let file = local.file_episode_info.as_ref();
    let group = non_blank(release_group_of(dl, true))
        .or_else(|| non_blank(release_group_of(folder, true)))
        .or_else(|| non_blank(release_group_of(file, false)))
        .or_else(|| non_blank(release_group_of(dl, false)))
        .or_else(|| release_group_of(folder, false));
    local.release_group = group;
}

fn release_hash_of(info: Option<&ParsedEpisodeInfo>) -> Option<String> {
    let info = info?;
    // ReleaseHash doesn't make sense for a FullSeason, since hashes should be specific to a file
    if info.full_season {
        return None;
    }
    info.release_hash.clone()
}

/// `AggregateReleaseHash`.
pub fn aggregate_release_hash(local: &mut LocalEpisode) {
    local.release_hash = non_blank(release_hash_of(local.file_episode_info.as_ref()))
        .or_else(|| non_blank(release_hash_of(local.download_client_episode_info.as_ref())))
        .or_else(|| release_hash_of(local.folder_episode_info.as_ref()));
}

// ---- AggregateReleaseInfo -------------------------------------------------

async fn aggregate_release_info(
    env: &ImportEnv,
    local: &mut LocalEpisode,
    item: Option<&DownloadClientItem>,
) -> Result<(), crate::services::activity::ActivityError> {
    let Some(item) = item else {
        return Ok(());
    };
    let grabbed: Vec<EpisodeHistory> = HistoryService::new(&env.ctx)
        .find_by_download_id(&item.download_id)
        .await?
        .into_iter()
        .filter(|h| h.event_type == EpisodeHistoryEventType::Grabbed)
        .collect();
    if let Some(info) = grabbed_release_info(&grabbed) {
        local.release = Some(info);
    }
    Ok(())
}
