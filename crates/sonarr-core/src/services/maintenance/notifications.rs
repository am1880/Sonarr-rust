//! Notification dispatch (upstream `Notifications/NotificationService.cs`).
//!
//! # API for the other areas
//!
//! Build a dispatcher with [`NotificationDispatcher::new`]`(&ctx)` and call
//! the function for the event, with domain data. Every function picks the
//! connections enabled for the event (`On*` flags, implementation support,
//! not blocked by failures), applies the series tag rule (a connection
//! without tags gets everything, one with tags only series sharing a tag),
//! builds the `sonarr_notify` message as upstream does (message text,
//! series / episode / file summaries with tag labels and root folder),
//! sends it, and records success or failure in `NotificationStatus`. A
//! failing connection is logged and never stops the others; nothing is
//! returned. Call [`NotificationDispatcher::process_queue`] after the batch
//! operations upstream ends with one (downloads processed, rename
//! completed, delete completed); health runs call it themselves.
//!
//! | Upstream event | Function | Input |
//! |---|---|---|
//! | `EpisodeGrabbedEvent` | [`on_grab`](NotificationDispatcher::on_grab) | [`GrabInput`] |
//! | `EpisodeImportedEvent` | [`on_download`](NotificationDispatcher::on_download) | [`DownloadInput`] (upgrades: non-empty `old_files`) |
//! | `DownloadCompletedEvent` / `UntrackedDownloadCompletedEvent` | [`on_import_complete`](NotificationDispatcher::on_import_complete) | [`ImportCompleteInput`] |
//! | `SeriesRenamedEvent` | [`on_rename`](NotificationDispatcher::on_rename) | [`RenameInput`] |
//! | `SeriesAddCompletedEvent` | [`on_series_add`](NotificationDispatcher::on_series_add) | [`Series`] |
//! | `SeriesDeletedEvent` | [`on_series_delete`](NotificationDispatcher::on_series_delete) | [`SeriesDeleteInput`] |
//! | `EpisodeFileDeletedEvent` | [`on_episode_file_delete`](NotificationDispatcher::on_episode_file_delete) | [`EpisodeFileDeleteInput`] |
//! | `HealthCheckFailedEvent` | [`on_health_issue`](NotificationDispatcher::on_health_issue) | [`HealthCheck`] (sent by the health service) |
//! | `HealthCheckRestoredEvent` | [`on_health_restored`](NotificationDispatcher::on_health_restored) | [`HealthCheck`] (sent by the health service) |
//! | `UpdateInstalledEvent` | [`on_application_update`](NotificationDispatcher::on_application_update) | [`ApplicationUpdateInput`] |
//! | `ManualInteractionRequiredEvent` | [`on_manual_interaction_required`](NotificationDispatcher::on_manual_interaction_required) | [`ManualInteractionInput`] |
//!
//! Episodes passed in must belong to the series; the series must carry its
//! stored `tags` (ids) and `path`.
//!
//! # Raising events
//!
//! The areas that raise the events do not call the dispatcher inline:
//! they hand the work to [`dispatch_in_background`] once their database
//! work is done, so a slow or failing connection never delays or fails the
//! grab, import, rename or delete that raised it. Background work runs in
//! the order it was queued (one event's messages, then its
//! `process_queue`, then the next event's). [`raise_health_event`] does the
//! same for the health events the event bus does not carry, and
//! [`wait_for_background_notifications`] waits until everything queued so
//! far has been sent (tests, shutdown).

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use sonarr_db::repositories::profiles::TagRepository;
use sonarr_notify::{
    ApplicationUpdateMessage, CustomFormatInfo, DeleteMediaFileReason as NotifyDeleteReason,
    DownloadClientSummary, DownloadMessage, DownloadStatusMessage, EpisodeDeleteMessage,
    EpisodeFileInfo, EpisodeInfo, GrabMessage, GrabbedReleaseSummary, HealthCheck,
    HealthCheckResult, ImageInfo, ImageType, ImportCompleteMessage, LanguageInfo,
    ManualInteractionRequiredMessage, MediaInfoSummary, Notification, NotificationEvent,
    NotifyError, QualityInfo, RatingsInfo, ReleaseSummary, RenameMessage, RenamedEpisodeFileInfo,
    SeriesAddMessage, SeriesDeleteMessage, SeriesInfo, SeriesType as NotifySeriesType,
};
use sonarr_parser::{IndexerFlags, Language, ParsedEpisodeInfo, QualityModel, ReleaseType};

use crate::app::AppContext;
use crate::models::{
    CustomFormat, DeletedEpisodeFile, Episode, EpisodeFile, GrabbedReleaseInfo, LocalEpisode,
    MediaCoverType, RemoteEpisode, Series, SeriesType,
};
use crate::services::providers::{
    LiveNotification, NotificationExtra, NotificationService, ProviderStatusService,
};
use crate::services::series::stores::best_root_folder;
use crate::tv::episode_service::DeleteMediaFileReason;

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// The download client an event relates to (upstream
/// `DownloadClientItemClientInfo` name / type).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadClientRef {
    /// The user's name for the client.
    pub name: String,
    /// Implementation name, e.g. `"SABnzbd"`.
    pub type_name: String,
}

/// `EpisodeGrabbedEvent`.
#[derive(Debug, Clone, Default)]
pub struct GrabInput {
    /// With `series`, `episodes`, `parsed_episode_info` (quality, release
    /// group), `custom_formats` / `custom_format_score` and `languages`.
    pub remote_episode: RemoteEpisode,
    pub download_client: Option<DownloadClientRef>,
    pub download_id: Option<String>,
}

/// `EpisodeImportedEvent`.
#[derive(Debug, Clone, Default)]
pub struct DownloadInput {
    /// The imported file's `LocalEpisode` (series, episodes, quality, path,
    /// custom formats, grabbed release).
    pub episode_info: LocalEpisode,
    pub imported_file: EpisodeFile,
    /// Files this import replaced; non-empty makes it an upgrade.
    pub old_files: Vec<DeletedEpisodeFile>,
    /// Upstream `NewDownload`: `false` (e.g. a manual import of an existing
    /// file) sends nothing.
    pub new_download: bool,
    pub download_client: Option<DownloadClientRef>,
    pub download_id: Option<String>,
}

/// `DownloadCompletedEvent` (tracked download) or
/// `UntrackedDownloadCompletedEvent`.
#[derive(Debug, Clone, Default)]
pub struct ImportCompleteInput {
    pub series: Series,
    pub episodes: Vec<Episode>,
    pub episode_files: Vec<EpisodeFile>,
    pub parsed_episode_info: ParsedEpisodeInfo,
    pub download_client: Option<DownloadClientRef>,
    pub download_id: Option<String>,
    pub release: Option<GrabbedReleaseInfo>,
    /// The download's output path (tracked) or the imported folder
    /// (untracked).
    pub source_path: Option<String>,
    /// Untracked imports only: the parsed release title.
    pub source_title: Option<String>,
}

/// A renamed file (`RenamedEpisodeFile`).
#[derive(Debug, Clone, Default)]
pub struct RenamedFile {
    pub episode_file: EpisodeFile,
    pub previous_path: String,
    pub previous_relative_path: String,
}

/// `SeriesRenamedEvent`.
#[derive(Debug, Clone, Default)]
pub struct RenameInput {
    pub series: Series,
    pub renamed_files: Vec<RenamedFile>,
    /// The series' episodes (to fill each file's episode ids).
    pub episodes: Vec<Episode>,
}

/// `SeriesDeletedEvent`.
#[derive(Debug, Clone, Default)]
pub struct SeriesDeleteInput {
    pub series: Vec<Series>,
    pub delete_files: bool,
}

/// `EpisodeFileDeletedEvent`.
#[derive(Debug, Clone)]
pub struct EpisodeFileDeleteInput {
    pub series: Series,
    /// The file's episodes; with none nothing is sent (upstream skips files
    /// whose episodes were removed).
    pub episodes: Vec<Episode>,
    pub episode_file: EpisodeFile,
    pub reason: DeleteMediaFileReason,
}

/// `UpdateInstalledEvent`.
#[derive(Debug, Clone, Default)]
pub struct ApplicationUpdateInput {
    pub previous_version: String,
    pub new_version: String,
}

/// The tracked download of a manual-interaction event.
#[derive(Debug, Clone, Default)]
pub struct TrackedDownloadInput {
    pub download_client: Option<DownloadClientRef>,
    pub download_id: Option<String>,
    /// Title of the item in the download client.
    pub title: String,
    /// Bytes.
    pub size: i64,
    pub indexer: Option<String>,
    /// `TrackedDownloadStatus` camelCase name: `ok`, `warning`, `error`.
    pub status: String,
    pub status_messages: Vec<DownloadStatusMessage>,
}

/// `ManualInteractionRequiredEvent`.
#[derive(Debug, Clone, Default)]
pub struct ManualInteractionInput {
    /// `None` when the download could not be matched to a series.
    pub remote_episode: Option<RemoteEpisode>,
    pub download: TrackedDownloadInput,
    pub release: Option<GrabbedReleaseInfo>,
}

// ---------------------------------------------------------------------------
// Message texts (`GetMessage`, `GetFullSeasonMessage`, `GetQualityString`)
// ---------------------------------------------------------------------------

/// `GetQualityString`: the quality name plus ` Proper` (or ` v2` for anime)
/// for revisions above 1.
pub fn quality_string(series: &Series, quality: &QualityModel) -> String {
    let mut s = quality.quality.name.to_string();
    if quality.revision.version > 1 {
        if series.series_type == SeriesType::Anime {
            s.push_str(&format!(" v{}", quality.revision.version));
        } else {
            s.push_str(" Proper");
        }
    }
    s
}

/// `GetMessage`: `Title - 1x02x03 - Ep One + Ep Two [Quality]`, or for
/// daily series `Title - 2024-01-31 - Episode [Quality]`.
pub fn episode_message(series: &Series, episodes: &[Episode], quality: &QualityModel) -> String {
    let quality = quality_string(series, quality);
    let Some(first) = episodes.first() else {
        return format!("{} [{quality}]", series.title);
    };
    if series.series_type == SeriesType::Daily {
        return format!(
            "{} - {} - {} [{quality}]",
            series.title,
            first.air_date.as_deref().unwrap_or_default(),
            first.title
        );
    }
    let numbers: String = episodes
        .iter()
        .map(|e| format!("x{:02}", e.episode_number))
        .collect();
    let titles: Vec<&str> = episodes.iter().map(|e| e.title.as_str()).collect();
    format!(
        "{} - {}{} - {} [{quality}]",
        series.title,
        first.season_number,
        numbers,
        titles.join(" + ")
    )
}

/// `GetFullSeasonMessage`: `Title - Season 1 [Quality]`.
pub fn full_season_message(series: &Series, season_number: i32, quality: &QualityModel) -> String {
    format!(
        "{} - Season {} [{}]",
        series.title,
        season_number,
        quality_string(series, quality)
    )
}

/// `PathExtensions.GetLongestCommonPath`.
pub fn longest_common_path(paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    let mut length = first.len();
    for path in &paths[1..] {
        length = length.min(path.len());
        if let Some(i) = first
            .bytes()
            .zip(path.bytes())
            .take(length)
            .position(|(a, b)| a != b)
        {
            length = i;
        }
    }
    let prefix = first.get(..length)?;
    let last = prefix.rfind(['/', '\\'])?;
    Some(prefix[..last].to_string())
}

// ---------------------------------------------------------------------------
// Summaries
// ---------------------------------------------------------------------------

fn camel_name<T: serde::Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
}

fn release_type_name(t: ReleaseType) -> Option<String> {
    (t != ReleaseType::Unknown)
        .then(|| camel_name(&t))
        .flatten()
}

fn flag_names(flags: IndexerFlags) -> Vec<String> {
    flags.names().into_iter().map(str::to_string).collect()
}

fn language_info(l: &Language) -> LanguageInfo {
    LanguageInfo {
        id: l.id,
        name: l.name.to_string(),
    }
}

/// A quality as notifications carry it.
pub fn quality_info(q: &QualityModel) -> QualityInfo {
    QualityInfo {
        name: q.quality.name.to_string(),
        version: q.revision.version,
        real: q.revision.real,
        resolution: q.quality.resolution,
        source: camel_name(&q.quality.source),
    }
}

fn custom_formats(formats: &[CustomFormat]) -> Vec<CustomFormatInfo> {
    formats
        .iter()
        .map(|f| CustomFormatInfo {
            id: f.id.get(),
            name: f.name.clone(),
        })
        .collect()
}

fn image_type(t: MediaCoverType) -> ImageType {
    match t {
        MediaCoverType::Unknown => ImageType::Unknown,
        MediaCoverType::Poster => ImageType::Poster,
        MediaCoverType::Banner => ImageType::Banner,
        MediaCoverType::Fanart => ImageType::Fanart,
        MediaCoverType::Screenshot => ImageType::Screenshot,
        MediaCoverType::Headshot => ImageType::Headshot,
        MediaCoverType::Clearlogo => ImageType::Clearlogo,
    }
}

/// A series as notifications carry it, with its tag labels and root
/// folder already resolved.
pub fn series_info(
    series: &Series,
    tag_labels: Vec<String>,
    root_folder: Option<String>,
) -> SeriesInfo {
    SeriesInfo {
        id: series.id.get(),
        title: series.title.clone(),
        title_slug: series.title_slug.clone(),
        path: series.path.clone(),
        tvdb_id: series.tvdb_id,
        tv_maze_id: series.tv_maze_id,
        tmdb_id: series.tmdb_id,
        tv_rage_id: series.tv_rage_id,
        imdb_id: series.imdb_id.clone(),
        mal_ids: series.mal_ids.iter().copied().collect(),
        ani_list_ids: series.ani_list_ids.iter().copied().collect(),
        series_type: match series.series_type {
            SeriesType::Standard => NotifySeriesType::Standard,
            SeriesType::Daily => NotifySeriesType::Daily,
            SeriesType::Anime => NotifySeriesType::Anime,
        },
        year: series.year,
        overview: series.overview.clone(),
        network: series.network.clone(),
        genres: series.genres.clone(),
        images: series
            .images
            .iter()
            .map(|i| ImageInfo {
                cover_type: image_type(i.cover_type),
                url: i.url.clone(),
                remote_url: i.remote_url.clone(),
            })
            .collect(),
        tags: tag_labels,
        original_language: Some(language_info(&series.original_language)),
        original_country: series.original_country.clone(),
        ratings: RatingsInfo {
            votes: series.ratings.votes,
            value: series.ratings.value,
        },
        root_folder_path: root_folder,
    }
}

/// An episode as notifications carry it.
pub fn episode_info(e: &Episode) -> EpisodeInfo {
    EpisodeInfo {
        id: e.id.get(),
        series_id: e.series_id.get(),
        tvdb_id: e.tvdb_id,
        season_number: e.season_number,
        episode_number: e.episode_number,
        absolute_episode_number: e.absolute_episode_number,
        title: e.title.clone(),
        overview: e.overview.clone(),
        air_date: e.air_date.clone(),
        air_date_utc: e.air_date_utc,
        finale_type: e.finale_type.clone(),
    }
}

fn media_info_summary(m: &crate::models::MediaInfo) -> MediaInfoSummary {
    use crate::naming::media_info_format as fmt;
    let mut audio_languages: Vec<String> = Vec::new();
    for l in m.audio_streams.iter().filter_map(|s| s.language.clone()) {
        if !audio_languages.contains(&l) {
            audio_languages.push(l);
        }
    }
    let mut subtitles: Vec<String> = Vec::new();
    for l in m.subtitle_streams.iter().filter_map(|s| s.language.clone()) {
        if !subtitles.contains(&l) {
            subtitles.push(l);
        }
    }
    MediaInfoSummary {
        audio_channels: fmt::format_audio_channels(m.primary_audio_stream()),
        audio_codec: Some(fmt::format_audio_codec(m.primary_audio_stream(), "")),
        audio_languages,
        height: m.height,
        width: m.width,
        subtitles,
        video_codec: Some(fmt::format_video_codec(Some(m), None)),
        video_dynamic_range: Some(fmt::format_video_dynamic_range(m)),
        video_dynamic_range_type: Some(fmt::format_video_dynamic_range_type(m)),
        scan_type: m.scan_type.clone(),
        video_hdr_format: Some(format!("{:?}", m.video_hdr_format)),
    }
}

/// An episode file as notifications carry it; `episodes` fills its
/// episode ids.
pub fn episode_file_info(
    file: &EpisodeFile,
    series: &Series,
    episodes: &[Episode],
) -> EpisodeFileInfo {
    let path = file.path.clone().unwrap_or_else(|| {
        if series.path.is_empty() {
            file.relative_path.clone()
        } else {
            format!(
                "{}/{}",
                series.path.trim_end_matches('/'),
                file.relative_path
            )
        }
    });
    EpisodeFileInfo {
        id: file.id.get(),
        relative_path: file.relative_path.clone(),
        path,
        quality: quality_info(&file.quality),
        release_group: file.release_group.clone(),
        scene_name: file.scene_name.clone(),
        size: file.size,
        date_added: Some(file.date_added),
        languages: file.languages.iter().map(language_info).collect(),
        media_info: file.media_info.as_ref().map(media_info_summary),
        indexer_flags: flag_names(file.indexer_flags),
        episode_ids: episodes
            .iter()
            .filter(|e| e.episode_file_id == file.id)
            .map(|e| e.id.get())
            .collect(),
        release_type: release_type_name(file.release_type),
        source_path: file.original_file_path.clone(),
        recycle_bin_path: None,
    }
}

fn grabbed_release(r: &GrabbedReleaseInfo) -> GrabbedReleaseSummary {
    GrabbedReleaseSummary {
        release_title: r.title.clone(),
        indexer: r.indexer.clone(),
        size: Some(r.size),
        indexer_flags: flag_names(r.indexer_flags),
        release_type: release_type_name(r.release_type),
        custom_formats: Vec::new(),
        custom_format_score: 0,
    }
}

fn release_summary(remote: &RemoteEpisode) -> ReleaseSummary {
    let parsed = &remote.parsed_episode_info;
    ReleaseSummary {
        release_title: remote.release.title.clone(),
        indexer: remote.release.indexer.clone(),
        size: remote.release.size,
        quality: quality_info(&parsed.quality),
        release_group: parsed.release_group.clone(),
        custom_formats: custom_formats(&remote.custom_formats),
        custom_format_score: remote.custom_format_score,
        languages: remote.languages.iter().map(language_info).collect(),
        indexer_flags: flag_names(remote.release.indexer_flags),
        release_type: release_type_name(parsed.release_type()),
        info_url: remote.release.info_url.clone(),
        publish_date: Some(remote.release.publish_date),
        seeders: remote.release.seeders,
        peers: remote.release.peers,
    }
}

fn client_summary(c: &Option<DownloadClientRef>) -> Option<DownloadClientSummary> {
    c.as_ref().map(|c| DownloadClientSummary {
        name: c.name.clone(),
        type_name: c.type_name.clone(),
    })
}

fn delete_reason(r: DeleteMediaFileReason) -> NotifyDeleteReason {
    match r {
        DeleteMediaFileReason::MissingFromDisk => NotifyDeleteReason::MissingFromDisk,
        DeleteMediaFileReason::Manual => NotifyDeleteReason::Manual,
        DeleteMediaFileReason::Upgrade => NotifyDeleteReason::Upgrade,
        DeleteMediaFileReason::NoLinkedEpisodes => NotifyDeleteReason::NoLinkedEpisodes,
        DeleteMediaFileReason::ManualOverride => NotifyDeleteReason::ManualOverride,
    }
}

/// `SeriesDeleteMessage` texts.
pub fn series_delete_texts(title: &str, delete_files: bool) -> (String, String) {
    let deleted = if delete_files {
        "Series removed and all files were deleted"
    } else {
        "Series removed, files were not deleted"
    };
    (format!("{title} - {deleted}"), deleted.to_string())
}

/// `ShouldHandleHealthFailure`.
pub fn should_handle_health_failure(check: &HealthCheck, include_warnings: bool) -> bool {
    match check.kind {
        HealthCheckResult::Error => true,
        HealthCheckResult::Warning => include_warnings,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Connection selection
// ---------------------------------------------------------------------------

/// Where the dispatcher gets its connections.
#[async_trait]
pub trait NotificationSource: Send + Sync {
    /// Upstream `On<Event>Enabled()`: connections enabled for `event`
    /// (blocked ones filtered), regardless of tags.
    async fn enabled(&self, ctx: &AppContext, event: NotificationEvent) -> Vec<LiveNotification>;

    /// Upstream `GetAvailableProviders()` (for `ProcessQueue`).
    async fn available(&self, ctx: &AppContext) -> Vec<LiveNotification>;
}

/// The configured connections (the `Notifications` table).
pub struct ConfiguredNotifications;

fn service(ctx: &AppContext) -> NotificationService {
    NotificationService::new(ctx).with_instance_name(super::host::identity(ctx).instance_name)
}

#[async_trait]
impl NotificationSource for ConfiguredNotifications {
    async fn enabled(&self, ctx: &AppContext, event: NotificationEvent) -> Vec<LiveNotification> {
        match service(ctx).enabled_for(event, true, None).await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Unable to load notifications: {e}");
                Vec::new()
            }
        }
    }

    async fn available(&self, ctx: &AppContext) -> Vec<LiveNotification> {
        let svc = service(ctx);
        let mut out = Vec::new();
        for d in svc.all().await.unwrap_or_default() {
            if !NotificationService::is_enabled(&d) {
                continue;
            }
            if let Ok(n) = svc.instance(&d).await {
                if n.validate_settings().is_ok() {
                    out.push(LiveNotification {
                        definition: d,
                        notification: n,
                    });
                }
            }
        }
        out
    }
}

type Sent = Pin<Box<dyn Future<Output = Result<(), NotifyError>> + Send>>;

/// Sends one message to the connections enabled for its event.
pub struct NotificationDispatcher {
    ctx: AppContext,
    source: Arc<dyn NotificationSource>,
}

impl NotificationDispatcher {
    /// Over the configured connections.
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            source: Arc::new(ConfiguredNotifications),
        }
    }

    /// Over another source of connections (tests).
    pub fn with_source(mut self, source: Arc<dyn NotificationSource>) -> Self {
        self.source = source;
        self
    }

    async fn tag_labels(&self, series: &Series) -> Vec<String> {
        if series.tags.is_empty() {
            return Vec::new();
        }
        let tags = TagRepository::new(self.ctx.main_db().pool())
            .all()
            .await
            .unwrap_or_default();
        series
            .tags
            .iter()
            .filter_map(|id| tags.iter().find(|t| t.id == id.get()))
            .map(|t| t.label.clone())
            .collect()
    }

    async fn root_folder(&self, series: &Series) -> Option<String> {
        if let Some(r) = series.root_folder_path.clone().filter(|r| !r.is_empty()) {
            return Some(r);
        }
        let roots: Vec<String> =
            crate::services::series::root_folders::RootFolderService::new(&self.ctx)
                .all()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.path)
                .collect();
        best_root_folder(&roots, &series.path)
    }

    /// The series summary with tag labels and root folder.
    ///
    /// Like upstream's `WebhookBase.GetSeries` (`ConvertToLocalUrls`), each
    /// image's `url` is the local `/MediaCover/...` URL; providers that
    /// link to artwork use `remote_url`.
    pub async fn series_summary(&self, series: &Series) -> SeriesInfo {
        let labels = self.tag_labels(series).await;
        let root = self.root_folder(series).await;
        let mut covers = series.images.clone();
        let url_base = super::host::identity(&self.ctx).url_base;
        crate::services::series::media_covers::convert_to_local_urls(
            &self.ctx,
            &url_base,
            series.id.get(),
            &mut covers,
        )
        .await;
        let mut info = series_info(series, labels, root);
        for (image, cover) in info.images.iter_mut().zip(&covers) {
            image.url = cover.url.clone();
        }
        info
    }

    /// Sends `message` with `call` to every connection enabled for `event`
    /// that passes the tag rule (`series_tags`, `None` = no tag rule) and
    /// `extra` (the per-definition flags upstream checks inline).
    async fn send<M: Send + Sync + 'static>(
        &self,
        event: NotificationEvent,
        label: &'static str,
        series_tags: Option<BTreeSet<i32>>,
        extra: impl Fn(&NotificationExtra) -> bool,
        message: Arc<M>,
        call: fn(Arc<dyn Notification>, Arc<M>) -> Sent,
    ) {
        let status = ProviderStatusService::notifications(&self.ctx);
        for live in self.source.enabled(&self.ctx, event).await {
            let d = &live.definition;
            if let Some(tags) = &series_tags {
                if !crate::services::providers::tags_match(&d.tags, tags) {
                    tracing::debug!(
                        "{} does not have any intersecting tags with the series. Notification will not be sent.",
                        d.name
                    );
                    continue;
                }
            }
            if !extra(&d.extra) {
                continue;
            }
            match call(live.notification.clone(), message.clone()).await {
                Ok(()) => {
                    if let Err(e) = status.record_success(d.id).await {
                        tracing::debug!("Unable to record notification success: {e}");
                    }
                    self.store_settings(&live).await;
                }
                Err(e) => {
                    if let Err(e) = status.record_failure(d.id, None).await {
                        tracing::debug!("Unable to record notification failure: {e}");
                    }
                    tracing::warn!("Unable to send {label} notification to {}: {e}", d.name);
                }
            }
        }
    }

    async fn store_settings(&self, live: &LiveNotification) {
        if live.notification.updated_settings().is_none() {
            return;
        }
        if let Err(e) = service(&self.ctx).store_updated_settings(live).await {
            tracing::warn!(
                "Unable to store updated settings of {}: {e}",
                live.definition.name
            );
        }
    }

    fn tags_of(series: &Series) -> Option<BTreeSet<i32>> {
        Some(series.tags.iter().map(|t| t.get()).collect())
    }

    /// Upstream `Handle(EpisodeGrabbedEvent)`.
    pub async fn on_grab(&self, input: &GrabInput) {
        let remote = &input.remote_episode;
        let Some(series) = remote.series.as_ref() else {
            tracing::debug!(
                "Grab of {} has no series; no notification",
                remote.release.title
            );
            return;
        };
        let quality = &remote.parsed_episode_info.quality;
        let message = GrabMessage {
            message: episode_message(series, &remote.episodes, quality),
            series: self.series_summary(series).await,
            episodes: remote.episodes.iter().map(episode_info).collect(),
            release: release_summary(remote),
            quality: quality_info(quality),
            download_client: client_summary(&input.download_client),
            download_id: input.download_id.clone(),
        };
        self.send(
            NotificationEvent::Grab,
            "OnGrab",
            Self::tags_of(series),
            |_| true,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_grab(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(EpisodeImportedEvent)`: imports and upgrades
    /// (upgrades only to connections with `OnUpgrade`).
    pub async fn on_download(&self, input: &DownloadInput) {
        if !input.new_download {
            return;
        }
        let info = &input.episode_info;
        let Some(series) = info.series.as_ref() else {
            tracing::debug!("Import of {} has no series; no notification", info.path);
            return;
        };
        let upgrade = !input.old_files.is_empty();
        let message = DownloadMessage {
            message: episode_message(series, &info.episodes, &info.quality),
            series: self.series_summary(series).await,
            episodes: info.episodes.iter().map(episode_info).collect(),
            episode_file: episode_file_info(&input.imported_file, series, &info.episodes),
            old_files: input
                .old_files
                .iter()
                .map(|f| EpisodeFileInfo {
                    recycle_bin_path: f.recycle_bin_path.clone(),
                    ..episode_file_info(&f.episode_file, series, &info.episodes)
                })
                .collect(),
            source_path: Some(info.path.clone()),
            download_client: client_summary(&input.download_client),
            download_id: input.download_id.clone(),
            release: info.release.as_ref().map(grabbed_release),
            custom_formats: custom_formats(&info.custom_formats),
            custom_format_score: info.custom_format_score,
        };
        self.send(
            NotificationEvent::Download,
            "OnDownload",
            Self::tags_of(series),
            move |d| !upgrade || d.on_upgrade,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_download(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(DownloadCompletedEvent)` /
    /// `Handle(UntrackedDownloadCompletedEvent)`.
    pub async fn on_import_complete(&self, input: &ImportCompleteInput) {
        let series = &input.series;
        let parsed = &input.parsed_episode_info;
        let text = match (parsed.full_season, input.episodes.first()) {
            (true, Some(first)) => {
                full_season_message(series, first.season_number, &parsed.quality)
            }
            _ => episode_message(series, &input.episodes, &parsed.quality),
        };
        let destinations: Vec<String> = input
            .episode_files
            .iter()
            .map(|f| format!("{}/{}", series.path.trim_end_matches('/'), f.relative_path))
            .collect();
        let message = ImportCompleteMessage {
            message: text,
            series: self.series_summary(series).await,
            episodes: input.episodes.iter().map(episode_info).collect(),
            episode_files: input
                .episode_files
                .iter()
                .map(|f| episode_file_info(f, series, &input.episodes))
                .collect(),
            source_path: input.source_path.clone(),
            source_title: input.source_title.clone(),
            destination_path: longest_common_path(&destinations),
            download_client: client_summary(&input.download_client),
            download_id: input.download_id.clone(),
            release: input.release.as_ref().map(grabbed_release),
            release_group: parsed.release_group.clone(),
            release_quality: Some(quality_info(&parsed.quality)),
        };
        self.send(
            NotificationEvent::ImportComplete,
            "OnImportComplete",
            Self::tags_of(series),
            |d| d.on_import_complete,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_import_complete(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(SeriesRenamedEvent)`.
    pub async fn on_rename(&self, input: &RenameInput) {
        let series = &input.series;
        let message = RenameMessage {
            series: self.series_summary(series).await,
            renamed_files: input
                .renamed_files
                .iter()
                .map(|r| RenamedEpisodeFileInfo {
                    episode_file: episode_file_info(&r.episode_file, series, &input.episodes),
                    previous_path: r.previous_path.clone(),
                    previous_relative_path: r.previous_relative_path.clone(),
                })
                .collect(),
        };
        self.send(
            NotificationEvent::Rename,
            "OnRename",
            Self::tags_of(series),
            |_| true,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_rename(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(SeriesAddCompletedEvent)`.
    pub async fn on_series_add(&self, series: &Series) {
        let message = SeriesAddMessage {
            message: series.title.clone(),
            series: self.series_summary(series).await,
        };
        self.send(
            NotificationEvent::SeriesAdd,
            "OnSeriesAdd",
            Self::tags_of(series),
            |_| true,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_series_add(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(SeriesDeletedEvent)`: one message per series.
    pub async fn on_series_delete(&self, input: &SeriesDeleteInput) {
        for series in &input.series {
            let (text, deleted_files_message) =
                series_delete_texts(&series.title, input.delete_files);
            let message = SeriesDeleteMessage {
                message: text,
                series: self.series_summary(series).await,
                deleted_files: input.delete_files,
                deleted_files_message,
            };
            self.send(
                NotificationEvent::SeriesDelete,
                "OnSeriesDelete",
                Self::tags_of(series),
                |_| true,
                Arc::new(message),
                |n, m| Box::pin(async move { n.on_series_delete(&m).await }),
            )
            .await;
        }
    }

    /// Upstream `Handle(EpisodeFileDeletedEvent)`; deletes for an upgrade
    /// only go to connections with `OnEpisodeFileDeleteForUpgrade`.
    pub async fn on_episode_file_delete(&self, input: &EpisodeFileDeleteInput) {
        if input.episodes.is_empty() {
            tracing::trace!("Skipping notification for deleted file without an episode (episode metadata was removed)");
            return;
        }
        let series = &input.series;
        let upgrade = input.reason == DeleteMediaFileReason::Upgrade;
        let message = EpisodeDeleteMessage {
            message: episode_message(series, &input.episodes, &input.episode_file.quality),
            series: self.series_summary(series).await,
            episodes: input.episodes.iter().map(episode_info).collect(),
            episode_file: episode_file_info(&input.episode_file, series, &input.episodes),
            reason: delete_reason(input.reason),
        };
        self.send(
            NotificationEvent::EpisodeFileDelete,
            "OnEpisodeFileDelete",
            Self::tags_of(series),
            move |d| !upgrade || d.on_episode_file_delete_for_upgrade,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_episode_file_delete(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(HealthCheckFailedEvent)` outside the grace period:
    /// errors always, warnings to connections with `IncludeHealthWarnings`.
    pub async fn on_health_issue(&self, check: &HealthCheck) {
        let check_kind = check.clone();
        self.send(
            NotificationEvent::HealthIssue,
            "OnHealthIssue",
            None,
            move |d| should_handle_health_failure(&check_kind, d.include_health_warnings),
            Arc::new(check.clone()),
            |n, m| Box::pin(async move { n.on_health_issue(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(HealthCheckRestoredEvent)`.
    pub async fn on_health_restored(&self, previous: &HealthCheck) {
        let check_kind = previous.clone();
        self.send(
            NotificationEvent::HealthRestored,
            "OnHealthRestored",
            None,
            move |d| should_handle_health_failure(&check_kind, d.include_health_warnings),
            Arc::new(previous.clone()),
            |n, m| Box::pin(async move { n.on_health_restored(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(UpdateInstalledEvent)`.
    pub async fn on_application_update(&self, input: &ApplicationUpdateInput) {
        let message = ApplicationUpdateMessage {
            message: format!(
                "Sonarr updated from {} to {}",
                input.previous_version, input.new_version
            ),
            previous_version: input.previous_version.clone(),
            new_version: input.new_version.clone(),
        };
        self.send(
            NotificationEvent::ApplicationUpdate,
            "OnApplicationUpdate",
            None,
            |_| true,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_application_update(&m).await }),
        )
        .await;
    }

    /// Upstream `Handle(ManualInteractionRequiredEvent)`. Without a matched
    /// series only connections without tags get it (upstream fails on the
    /// tag check there).
    pub async fn on_manual_interaction_required(&self, input: &ManualInteractionInput) {
        let remote = input.remote_episode.as_ref();
        let series = remote.and_then(|r| r.series.as_ref());
        let mut text = match (series, remote) {
            (Some(s), Some(r)) => episode_message(s, &r.episodes, &r.parsed_episode_info.quality),
            _ => String::new(),
        };
        if text.trim().is_empty() {
            text = input.download.title.clone();
        }
        if text.trim().is_empty() {
            return;
        }
        let summary = match series {
            Some(s) => Some(self.series_summary(s).await),
            None => None,
        };
        let message = ManualInteractionRequiredMessage {
            message: text,
            series: summary,
            episodes: remote
                .map(|r| r.episodes.iter().map(episode_info).collect())
                .unwrap_or_default(),
            quality: remote.map(|r| quality_info(&r.parsed_episode_info.quality)),
            download_client: client_summary(&input.download.download_client),
            download_id: input.download.download_id.clone(),
            download_title: input.download.title.clone(),
            download_size: input.download.size,
            indexer: input.download.indexer.clone(),
            release_group: remote.and_then(|r| r.parsed_episode_info.release_group.clone()),
            download_status: input.download.status.clone(),
            download_status_messages: input.download.status_messages.clone(),
            custom_formats: remote
                .map(|r| custom_formats(&r.custom_formats))
                .unwrap_or_default(),
            custom_format_score: remote.map(|r| r.custom_format_score).unwrap_or(0),
            release: input.release.as_ref().map(grabbed_release),
        };
        let tags = series
            .and_then(Self::tags_of)
            .or_else(|| Some(BTreeSet::new()));
        self.send(
            NotificationEvent::ManualInteractionRequired,
            "OnManualInteractionRequired",
            tags,
            |_| true,
            Arc::new(message),
            |n, m| Box::pin(async move { n.on_manual_interaction_required(&m).await }),
        )
        .await;
    }

    /// Upstream `ProcessQueue`: lets every available connection run its
    /// queued work (Plex / Emby / Kodi library updates).
    pub async fn process_queue(&self) {
        for live in self.source.available(&self.ctx).await {
            if let Err(e) = live.notification.process_queue().await {
                tracing::warn!(
                    "Unable to process notification queue for {}: {e}",
                    live.definition.name
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Raising events from other areas
// ---------------------------------------------------------------------------

/// The chain of queued background notification work.
#[derive(Default)]
struct BackgroundNotifications {
    last: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    pending: std::sync::atomic::AtomicUsize,
    idle: tokio::sync::Notify,
}

fn lock_last(
    b: &BackgroundNotifications,
) -> std::sync::MutexGuard<'_, Option<tokio::task::JoinHandle<()>>> {
    match b.last.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// Runs `work` (dispatcher calls) in the background, after the work queued
/// before it. Never blocks and never fails the caller; outside a Tokio
/// runtime nothing is sent.
pub fn dispatch_in_background<F>(ctx: &AppContext, work: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    use std::sync::atomic::Ordering;
    if tokio::runtime::Handle::try_current().is_err() {
        tracing::debug!("No runtime; notification not sent");
        return;
    }
    let queue = ctx
        .extensions()
        .get_or_init(BackgroundNotifications::default);
    queue.pending.fetch_add(1, Ordering::SeqCst);
    let mut last = lock_last(&queue);
    let previous = last.take();
    let q = queue.clone();
    *last = Some(tokio::spawn(async move {
        if let Some(previous) = previous {
            // A panicking predecessor must not stop this one.
            let _ = previous.await;
        }
        work.await;
        if q.pending.fetch_sub(1, Ordering::SeqCst) == 1 {
            q.idle.notify_waiters();
        }
    }));
}

/// Waits until every background notification queued so far (and any queued
/// meanwhile) has been sent.
pub async fn wait_for_background_notifications(ctx: &AppContext) {
    use std::sync::atomic::Ordering;
    let Some(queue) = ctx.extensions().get::<BackgroundNotifications>() else {
        return;
    };
    loop {
        let notified = queue.idle.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if queue.pending.load(Ordering::SeqCst) == 0 {
            return;
        }
        notified.await;
    }
}

/// Reports a health event the event bus does not carry
/// (`EpisodeImportFailed`, `ProviderStatusChanged`, `SeriesRefreshComplete`,
/// `SeriesMoved`, `EpisodeImported`) to the health service, in the
/// background.
pub fn raise_health_event(ctx: &AppContext, event: super::health::HealthEvent) {
    let c = ctx.clone();
    dispatch_in_background(ctx, async move {
        super::health::HealthCheckService::for_context(&c)
            .handle_event(&c, event)
            .await;
    });
}

/// The download client of a download client item.
pub fn client_ref(info: &sonarr_download::DownloadClientItemClientInfo) -> DownloadClientRef {
    DownloadClientRef {
        name: info.name.clone(),
        type_name: info.type_name.clone(),
    }
}

/// The manual-interaction view of a tracked download.
pub fn tracked_download_input(
    t: &crate::services::activity::tracked::TrackedDownload,
) -> TrackedDownloadInput {
    use crate::services::activity::tracked::TrackedDownloadStatus as S;
    let item = &t.download_item;
    TrackedDownloadInput {
        download_client: Some(client_ref(&item.client_info)),
        download_id: Some(item.download_id.clone()).filter(|d| !d.trim().is_empty()),
        title: item.title.clone(),
        size: item.total_size,
        indexer: t.indexer.clone(),
        status: match t.status {
            S::Ok => "ok",
            S::Warning => "warning",
            S::Error => "error",
        }
        .to_string(),
        status_messages: t
            .status_messages
            .iter()
            .map(|m| DownloadStatusMessage {
                title: m.title.clone(),
                messages: m.messages.clone(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_path() {
        assert_eq!(
            longest_common_path(&[
                "/tv/Show/Season 1/a.mkv".into(),
                "/tv/Show/Season 1/b.mkv".into()
            ])
            .as_deref(),
            Some("/tv/Show/Season 1")
        );
        assert_eq!(
            longest_common_path(&["/tv/Show/Season 1/a.mkv".into()]).as_deref(),
            Some("/tv/Show/Season 1")
        );
        assert_eq!(
            longest_common_path(&["/tv/A/x.mkv".into(), "/tv/B/y.mkv".into()]).as_deref(),
            Some("/tv")
        );
        assert_eq!(longest_common_path(&[]), None);
    }
}
