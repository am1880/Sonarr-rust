//! Upstream `Extras/Metadata/**`: `MetadataService` (writes the enabled
//! consumers' files, rewriting them only when their contents changed),
//! `MetadataFactory` (the `Metadata` table), `CleanMetadataService`,
//! `ExistingMetadataImporter` and the consumers, one module each.
//!
//! Upstream v4's `KometaMetadata` is deprecated and writes nothing, but it
//! is a provider (a `Metadata` row) and still recognises existing files.

pub mod kometa;
pub mod plex;
pub mod roksbox;
pub mod wdtv;
pub mod xbmc;
pub mod xml;

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;
use sonarr_db::repositories::profiles::TagRepository;
use sonarr_db::repositories::providers::MetadataRepository;

use super::existing::{augment_extra, filter_and_clean, Augmented};
use super::files::{upsert, ExtraFileId, ExtraKind, MetadataFile, MetadataType};
use super::others::rename_other_extra_file;
use super::subtitles::is_subtitle_extension;
use super::{ExtrasEnv, ExtrasError, ExtrasResult, FileWithEpisodes};
use crate::app::AppContext;
use crate::disk::path_ext::{combine, get_extension, path_equals, path_not_equals};
use crate::disk::FileTransfer;
use crate::disk::{DiskProvider, TransferMode};
use crate::models::{Episode, EpisodeFile, Season, Series};
use crate::services::imports::ImportEnv;
use crate::services::series::media_covers::sha256_hex;

/// Upstream `SeriesMetadataReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesMetadataReason {
    Scan,
    EpisodeFolderCreated,
    EpisodesImported,
}

/// Upstream `MetadataFileResult`: a file to write, relative to the series
/// folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataFileResult {
    pub relative_path: String,
    pub contents: String,
}

/// Upstream `ImageFileResult`: an image to fetch from `url` (http(s), or a
/// local file such as a cached media cover).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFileResult {
    pub relative_path: String,
    pub url: String,
}

/// What consumers may read besides the series and its files.
#[derive(Clone)]
pub struct ConsumerContext {
    pub ctx: AppContext,
    pub disk: Arc<dyn DiskProvider>,
    /// Labels of the series' tags.
    pub tag_labels: Vec<String>,
    /// The series' episodes and episode files (Plex episode mappings).
    pub episodes: Vec<Episode>,
    pub episode_files: Vec<EpisodeFile>,
}

impl std::fmt::Debug for ConsumerContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConsumerContext")
            .field("tag_labels", &self.tag_labels)
            .finish_non_exhaustive()
    }
}

impl ConsumerContext {
    /// Loads the series' tags, episodes and files.
    pub async fn load(env: &ExtrasEnv, series: &Series) -> ExtrasResult<Self> {
        let pool = env.ctx.main_db().pool();
        let tag_labels = if series.tags.is_empty() {
            Vec::new()
        } else {
            let ids: BTreeSet<i32> = series.tags.iter().map(|t| t.get()).collect();
            TagRepository::new(pool)
                .all()
                .await?
                .into_iter()
                .filter(|t| ids.contains(&t.id))
                .map(|t| t.label)
                .collect()
        };
        let episodes = crate::services::episodes::EpisodeService::new(&env.ctx)
            .by_series(series.id)
            .await
            .map_err(ExtrasError::other)?;
        let episode_files = crate::services::episodes::EpisodeFileService::new(&env.ctx)
            .by_series(series.id)
            .await
            .map_err(ExtrasError::other)?;
        Ok(Self {
            ctx: env.ctx.clone(),
            disk: env.disk.clone(),
            tag_labels,
            episodes,
            episode_files,
        })
    }

    /// Upstream `MapCoversToLocal.GetCoverPath(seriesId, coverType)`.
    pub fn cover_path(&self, series: &Series, cover_type: crate::models::MediaCoverType) -> String {
        crate::services::series::media_covers::cover_path(
            &self.ctx,
            series.id.get(),
            cover_type,
            None,
        )
        .to_string_lossy()
        .into_owned()
    }
}

/// A metadata consumer (upstream `IMetadata`). Methods may touch the disk
/// and are called off the async runtime.
pub trait MetadataConsumer: Send + Sync {
    /// The class name stored in `Implementation` and `MetadataFiles.Consumer`.
    fn implementation(&self) -> &'static str;

    /// Upstream `MetadataBase.GetFilenameAfterMove`: the episode file's
    /// path with the metadata file's extension.
    fn filename_after_move(
        &self,
        series: &Series,
        episode_file: &EpisodeFile,
        metadata_file: &MetadataFile,
    ) -> String {
        let existing = combine(&series.path, &metadata_file.relative_path);
        let extension = get_extension(&existing).trim_start_matches('.').to_string();
        change_extension(
            &combine(&series.path, &episode_file.relative_path),
            &extension,
        )
    }

    /// [`filename_after_move`](Self::filename_after_move) with the file's
    /// episodes (Kometa names episode images after the first episode).
    fn filename_after_move_with_episodes(
        &self,
        series: &Series,
        file: &FileWithEpisodes,
        metadata_file: &MetadataFile,
    ) -> String {
        self.filename_after_move(series, &file.file, metadata_file)
    }

    fn find_metadata_file(
        &self,
        disk: &dyn DiskProvider,
        series: &Series,
        path: &str,
    ) -> Option<MetadataFile>;

    fn series_metadata(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        reason: SeriesMetadataReason,
    ) -> Option<MetadataFileResult>;

    fn episode_metadata(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        file: &FileWithEpisodes,
    ) -> Option<MetadataFileResult>;

    fn series_images(&self, cx: &ConsumerContext, series: &Series) -> Vec<ImageFileResult>;

    fn season_images(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        season: &Season,
    ) -> Vec<ImageFileResult>;

    fn episode_images(
        &self,
        cx: &ConsumerContext,
        series: &Series,
        file: &FileWithEpisodes,
    ) -> Vec<ImageFileResult>;
}

/// .NET `Path.ChangeExtension(path, extension)` (`extension` without the
/// dot; empty leaves a trailing dot).
pub fn change_extension(path: &str, extension: &str) -> String {
    let name_start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let base = match path[name_start..].rfind('.') {
        Some(i) => &path[..name_start + i],
        None => path,
    };
    format!("{base}.{extension}")
}

/// A boolean setting of a stored settings document, matched
/// case-insensitively (as upstream deserialises), else `default`.
pub(crate) fn setting(settings: &Value, key: &str, default: bool) -> bool {
    settings
        .as_object()
        .and_then(|o| {
            o.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v)
        })
        .and_then(|v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => s.parse::<bool>().ok(),
            _ => None,
        })
        .unwrap_or(default)
}

/// Builds the consumer of an `Implementation` with its stored settings.
pub fn consumer_for(implementation: &str, settings: &Value) -> Option<Arc<dyn MetadataConsumer>> {
    Some(match implementation {
        "KometaMetadata" => Arc::new(kometa::KometaMetadata),
        "XbmcMetadata" => Arc::new(xbmc::XbmcMetadata::from_settings(settings)),
        "PlexMetadata" => Arc::new(plex::PlexMetadata::from_settings(settings)),
        "RoksboxMetadata" => Arc::new(roksbox::RoksboxMetadata::from_settings(settings)),
        "WdtvMetadata" => Arc::new(wdtv::WdtvMetadata::from_settings(settings)),
        _ => return None,
    })
}

/// Every consumer with its default settings (upstream injects all
/// `IMetadata` into `ExistingMetadataImporter`).
pub fn all_consumers() -> Vec<Arc<dyn MetadataConsumer>> {
    [
        "KometaMetadata",
        "PlexMetadata",
        "RoksboxMetadata",
        "WdtvMetadata",
        "XbmcMetadata",
    ]
    .iter()
    .filter_map(|i| consumer_for(i, &Value::Null))
    .collect()
}

/// `MetadataFactory.GetAvailableProviders()` (`enabled_only = false`) or
/// `Enabled()`: the consumers defined in the `Metadata` table.
pub async fn defined_consumers(
    ctx: &AppContext,
    enabled_only: bool,
) -> ExtrasResult<Vec<Arc<dyn MetadataConsumer>>> {
    let rows = MetadataRepository::new(ctx.main_db().pool()).all().await?;
    Ok(rows
        .into_iter()
        .filter(|r| r.enable || !enabled_only)
        .filter_map(|r| {
            let consumer = consumer_for(&r.implementation, &r.settings);
            if consumer.is_none() {
                tracing::debug!("Unknown metadata consumer: {}", r.implementation);
            }
            consumer
        })
        .collect())
}

async fn blocking<T, F>(work: F) -> ExtrasResult<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ExtrasError::Other(format!("Metadata task failed: {e}")))
}

/// The series' metadata rows of one consumer; duplicates found by
/// [`Existing::find`] are removed from it.
struct Existing {
    files: Vec<MetadataFile>,
}

impl Existing {
    fn of(all: &[MetadataFile], consumer: &dyn MetadataConsumer) -> Self {
        Self {
            files: all
                .iter()
                .filter(|m| m.consumer == consumer.implementation())
                .cloned()
                .collect(),
        }
    }

    /// Upstream `GetMetadataFile`: the first match; further matches are
    /// duplicates, removed from the database and (unless they share the
    /// kept file's path) sent to the recycle bin.
    async fn find(
        &mut self,
        env: &ExtrasEnv,
        series: &Series,
        predicate: impl Fn(&MetadataFile) -> bool,
    ) -> Option<MetadataFile> {
        let matching: Vec<MetadataFile> = self
            .files
            .iter()
            .filter(|m| predicate(m))
            .cloned()
            .collect();
        let first = matching.first()?.clone();
        for duplicate in matching.iter().skip(1) {
            let path = combine(&series.path, &duplicate.relative_path);
            tracing::debug!("Removing duplicate Metadata file: {path}");
            if path_not_equals(&duplicate.relative_path, &first.relative_path)
                && env.file_exists(&path).await
            {
                if let Err(e) = env.recycle_series_file(series, &path).await {
                    tracing::warn!("Unable to remove duplicate metadata file {path}: {e}");
                    continue;
                }
            }
            if let Err(e) = MetadataFile::delete_many(&env.ctx, &[duplicate.id]).await {
                tracing::warn!("Unable to delete duplicate metadata row: {e}");
            }
            self.files.retain(|f| f.id != duplicate.id);
        }
        Some(first)
    }
}

/// Upstream `CleanMetadataService.Clean`: rows of files gone from disk are
/// deleted.
pub async fn clean(env: &ExtrasEnv, series: &Series) -> ExtrasResult<()> {
    tracing::debug!(
        "Cleaning missing metadata files for series: {}",
        series.title
    );
    let files = MetadataFile::by_series(&env.ctx, series.id).await?;
    let mut missing = Vec::new();
    for f in files {
        if !env
            .file_exists(&combine(&series.path, &f.relative_path))
            .await
        {
            tracing::debug!("Deleting metadata file from database: {}", f.relative_path);
            missing.push(f.id);
        }
    }
    MetadataFile::delete_many(&env.ctx, &missing).await
}

/// `SaveMetadataFile`: writes and applies permissions.
async fn save_metadata_file(env: &ExtrasEnv, path: &str, contents: &str) -> ExtrasResult<()> {
    let (p, c) = (path.to_string(), contents.to_string());
    env.disk(move |d| d.write_all_text(&p, &c)).await?;
    env.set_file_permissions(path).await;
    Ok(())
}

/// Upstream `ProcessSeriesMetadata`.
async fn process_series_metadata(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    cx: &Arc<ConsumerContext>,
    series: &Series,
    existing: &mut Existing,
    reason: SeriesMetadataReason,
) -> ExtrasResult<Option<MetadataFile>> {
    let (c, x, s) = (consumer.clone(), cx.clone(), series.clone());
    let Some(result) = blocking(move || c.series_metadata(&x, &s, reason)).await? else {
        return Ok(None);
    };
    let hash = sha256_hex(&result.contents);
    let mut metadata = existing
        .find(env, series, |m| {
            m.metadata_type == MetadataType::SeriesMetadata
        })
        .await
        .unwrap_or_else(|| MetadataFile {
            series_id: series.id,
            consumer: consumer.implementation().to_string(),
            metadata_type: MetadataType::SeriesMetadata,
            ..Default::default()
        });

    if metadata.hash.as_deref() == Some(hash.as_str()) {
        if result.relative_path != metadata.relative_path {
            metadata.relative_path = result.relative_path;
            return Ok(Some(metadata));
        }
        return Ok(None);
    }

    let full_path = combine(&series.path, &result.relative_path);
    tracing::debug!("Writing Series Metadata to: {full_path}");
    save_metadata_file(env, &full_path, &result.contents).await?;

    metadata.hash = Some(hash);
    metadata.extension = get_extension(&full_path).to_string();
    metadata.relative_path = result.relative_path;
    Ok(Some(metadata))
}

/// Upstream `ProcessEpisodeMetadata`.
async fn process_episode_metadata(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    cx: &Arc<ConsumerContext>,
    series: &Series,
    file: &FileWithEpisodes,
    existing: &mut Existing,
) -> ExtrasResult<Option<MetadataFile>> {
    let (c, x, s, f) = (consumer.clone(), cx.clone(), series.clone(), file.clone());
    let Some(result) = blocking(move || c.episode_metadata(&x, &s, &f)).await? else {
        return Ok(None);
    };
    let full_path = combine(&series.path, &result.relative_path);

    rename_other_extra_file(env, series, &full_path).await;

    let file_id = file.file.id;
    let mut existing_metadata = existing
        .find(env, series, |m| {
            m.metadata_type == MetadataType::EpisodeMetadata && m.episode_file_id == Some(file_id)
        })
        .await;

    if let Some(m) = existing_metadata.as_mut() {
        let existing_full_path = combine(&series.path, &m.relative_path);
        if path_not_equals(&full_path, &existing_full_path) {
            let transfer = env.transfer.clone();
            let (from, to) = (existing_full_path, full_path.clone());
            crate::disk::blocking(move || {
                transfer.transfer_file(&from, &to, TransferMode::MOVE, false)
            })
            .await?;
            m.relative_path = result.relative_path.clone();
        }
    }

    let hash = sha256_hex(&result.contents);
    let mut metadata = existing_metadata.unwrap_or_else(|| MetadataFile {
        series_id: series.id,
        season_number: Some(file.file.season_number),
        episode_file_id: Some(file_id),
        consumer: consumer.implementation().to_string(),
        metadata_type: MetadataType::EpisodeMetadata,
        relative_path: result.relative_path.clone(),
        extension: get_extension(&full_path).to_string(),
        ..Default::default()
    });

    if metadata.hash.as_deref() == Some(hash.as_str()) {
        return Ok(None);
    }

    tracing::debug!("Writing Episode Metadata to: {full_path}");
    save_metadata_file(env, &full_path, &result.contents).await?;
    metadata.hash = Some(hash);
    Ok(Some(metadata))
}

/// Upstream `ProcessSeriesImages` / `ProcessSeasonImages` for one image.
async fn process_image(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    series: &Series,
    existing: &mut Existing,
    image: &ImageFileResult,
    metadata_type: MetadataType,
    season_number: Option<i32>,
) -> Option<MetadataFile> {
    let full_path = combine(&series.path, &image.relative_path);
    if env.file_exists(&full_path).await {
        tracing::debug!("Image already exists: {full_path}");
        return None;
    }

    rename_other_extra_file(env, series, &full_path).await;

    let relative = image.relative_path.clone();
    let metadata = existing
        .find(env, series, |m| {
            m.metadata_type == metadata_type
                && (season_number.is_none() || m.season_number == season_number)
                && m.relative_path == relative
        })
        .await
        .unwrap_or_else(|| MetadataFile {
            series_id: series.id,
            season_number,
            consumer: consumer.implementation().to_string(),
            metadata_type,
            relative_path: image.relative_path.clone(),
            extension: get_extension(&full_path).to_string(),
            ..Default::default()
        });

    download_image(env, series, image).await.then_some(metadata)
}

/// Upstream `ProcessEpisodeImages`.
async fn process_episode_images(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    cx: &Arc<ConsumerContext>,
    series: &Series,
    file: &FileWithEpisodes,
    existing: &mut Existing,
) -> ExtrasResult<Vec<MetadataFile>> {
    let (c, x, s, f) = (consumer.clone(), cx.clone(), series.clone(), file.clone());
    let images = blocking(move || c.episode_images(&x, &s, &f)).await?;
    let mut result = Vec::new();
    let file_id = file.file.id;

    for image in images {
        let full_path = combine(&series.path, &image.relative_path);
        if env.file_exists(&full_path).await {
            tracing::debug!("Episode image already exists: {full_path}");
            continue;
        }

        rename_other_extra_file(env, series, &full_path).await;

        let existing_metadata = existing
            .find(env, series, |m| {
                m.metadata_type == MetadataType::EpisodeImage && m.episode_file_id == Some(file_id)
            })
            .await;

        if let Some(mut m) = existing_metadata.clone() {
            let existing_full_path = combine(&series.path, &m.relative_path);
            if path_not_equals(&full_path, &existing_full_path) {
                let transfer = env.transfer.clone();
                let (from, to) = (existing_full_path, full_path.clone());
                crate::disk::blocking(move || {
                    transfer.transfer_file(&from, &to, TransferMode::MOVE, false)
                })
                .await?;
                m.relative_path = image.relative_path.clone();
                return Ok(vec![m]);
            }
        }

        let metadata = existing_metadata.unwrap_or_else(|| MetadataFile {
            series_id: series.id,
            season_number: Some(file.file.season_number),
            episode_file_id: Some(file_id),
            consumer: consumer.implementation().to_string(),
            metadata_type: MetadataType::EpisodeImage,
            relative_path: image.relative_path.clone(),
            extension: get_extension(&full_path).to_string(),
            ..Default::default()
        });

        if download_image(env, series, &image).await {
            result.push(metadata);
        }
    }
    Ok(result)
}

/// Upstream `DownloadImage`: fetches an http(s) URL or copies a local
/// file. Failures are logged; returns whether the image is now in place.
async fn download_image(env: &ExtrasEnv, series: &Series, image: &ImageFileResult) -> bool {
    let full_path = combine(&series.path, &image.relative_path);
    let outcome = if image.url.starts_with("http") {
        download_http(env, &image.url, &full_path).await
    } else {
        let (url, to) = (image.url.clone(), full_path.clone());
        env.disk(move |d| {
            if d.file_exists(&url) {
                d.copy_file(&url, &to, false).map(|_| true)
            } else {
                Ok(false)
            }
        })
        .await
        .map_err(ExtrasError::from)
    };
    match outcome {
        Ok(true) => {
            env.set_file_permissions(&full_path).await;
            true
        }
        Ok(false) => false,
        Err(e) => {
            tracing::warn!("Couldn't download image {} for {}. {e}", image.url, series);
            false
        }
    }
}

/// `HttpClient.DownloadFile`: to `<path>.part`, then renamed into place.
async fn download_http(env: &ExtrasEnv, url: &str, path: &str) -> ExtrasResult<bool> {
    let response = env
        .ctx
        .http()
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(ExtrasError::other)?;
    let bytes = response.bytes().await.map_err(ExtrasError::other)?;
    let part = format!("{path}.part");
    if let Err(e) = tokio::fs::write(&part, &bytes).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(ExtrasError::other(format!("write {part}: {e}")));
    }
    if let Err(e) = tokio::fs::rename(&part, path).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(ExtrasError::other(format!("rename {part}: {e}")));
    }
    Ok(true)
}

fn log_err<T>(what: &str, result: ExtrasResult<T>) -> Option<T> {
    match result {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!("Unable to write {what}: {e}");
            None
        }
    }
}

async fn series_images(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    cx: &Arc<ConsumerContext>,
    series: &Series,
    existing: &mut Existing,
) -> Vec<MetadataFile> {
    let (c, x, s) = (consumer.clone(), cx.clone(), series.clone());
    let images = match blocking(move || c.series_images(&x, &s)).await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("Unable to list series images: {e}");
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for image in images {
        if let Some(m) = process_image(
            env,
            consumer,
            series,
            existing,
            &image,
            MetadataType::SeriesImage,
            None,
        )
        .await
        {
            out.push(m);
        }
    }
    out
}

async fn season_images(
    env: &ExtrasEnv,
    consumer: &Arc<dyn MetadataConsumer>,
    cx: &Arc<ConsumerContext>,
    series: &Series,
    existing: &mut Existing,
) -> Vec<MetadataFile> {
    let mut out = Vec::new();
    for season in &series.seasons {
        let (c, x, s, se) = (consumer.clone(), cx.clone(), series.clone(), season.clone());
        let images = match blocking(move || c.season_images(&x, &s, &se)).await {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!("Unable to list season images: {e}");
                continue;
            }
        };
        for image in images {
            if let Some(m) = process_image(
                env,
                consumer,
                series,
                existing,
                &image,
                MetadataType::SeasonImage,
                Some(season.season_number),
            )
            .await
            {
                out.push(m);
            }
        }
    }
    out
}

/// Cleans the series' rows and loads the remaining ones. Upstream loads
/// them before cleaning, so a deleted file whose contents did not change
/// is only rewritten on the next run; loading after makes it immediate.
async fn prepare(env: &ExtrasEnv, series: &Series) -> ExtrasResult<Option<Vec<MetadataFile>>> {
    clean(env, series).await?;
    let metadata_files = MetadataFile::by_series(&env.ctx, series.id).await?;
    if !env.folder_exists(&series.path).await {
        tracing::info!("Series folder does not exist, skipping metadata creation");
        return Ok(None);
    }
    Ok(Some(metadata_files))
}

/// Upstream `MetadataService.CreateAfterMediaCoverUpdate`.
pub async fn create_after_media_cover_update(
    env: &ExtrasEnv,
    series: &Series,
) -> ExtrasResult<Vec<MetadataFile>> {
    let Some(metadata_files) = prepare(env, series).await? else {
        return Ok(Vec::new());
    };
    let cx = Arc::new(ConsumerContext::load(env, series).await?);
    let mut files = Vec::new();
    for consumer in defined_consumers(&env.ctx, true).await? {
        let mut existing = Existing::of(&metadata_files, consumer.as_ref());
        files.extend(series_images(env, &consumer, &cx, series, &mut existing).await);
    }
    upsert(&env.ctx, &mut files).await?;
    Ok(files)
}

/// Upstream `MetadataService.CreateAfterSeriesScan`.
pub async fn create_after_series_scan(
    env: &ExtrasEnv,
    series: &Series,
    episode_files: &[FileWithEpisodes],
) -> ExtrasResult<Vec<MetadataFile>> {
    let Some(metadata_files) = prepare(env, series).await? else {
        return Ok(Vec::new());
    };
    let cx = Arc::new(ConsumerContext::load(env, series).await?);
    let mut files = Vec::new();
    for consumer in defined_consumers(&env.ctx, true).await? {
        let mut existing = Existing::of(&metadata_files, consumer.as_ref());
        let reason = SeriesMetadataReason::Scan;
        let r = process_series_metadata(env, &consumer, &cx, series, &mut existing, reason).await;
        files.extend(log_err("series metadata", r).flatten());
        files.extend(series_images(env, &consumer, &cx, series, &mut existing).await);
        files.extend(season_images(env, &consumer, &cx, series, &mut existing).await);
        for file in episode_files {
            let r =
                process_episode_metadata(env, &consumer, &cx, series, file, &mut existing).await;
            files.extend(log_err("episode metadata", r).flatten());
            let r = process_episode_images(env, &consumer, &cx, series, file, &mut existing).await;
            files.extend(log_err("episode images", r).unwrap_or_default());
        }
    }
    upsert(&env.ctx, &mut files).await?;
    Ok(files)
}

/// Upstream `MetadataService.CreateAfterEpisodesImported`.
pub async fn create_after_episodes_imported(
    env: &ExtrasEnv,
    series: &Series,
) -> ExtrasResult<Vec<MetadataFile>> {
    let Some(metadata_files) = prepare(env, series).await? else {
        return Ok(Vec::new());
    };
    let cx = Arc::new(ConsumerContext::load(env, series).await?);
    let mut files = Vec::new();
    for consumer in defined_consumers(&env.ctx, true).await? {
        let mut existing = Existing::of(&metadata_files, consumer.as_ref());
        let reason = SeriesMetadataReason::EpisodesImported;
        let r = process_series_metadata(env, &consumer, &cx, series, &mut existing, reason).await;
        files.extend(log_err("series metadata", r).flatten());
    }
    upsert(&env.ctx, &mut files).await?;
    Ok(files)
}

/// Upstream `MetadataService.CreateAfterEpisodeImport`.
pub async fn create_after_episode_import(
    env: &ExtrasEnv,
    series: &Series,
    file: &FileWithEpisodes,
) -> ExtrasResult<Vec<MetadataFile>> {
    let consumers = defined_consumers(&env.ctx, true).await?;
    if consumers.is_empty() {
        return Ok(Vec::new());
    }
    let cx = Arc::new(ConsumerContext::load(env, series).await?);
    let mut files = Vec::new();
    for consumer in consumers {
        let mut existing = Existing { files: Vec::new() };
        let r = process_episode_metadata(env, &consumer, &cx, series, file, &mut existing).await;
        files.extend(log_err("episode metadata", r).flatten());
        let r = process_episode_images(env, &consumer, &cx, series, file, &mut existing).await;
        files.extend(log_err("episode images", r).unwrap_or_default());
    }
    upsert(&env.ctx, &mut files).await?;
    Ok(files)
}

/// Upstream `MetadataService.CreateAfterEpisodeFolder`.
pub async fn create_after_episode_folder(
    env: &ExtrasEnv,
    series: &Series,
    series_folder: Option<&str>,
    season_folder: Option<&str>,
) -> ExtrasResult<Vec<MetadataFile>> {
    let series_folder = series_folder.filter(|f| !f.trim().is_empty());
    let season_folder = season_folder.filter(|f| !f.trim().is_empty());
    if series_folder.is_none() && season_folder.is_none() {
        return Ok(Vec::new());
    }
    let metadata_files = MetadataFile::by_series(&env.ctx, series.id).await?;
    let cx = Arc::new(ConsumerContext::load(env, series).await?);
    let mut files = Vec::new();
    for consumer in defined_consumers(&env.ctx, true).await? {
        let mut existing = Existing::of(&metadata_files, consumer.as_ref());
        if series_folder.is_some() {
            let reason = SeriesMetadataReason::EpisodeFolderCreated;
            let r =
                process_series_metadata(env, &consumer, &cx, series, &mut existing, reason).await;
            files.extend(log_err("series metadata", r).flatten());
            files.extend(series_images(env, &consumer, &cx, series, &mut existing).await);
        }
        if season_folder.is_some() {
            files.extend(season_images(env, &consumer, &cx, series, &mut existing).await);
        }
    }
    upsert(&env.ctx, &mut files).await?;
    Ok(files)
}

/// Upstream `MetadataService.MoveFilesAfterRename`: every defined consumer
/// (enabled or not) renames its episode files' metadata.
pub async fn move_files_after_rename(
    env: &ExtrasEnv,
    series: &Series,
    episode_files: &[FileWithEpisodes],
) -> ExtrasResult<Vec<MetadataFile>> {
    let metadata_files = MetadataFile::by_series(&env.ctx, series.id).await?;
    let mut moved = Vec::new();
    for consumer in defined_consumers(&env.ctx, false).await? {
        for file in episode_files {
            for metadata in metadata_files.iter().filter(|m| {
                m.consumer == consumer.implementation() && m.episode_file_id == Some(file.file.id)
            }) {
                let new_file_name =
                    consumer.filename_after_move_with_episodes(series, file, metadata);
                let existing_file_name = combine(&series.path, &metadata.relative_path);
                if path_equals(&new_file_name, &existing_file_name) {
                    continue;
                }
                let (from, to) = (existing_file_name.clone(), new_file_name.clone());
                match env.disk(move |d| d.move_file(&from, &to, false)).await {
                    Ok(()) => {
                        match crate::disk::path_ext::get_relative_path(&series.path, &new_file_name)
                        {
                            Ok(relative) => {
                                let mut m = metadata.clone();
                                m.relative_path = relative;
                                moved.push(m);
                            }
                            Err(e) => tracing::warn!(
                                "Unable to move metadata file after rename: {existing_file_name}: {e}"
                            ),
                        }
                    }
                    Err(e) => tracing::warn!(
                        "Unable to move metadata file after rename: {existing_file_name}: {e}"
                    ),
                }
            }
        }
    }
    upsert(&env.ctx, &mut moved).await?;
    Ok(moved)
}

/// Upstream `ExistingMetadataImporter.ProcessFiles`.
pub async fn process_existing(
    env: &ExtrasEnv,
    import_env: &ImportEnv,
    series: &Series,
    files_on_disk: &[String],
    imported_files: &[String],
    file_name_before_rename: Option<&str>,
) -> ExtrasResult<Vec<MetadataFile>> {
    tracing::debug!("Looking for existing metadata in {}", series.path);
    let filter = filter_and_clean::<MetadataFile>(
        &env.ctx,
        series,
        files_on_disk,
        imported_files,
        file_name_before_rename.is_some(),
    )
    .await?;
    let consumers = all_consumers();

    let mut metadata_files = Vec::new();
    for possible in &filter.files_on_disk {
        // Don't process files that have known Subtitle file extensions
        if is_subtitle_extension(get_extension(possible)) {
            continue;
        }
        for consumer in &consumers {
            let (c, d, s, p) = (
                consumer.clone(),
                env.disk.clone(),
                series.clone(),
                possible.clone(),
            );
            let Some(mut metadata) =
                blocking(move || c.find_metadata_file(d.as_ref(), &s, &p)).await?
            else {
                continue;
            };
            if matches!(
                metadata.metadata_type,
                MetadataType::EpisodeImage | MetadataType::EpisodeMetadata
            ) {
                let Some(Augmented {
                    season_number,
                    episode_file_id,
                }) = augment_extra(import_env, series, possible, None, "Extra").await
                else {
                    continue;
                };
                metadata.season_number = Some(season_number);
                metadata.episode_file_id = Some(episode_file_id);
            }
            metadata.id = ExtraFileId(0);
            metadata.extension = get_extension(possible).to_string();
            metadata_files.push(metadata);
        }
    }

    tracing::info!("Found {} existing metadata files", metadata_files.len());
    upsert(&env.ctx, &mut metadata_files).await?;

    let mut all = metadata_files;
    all.extend(filter.previously_imported);
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_extension_as_dotnet() {
        assert_eq!(
            change_extension("/tv/S/Season 1/E.mkv", "nfo"),
            "/tv/S/Season 1/E.nfo"
        );
        assert_eq!(change_extension("/tv/S.x/E", "nfo"), "/tv/S.x/E.nfo");
        assert_eq!(change_extension("Season 1/E.mkv", ""), "Season 1/E.");
    }

    #[test]
    fn settings_are_read_case_insensitively_with_defaults() {
        let v = serde_json::json!({ "SeriesMetadata": false, "episodeImages": true });
        assert!(!setting(&v, "seriesMetadata", true));
        assert!(setting(&v, "episodeImages", false));
        assert!(setting(&v, "seasonImages", true));
        assert!(!setting(&Value::Null, "x", false));
    }
}
