//! Upstream `ImportListSyncService`: the `ImportListSync` command (fetch,
//! map to TVDB ids, skip excluded / existing series, add the rest with the
//! list's options) and the list-sync library clean-up.

use std::collections::{BTreeSet, HashSet};

use sonarr_db::repositories::profiles::ImportListExclusionRepository;

use super::fetch;
use super::items::ImportListItemService;
use super::model::{ImportListItem, ListSyncLevel};
use crate::app::AppContext;
use crate::ids::{QualityProfileId, SeriesId, TagId};
use crate::models::{AddSeriesOptions, MonitorType, NewItemMonitorType, Series, SeriesType};
use crate::services::providers::{
    ImportListDefinition, ImportListService, ProviderError, ProviderResult, ProviderStatusService,
};
use crate::services::series::{ApplyTags, SeriesEditorChanges, SeriesService};
use crate::services::settings::ConfigService;
use crate::tv::mapping::metadata_language_code;
use crate::Language;

/// What a sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub items_found: usize,
    /// Series queued for adding (upstream reports these, not the ones that
    /// were added without error).
    pub series_to_add: usize,
    /// The series actually added.
    pub added: Vec<SeriesId>,
    /// The completion message.
    pub message: String,
}

fn series_error(e: crate::services::series::SeriesError) -> ProviderError {
    ProviderError::Unavailable(e.to_string())
}

/// The import list sync (upstream `ImportListSyncService`).
pub struct ImportListSyncService {
    ctx: AppContext,
    series: SeriesService,
}

impl ImportListSyncService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            series: SeriesService::new(ctx),
        }
    }

    /// Uses `series` (and its metadata source) to look up and add series.
    pub fn with_series_service(mut self, series: SeriesService) -> Self {
        self.series = series;
        self
    }

    /// Upstream `Execute(ImportListSyncCommand)`.
    pub async fn execute(&self, definition_id: Option<i32>) -> ProviderResult<SyncSummary> {
        let summary = match definition_id {
            Some(id) => {
                let definition = ImportListService::new(&self.ctx).get(id).await?;
                self.sync_list(&definition).await?
            }
            None => self.sync_all().await?,
        };
        self.try_clean_library().await?;
        Ok(summary)
    }

    async fn sync_all(&self) -> ProviderResult<SyncSummary> {
        let lists = ImportListService::new(&self.ctx);
        if lists.automatic_add_enabled(true).await?.is_empty() {
            tracing::debug!("No import lists with automatic add enabled");
            return Ok(SyncSummary::default());
        }
        tracing::info!("Starting Import List Sync");
        let result = fetch::fetch(&self.ctx).await?;
        self.process_list_items(result.series).await
    }

    async fn sync_list(&self, definition: &ImportListDefinition) -> ProviderResult<SyncSummary> {
        tracing::info!("Starting Import List Refresh for List {}", definition.name);
        let result = fetch::fetch_single(&self.ctx, definition).await?;
        self.process_list_items(result.series).await
    }

    async fn first_match(
        &self,
        label: &str,
        search: impl std::future::Future<
            Output = Result<Vec<sonarr_metadata::RemoteSeries>, sonarr_metadata::MetadataError>,
        >,
    ) -> Option<(i32, String)> {
        match search.await {
            Ok(results) => results.into_iter().next().map(|r| (r.tvdb_id, r.title)),
            Err(e) => {
                tracing::warn!("Unable to map {label}: {e}");
                None
            }
        }
    }

    /// Upstream `ProcessListItems`.
    async fn process_list_items(&self, items: Vec<ImportListItem>) -> ProviderResult<SyncSummary> {
        if items.is_empty() {
            tracing::info!("No list items to process");
            return Ok(SyncSummary {
                message: "No list items to process".into(),
                ..Default::default()
            });
        }
        tracing::info!("Processing {} list items", items.len());
        let exclusions: HashSet<i32> =
            ImportListExclusionRepository::new(self.ctx.main_db().pool())
                .all()
                .await?
                .into_iter()
                .map(|e| e.tvdb_id)
                .collect();
        let lists = ImportListService::new(&self.ctx).all().await?;
        let existing: HashSet<i32> = self
            .series
            .all()
            .await
            .map_err(series_error)?
            .into_iter()
            .map(|s| s.tvdb_id)
            .collect();
        let metadata = self.series.metadata();
        let language = metadata_language_code(Language::ENGLISH);
        let total = items.len();
        let mut to_add: Vec<Series> = Vec::new();

        for (n, mut item) in items.into_iter().enumerate() {
            tracing::trace!("Processing list item {}/{}", n + 1, total);
            let Some(list) = lists.iter().find(|l| l.id == item.import_list_id) else {
                continue;
            };
            if !list.extra.enable_automatic_add {
                continue;
            }
            if item.tvdb_id <= 0 {
                if let Some(imdb) = item.imdb().map(str::to_string) {
                    if let Some((tvdb, title)) = self
                        .first_match(
                            "IMDb id",
                            metadata.search_for_new_series_by_imdb_id(&imdb, language),
                        )
                        .await
                    {
                        item.tvdb_id = tvdb;
                        item.title = title;
                    }
                }
            }
            if item.tvdb_id <= 0 && item.tmdb_id > 0 {
                if let Some((tvdb, title)) = self
                    .first_match(
                        "TMDb id",
                        metadata.search_for_new_series_by_tmdb_id(item.tmdb_id, language),
                    )
                    .await
                {
                    item.tvdb_id = tvdb;
                    item.title = title;
                }
            }
            if item.tvdb_id <= 0 && item.ani_list_id > 0 {
                match self
                    .first_match(
                        "AniList id",
                        metadata.search_for_new_series_by_ani_list_id(item.ani_list_id, language),
                    )
                    .await
                {
                    Some((tvdb, title)) => {
                        item.tvdb_id = tvdb;
                        item.title = title;
                    }
                    None => {
                        tracing::debug!(
                            "Rejected, unable to find matching TVDB ID for Anilist ID: {} [{}]",
                            item.ani_list_id,
                            item.title
                        );
                        continue;
                    }
                }
            }
            if item.tvdb_id <= 0 && item.mal_id > 0 {
                match self
                    .first_match(
                        "MAL id",
                        metadata.search_for_new_series_by_my_anime_list_id(item.mal_id, language),
                    )
                    .await
                {
                    Some((tvdb, title)) => {
                        item.tvdb_id = tvdb;
                        item.title = title;
                    }
                    None => {
                        tracing::debug!(
                            "Rejected, unable to find matching TVDB ID for MAL ID: {} [{}]",
                            item.mal_id,
                            item.title
                        );
                        continue;
                    }
                }
            }
            if item.tvdb_id <= 0 {
                tracing::debug!("[{}] Rejected, unable to find TVDB ID", item.title);
                continue;
            }
            if exclusions.contains(&item.tvdb_id) {
                tracing::debug!(
                    "{} [{}] Rejected due to list exclusion",
                    item.tvdb_id,
                    item.title
                );
                continue;
            }
            if existing.contains(&item.tvdb_id) {
                tracing::debug!(
                    "{} [{}] Rejected, series exists in database",
                    item.tvdb_id,
                    item.title
                );
                continue;
            }
            if to_add.iter().any(|s| s.tvdb_id == item.tvdb_id) {
                continue;
            }
            to_add.push(new_series(list, item));
        }

        let queued = to_add.len();
        let mut added = Vec::new();
        // Upstream `AddSeries(seriesToAdd, ignoreErrors: true)`.
        for series in to_add {
            let label = series.to_string();
            match self.series.add(series).await {
                Ok(s) => added.push(s.id),
                Err(e) => tracing::warn!("Unable to add {label} from import list: {e}"),
            }
        }
        let message =
            format!("Import List Sync Completed. Items found: {total}, Series added: {queued}");
        tracing::info!("{message}");
        Ok(SyncSummary {
            items_found: total,
            series_to_add: queued,
            added,
            message,
        })
    }

    /// Upstream `AllListsSuccessfulWithAPendingClean`.
    async fn all_lists_successful_with_a_pending_clean(&self) -> ProviderResult<bool> {
        let lists = ImportListService::new(&self.ctx)
            .automatic_add_enabled(false)
            .await?;
        let status = ProviderStatusService::import_lists(&self.ctx);
        let mut any_removed = false;
        for list in lists {
            let s = status.status(list.definition.id).await?;
            if s.disabled_till.is_some() || s.last_info_sync.is_none() {
                return Ok(false);
            }
            any_removed |= s.has_removed_item_since_last_clean;
        }
        Ok(any_removed)
    }

    /// Upstream `TryCleanLibrary`.
    pub async fn try_clean_library(&self) -> ProviderResult<()> {
        let level = self.sync_level().await?;
        if level == ListSyncLevel::Disabled {
            return Ok(());
        }
        if self.all_lists_successful_with_a_pending_clean().await? {
            self.clean_library(level).await?;
        }
        Ok(())
    }

    async fn sync_level(&self) -> ProviderResult<ListSyncLevel> {
        let config = ConfigService::new(&self.ctx)
            .load()
            .await
            .map_err(|e| ProviderError::Unavailable(e.to_string()))?;
        Ok(ListSyncLevel::from_i32(config.list_sync_level))
    }

    /// Upstream `CleanLibrary`.
    async fn clean_library(&self, level: ListSyncLevel) -> ProviderResult<()> {
        let config = ConfigService::new(&self.ctx)
            .load()
            .await
            .map_err(|e| ProviderError::Unavailable(e.to_string()))?;
        let tag = TagId::new(config.list_sync_tag);
        let all_series = self.series.all().await.map_err(series_error)?;
        let items = ImportListItemService::new(&self.ctx).all().await?;
        let mut unmonitor = Vec::new();
        let mut tag_ids = Vec::new();
        for series in &all_series {
            if items.iter().any(|l| on_list(l, series)) {
                continue;
            }
            match level {
                ListSyncLevel::LogOnly => tracing::info!(
                    "{series} was in your library, but not found in your lists --> You might want to unmonitor or remove it"
                ),
                ListSyncLevel::KeepAndUnmonitor if series.monitored => {
                    tracing::info!(
                        "{series} was in your library, but not found in your lists --> Keeping in library but unmonitoring it"
                    );
                    unmonitor.push(series.id);
                }
                ListSyncLevel::KeepAndTag if !series.tags.contains(&tag) => {
                    tracing::info!(
                        "{series} was in your library, but not found in your lists --> Keeping in library but tagging it"
                    );
                    tag_ids.push(series.id);
                }
                _ => {}
            }
        }
        if !unmonitor.is_empty() {
            self.series
                .bulk_edit(SeriesEditorChanges {
                    series_ids: unmonitor,
                    monitored: Some(false),
                    ..Default::default()
                })
                .await
                .map_err(series_error)?;
        }
        if !tag_ids.is_empty() {
            self.series
                .bulk_edit(SeriesEditorChanges {
                    series_ids: tag_ids,
                    tags: Some(vec![tag]),
                    apply_tags: ApplyTags::Add,
                    ..Default::default()
                })
                .await
                .map_err(series_error)?;
        }
        ProviderStatusService::import_lists(&self.ctx)
            .mark_lists_as_cleaned()
            .await
    }
}

/// Upstream's match of a library series against the list items (TMDb ids
/// are compared as upstream does, without a zero check).
fn on_list(l: &ImportListItem, series: &Series) -> bool {
    l.tvdb_id == series.tvdb_id
        || matches!(
            (l.imdb(), series.imdb_id.as_deref().filter(|i| !i.trim().is_empty())),
            (Some(a), Some(b)) if a == b
        )
        || l.tmdb_id == series.tmdb_id
        || series.mal_ids.contains(&l.mal_id)
        || series.ani_list_ids.contains(&l.ani_list_id)
}

/// The series to add for `item` with the list's options.
fn new_series(list: &ImportListDefinition, item: ImportListItem) -> Series {
    let e = &list.extra;
    let should_monitor = MonitorType::from_i32(e.should_monitor).unwrap_or_default();
    let monitor = if item.seasons.is_empty() {
        should_monitor
    } else {
        // Seasons from the source decide monitoring.
        MonitorType::Skip
    };
    Series {
        tvdb_id: item.tvdb_id,
        title: item.title,
        year: item.year,
        monitored: should_monitor != MonitorType::None,
        monitor_new_items: NewItemMonitorType::from_i32(e.monitor_new_items).unwrap_or_default(),
        root_folder_path: Some(e.root_folder_path.clone()),
        quality_profile_id: QualityProfileId::new(e.quality_profile_id),
        series_type: SeriesType::from_i32(e.series_type).unwrap_or_default(),
        season_folder: e.season_folder,
        seasons: item.seasons,
        tags: list
            .tags
            .iter()
            .map(|t| TagId::new(*t))
            .collect::<BTreeSet<_>>(),
        add_options: Some(AddSeriesOptions {
            search_for_missing_episodes: e.search_for_missing_episodes,
            monitor,
            ..Default::default()
        }),
        ..Default::default()
    }
}
