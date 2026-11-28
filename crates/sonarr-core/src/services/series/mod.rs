//! Services for the `series` feature area: the `Series`,
//! `SeriesTranslations` and `RootFolders` tables, series statistics, media
//! cover URLs and the series lookup.
//!
//! [`SeriesService`] is the facade controllers use (built per call from an
//! [`AppContext`]); it wires the database-backed port implementations in
//! [`stores`] to the pure logic in [`crate::tv`] and reacts to the events
//! that logic publishes the way upstream's handlers do (`SeriesAddedHandler`
//! and `SeriesEditedService` queue `RefreshSeries`).

pub mod auto_tagging;
pub mod commands;
pub mod events;
pub mod mapping;
pub mod media_covers;
pub mod naming;
pub mod root_folders;
pub mod stores;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::Value;
use sonarr_db::repositories::media::{
    delete_series_cascade, SceneMappingRepository, SeriesStatisticsRepository,
};
use sonarr_db::repositories::profiles::{
    ConfigRepository, ImportListExclusionRepository, ImportListExclusionRow,
};
use sonarr_metadata::skyhook::{parse_search_term, SearchTerm};
use sonarr_metadata::{MetadataError, SeriesMetadataSource, SkyHookProxy};
use sonarr_parser::Language;

use crate::app::AppContext;
use crate::disk::path_ext::{is_path_valid, PathValidation};
use crate::disk::{DiskProvider, LocalDiskProvider, RecycleBinProvider, RecycleBinSettings};
use crate::ids::{QualityProfileId, SeriesId, TagId};
use crate::models::{MonitorType, Series};
use crate::tv::add::AddSeriesService;
use crate::tv::commands::CommandTrigger;
use crate::tv::events::TvEvent;
use crate::tv::handlers::{refresh_command_for_edit, refresh_commands_for_added};
use crate::tv::mapping::{map_series, metadata_language_code};
use crate::tv::monitoring::{EpisodeMonitoredService, MonitoringOptions};
use crate::tv::path_builder::SeriesPathBuilder;
use crate::tv::ports::{SeriesStore, SeriesTranslationStore, TvCommandQueue, TvEventSink};
use crate::tv::stats::{map_all_series_statistics, map_series_statistics, SeriesStatistics};
use crate::tv::TvError;

pub use auto_tagging::DbAutoTagger;
pub use commands::ManagedCommandQueue;
pub use root_folders::{RootFolder, RootFolderService, UnmappedFolder};
pub use stores::{
    best_root_folder, CollectingEvents, DbEpisodeStore, DbRootFolders, DbSeriesStore,
    DbTranslationStore, NoAutoTagging,
};

/// One validation failure (upstream FluentValidation `ValidationFailure`):
/// `property` is upstream's PascalCase property name.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldFailure {
    pub property: String,
    pub message: String,
    pub attempted_value: Option<Value>,
    pub error_code: Option<String>,
}

impl FieldFailure {
    pub fn new(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property: property.into(),
            message: message.into(),
            attempted_value: None,
            error_code: None,
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.error_code = Some(code.into());
        self
    }

    pub fn with_value(mut self, value: impl Into<Value>) -> Self {
        self.attempted_value = Some(value.into());
        self
    }
}

/// Errors from the series area services.
#[derive(Debug, thiserror::Error)]
pub enum SeriesError {
    #[error("series {0} was not found")]
    SeriesNotFound(i32),
    #[error("root folder {0} was not found")]
    RootFolderNotFound(i32),
    #[error("validation failed")]
    Validation(Vec<FieldFailure>),
    /// Upstream `InvalidSearchTermException` / `BadRequestException`.
    #[error("{0}")]
    BadRequest(String),
    /// Upstream `SkyHookException` (503).
    #[error("{0}")]
    MetadataUnavailable(String),
    #[error("database error: {0}")]
    Db(#[from] sonarr_db::DbError),
    #[error("{0}")]
    Other(String),
}

impl From<TvError> for SeriesError {
    fn from(e: TvError) -> Self {
        match e {
            TvError::SeriesNotFound(id) => Self::SeriesNotFound(id),
            TvError::Validation(failures) => Self::Validation(
                failures
                    .iter()
                    .map(|f| FieldFailure::new(f.property(), f.to_string()))
                    .collect(),
            ),
            TvError::Metadata(m) => m.into(),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<MetadataError> for SeriesError {
    fn from(e: MetadataError) -> Self {
        match e {
            MetadataError::InvalidSearchTerm(term) => {
                Self::BadRequest(format!("Invalid search term '{term}'"))
            }
            other => Self::MetadataUnavailable(format!(
                "Search for '{other}' failed. Unable to communicate with SkyHook."
            )),
        }
    }
}

/// Result alias for the series services.
pub type SeriesResult<T> = Result<T, SeriesError>;

/// One scene mapping as the API shows it (`AlternateTitleResource`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AlternateTitle {
    pub title: Option<String>,
    pub season_number: Option<i32>,
    pub scene_season_number: Option<i32>,
    pub scene_origin: Option<String>,
    pub comment: Option<String>,
}

/// Upstream `ApplyTags`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApplyTags {
    #[default]
    Add,
    Remove,
    Replace,
}

/// The editable fields of `PUT /series/editor` (`SeriesEditorResource`).
#[derive(Debug, Clone, Default)]
pub struct SeriesEditorChanges {
    pub series_ids: Vec<SeriesId>,
    pub monitored: Option<bool>,
    pub monitor_new_items: Option<crate::models::NewItemMonitorType>,
    pub quality_profile_id: Option<QualityProfileId>,
    pub series_type: Option<crate::models::SeriesType>,
    pub season_folder: Option<bool>,
    pub root_folder_path: Option<String>,
    pub tags: Option<Vec<TagId>>,
    pub apply_tags: ApplyTags,
    pub move_files: bool,
}

/// One series of `POST /seasonpass`.
#[derive(Debug, Clone, Default)]
pub struct SeasonPassSeries {
    pub id: SeriesId,
    pub monitored: Option<bool>,
    /// `(season number, monitored)`.
    pub seasons: Vec<(i32, bool)>,
}

/// Upstream `SeriesService` + `AddSeriesService` + `SeriesStatisticsService`
/// + the series parts of `SceneMappingService` and the delete handlers.
pub struct SeriesService {
    ctx: AppContext,
    metadata: Arc<dyn SeriesMetadataSource>,
}

impl SeriesService {
    /// The service with SkyHook at the context's metadata URLs.
    pub fn new(ctx: &AppContext) -> Self {
        let metadata = SkyHookProxy::with_client(ctx.http().clone(), ctx.cloud_urls().clone());
        Self {
            ctx: ctx.clone(),
            metadata: Arc::new(metadata),
        }
    }

    /// Replaces the metadata source.
    pub fn with_metadata(mut self, metadata: Arc<dyn SeriesMetadataSource>) -> Self {
        self.metadata = metadata;
        self
    }

    pub fn context(&self) -> &AppContext {
        &self.ctx
    }

    fn pool(&self) -> &sqlx::SqlitePool {
        self.ctx.main_db().pool()
    }

    pub fn store(&self) -> DbSeriesStore {
        DbSeriesStore::new(self.pool())
    }

    async fn namer(&self) -> SeriesResult<naming::ConfigNamer> {
        Ok(naming::ConfigNamer::new(
            naming::load_naming_config(self.pool()).await?,
        ))
    }

    /// The `tv::SeriesService` over the database, with the events it
    /// publishes collected in `events`.
    pub async fn tv_service(
        &self,
        events: &CollectingEvents,
    ) -> SeriesResult<Arc<crate::tv::series_service::SeriesService>> {
        self.tv_service_with(Arc::new(events.clone())).await
    }

    /// The `tv::SeriesService` over the database (auto tagging from the
    /// stored rules, commands through the command queue) publishing to
    /// `events`.
    pub async fn tv_service_with(
        &self,
        events: Arc<dyn TvEventSink>,
    ) -> SeriesResult<Arc<crate::tv::series_service::SeriesService>> {
        let pool = self.pool();
        let root_folders = Arc::new(DbRootFolders::new(pool));
        Ok(Arc::new(crate::tv::series_service::SeriesService {
            series: Arc::new(DbSeriesStore::new(pool)),
            episodes: Arc::new(DbEpisodeStore::new(pool)),
            tagger: Arc::new(DbAutoTagger::new(&self.ctx)),
            commands: Arc::new(ManagedCommandQueue::new(&self.ctx)),
            events,
            path_builder: SeriesPathBuilder::new(self.namer().await?.into_arc(), root_folders),
        }))
    }

    /// The metadata source this service uses.
    pub fn metadata(&self) -> Arc<dyn SeriesMetadataSource> {
        self.metadata.clone()
    }

    /// The series folder namer from the stored naming config.
    pub async fn folder_namer(&self) -> SeriesResult<naming::ConfigNamer> {
        self.namer().await
    }

    /// Upstream's handlers of the events the `tv` services published:
    /// `SeriesAddedHandler` / `SeriesEditedService` queue refreshes.
    async fn handle_events(&self, events: &CollectingEvents) -> SeriesResult<()> {
        let queue = ManagedCommandQueue::new(&self.ctx);
        for event in events.take() {
            if matches!(event, TvEvent::SeriesAdded(_) | TvEvent::SeriesImported(_)) {
                // `SceneMappingService.Handle(SeriesAddedEvent)`.
                crate::services::scene_mappings::on_series_added(&self.ctx).await;
            }
            let commands = match &event {
                TvEvent::SeriesAdded(s) => refresh_commands_for_added(&[s.id]),
                TvEvent::SeriesImported(ids) => refresh_commands_for_added(ids),
                TvEvent::SeriesEdited {
                    series, old_series, ..
                } => refresh_command_for_edit(series, old_series)
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            };
            for command in commands {
                queue.push(command, CommandTrigger::Unspecified).await?;
            }
        }
        Ok(())
    }

    // ---- Reads ---------------------------------------------------------

    /// `GetSeries(id)`.
    pub async fn get(&self, id: SeriesId) -> SeriesResult<Series> {
        Ok(self.store().get(id).await?)
    }

    /// `GetSeries(id)`, `None` when missing.
    pub async fn find(&self, id: SeriesId) -> SeriesResult<Option<Series>> {
        match self.get(id).await {
            Ok(s) => Ok(Some(s)),
            Err(SeriesError::SeriesNotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `GetAllSeries()`.
    pub async fn all(&self) -> SeriesResult<Vec<Series>> {
        Ok(self.store().all().await?)
    }

    /// `GetSeries(ids)`.
    pub async fn get_many(&self, ids: &[SeriesId]) -> SeriesResult<Vec<Series>> {
        Ok(self.store().get_many(ids).await?)
    }

    /// `FindByTvdbId`.
    pub async fn find_by_tvdb_id(&self, tvdb_id: i32) -> SeriesResult<Option<Series>> {
        Ok(self.store().find_by_tvdb(tvdb_id).await?)
    }

    /// Translations of one series.
    pub async fn translations(
        &self,
        id: SeriesId,
    ) -> SeriesResult<Vec<crate::models::SeriesTranslation>> {
        Ok(DbTranslationStore::new(self.pool()).by_series(id).await?)
    }

    /// `SeriesStatistics()`, keyed by series.
    pub async fn statistics_all(&self) -> SeriesResult<HashMap<SeriesId, SeriesStatistics>> {
        self.statistics_at(Utc::now()).await
    }

    /// [`Self::statistics_all`] relative to `now`.
    pub async fn statistics_at(
        &self,
        now: DateTime<Utc>,
    ) -> SeriesResult<HashMap<SeriesId, SeriesStatistics>> {
        let rows = SeriesStatisticsRepository::new(self.pool())
            .series_statistics(now)
            .await?;
        let seasons = rows
            .iter()
            .map(mapping::season_statistics_from_row)
            .collect();
        Ok(map_all_series_statistics(seasons, |_| None)
            .into_iter()
            .map(|s| (s.series_id, s))
            .collect())
    }

    /// `SeriesStatistics(seriesId)`.
    pub async fn statistics(&self, id: SeriesId) -> SeriesResult<SeriesStatistics> {
        let rows = SeriesStatisticsRepository::new(self.pool())
            .series_statistics_for(id.get(), Utc::now())
            .await?;
        let seasons = rows
            .iter()
            .map(mapping::season_statistics_from_row)
            .collect();
        Ok(map_series_statistics(seasons, None))
    }

    /// `SceneMappingService.FindByTvdbId` for every TVDB id at once.
    pub async fn alternate_titles(&self) -> SeriesResult<HashMap<i32, Vec<AlternateTitle>>> {
        Ok(group_alternate_titles(
            SceneMappingRepository::new(self.pool()).all().await?,
        ))
    }

    /// [`Self::alternate_titles`] of these TVDB ids only.
    pub async fn alternate_titles_for(
        &self,
        tvdb_ids: &[i32],
    ) -> SeriesResult<HashMap<i32, Vec<AlternateTitle>>> {
        Ok(group_alternate_titles(
            SceneMappingRepository::new(self.pool())
                .find_by_tvdb_ids(tvdb_ids)
                .await?,
        ))
    }

    /// `GetBestRootFolderPath` for each path.
    pub async fn best_root_folder_paths(
        &self,
        paths: &[String],
    ) -> SeriesResult<BTreeMap<String, Option<String>>> {
        RootFolderService::new(&self.ctx)
            .best_root_folder_paths(paths)
            .await
    }

    /// `GetSeriesFolder(series)`.
    pub async fn series_folder(&self, series: &Series) -> SeriesResult<String> {
        Ok(self.namer().await?.folder(series))
    }

    async fn quality_profile_exists(&self, id: QualityProfileId) -> SeriesResult<bool> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM \"QualityProfiles\" WHERE \"Id\" = ?")
                .bind(id.get())
                .fetch_one(self.pool())
                .await
                .map_err(sonarr_db::DbError::from)?;
        Ok(n > 0)
    }

    // ---- Lookup --------------------------------------------------------

    /// Upstream `SkyHookProxy.SearchForNewSeries`: results already in the
    /// library are replaced by the library series.
    pub async fn lookup(&self, term: &str) -> SeriesResult<Vec<Series>> {
        let language = metadata_language_code(Language::ENGLISH);
        match parse_search_term(term)? {
            SearchTerm::Empty => Ok(Vec::new()),
            SearchTerm::TvdbId(tvdb_id) => {
                if let Some(existing) = self.find_by_tvdb_id(tvdb_id).await? {
                    return Ok(vec![existing]);
                }
                match self
                    .metadata
                    .get_series_info(tvdb_id, language, sonarr_metadata::SEASON_TYPE_OFFICIAL)
                    .await
                {
                    Ok(info) => Ok(vec![map_series(&info.series)]),
                    Err(MetadataError::SeriesNotFound { .. }) => Ok(Vec::new()),
                    Err(e) => Err(e.into()),
                }
            }
            SearchTerm::Query(query) => {
                let results = self
                    .metadata
                    .search_for_new_series(&query, language)
                    .await?;
                let existing: HashMap<i32, Series> = self
                    .all()
                    .await?
                    .into_iter()
                    .map(|s| (s.tvdb_id, s))
                    .collect();
                Ok(results
                    .iter()
                    .map(|r| {
                        existing
                            .get(&r.tvdb_id)
                            .cloned()
                            .unwrap_or_else(|| map_series(r))
                    })
                    .collect())
            }
        }
    }

    // ---- Add -----------------------------------------------------------

    /// The `POST /series` validators of `SeriesController` (path rules,
    /// root folder, quality profile, title, TVDB id), all rules evaluated.
    pub async fn validate_new(&self, series: &Series) -> SeriesResult<Vec<FieldFailure>> {
        let mut failures = Vec::new();
        let path = series.path.trim();
        let root = series
            .root_folder_path
            .as_deref()
            .unwrap_or_default()
            .trim();

        if path.is_empty() && root.is_empty() {
            failures.push(
                FieldFailure::new("Path", "'Path' must not be empty.")
                    .with_code("NotEmptyValidator"),
            );
        } else if !path.is_empty() && !is_path_valid(path, PathValidation::CurrentOs) {
            failures.push(
                FieldFailure::new("Path", format!("Invalid Path: '{path}'"))
                    .with_code("PathValidator")
                    .with_value(path),
            );
        } else if !path.is_empty() {
            if let Some(f) = root_folders::system_folder_failure(path) {
                failures.push(f);
            }
        }

        if path.is_empty() {
            if root.is_empty() {
                failures.push(
                    FieldFailure::new("RootFolderPath", "'Root Folder Path' must not be empty.")
                        .with_code("NotEmptyValidator"),
                );
            } else if !is_path_valid(root, PathValidation::CurrentOs) {
                failures.push(
                    FieldFailure::new("RootFolderPath", format!("Invalid Path: '{root}'"))
                        .with_code("PathValidator")
                        .with_value(root),
                );
            } else {
                let roots = RootFolderService::new(&self.ctx).all().await?;
                if !roots
                    .iter()
                    .any(|r| crate::disk::path_ext::path_equals(&r.path, root))
                {
                    failures.push(
                        FieldFailure::new(
                            "RootFolderPath",
                            format!("Root folder '{root}' does not exist"),
                        )
                        .with_code("RootFolderExistsValidator")
                        .with_value(root),
                    );
                }
            }
        }

        if series.quality_profile_id.get() <= 0 {
            failures.push(
                FieldFailure::new(
                    "QualityProfileId",
                    "'Quality Profile Id' must be greater than '0'.",
                )
                .with_code("GreaterThanValidator")
                .with_value(series.quality_profile_id.get()),
            );
        } else if !self
            .quality_profile_exists(series.quality_profile_id)
            .await?
        {
            failures.push(
                FieldFailure::new("QualityProfileId", "Quality Profile does not exist")
                    .with_code("QualityProfileExistsValidator")
                    .with_value(series.quality_profile_id.get()),
            );
        }

        if series.title.trim().is_empty() {
            failures.push(
                FieldFailure::new("Title", "'Title' must not be empty.")
                    .with_code("NotEmptyValidator"),
            );
        }

        if series.tvdb_id <= 0 {
            failures.push(
                FieldFailure::new("TvdbId", "'Tvdb Id' must be greater than '0'.")
                    .with_code("GreaterThanValidator")
                    .with_value(series.tvdb_id),
            );
        } else if self.find_by_tvdb_id(series.tvdb_id).await?.is_some() {
            failures.push(
                FieldFailure::new("TvdbId", "This series has already been added")
                    .with_code("SeriesExistsValidator")
                    .with_value(series.tvdb_id),
            );
        }

        Ok(failures)
    }

    fn metadata_language(series: &Series) -> Language {
        if series.language.id > 0 {
            series.language
        } else {
            Language::ENGLISH
        }
    }

    async fn add_service(&self, events: &CollectingEvents) -> SeriesResult<AddSeriesService> {
        Ok(AddSeriesService {
            metadata: self.metadata.clone(),
            series_service: self.tv_service(events).await?,
            root_folders: Arc::new(DbRootFolders::new(self.pool())),
            namer: self.namer().await?.into_arc(),
        })
    }

    /// `AddSeriesService.AddSeries`: fetches the metadata, applies the
    /// user's choices, validates the path, inserts and queues the
    /// new-series refresh. Run [`Self::validate_new`] first for the API's
    /// own rules.
    pub async fn add(&self, new_series: Series) -> SeriesResult<Series> {
        let events = CollectingEvents::default();
        let service = self.add_service(&events).await?;
        let language = Self::metadata_language(&new_series);
        let added = service.add_series(new_series, language, Utc::now()).await?;
        // `ApplyChanges` does not carry the language; store the one used.
        if added.language != language {
            let mut stored = added.clone();
            stored.language = language;
            self.store().update(&stored).await?;
        }
        self.handle_events(&events).await?;
        self.get(added.id).await
    }

    /// `AddSeriesService.AddSeries(list)` (`POST /series/import`).
    pub async fn import(&self, new_series: Vec<Series>) -> SeriesResult<Vec<Series>> {
        let events = CollectingEvents::default();
        let service = self.add_service(&events).await?;
        let list = new_series
            .into_iter()
            .map(|s| {
                let language = Self::metadata_language(&s);
                (s, language)
            })
            .collect();
        let added = service.add_many_series(list, false, Utc::now()).await?;
        self.handle_events(&events).await?;
        Ok(added)
    }

    // ---- Update --------------------------------------------------------

    /// `PUT /series/{id}`: `Series.ApplyChanges` of `changes` over the
    /// stored series, then `UpdateSeries(series, sourcePath,
    /// destinationPath, moveFiles)`. Returns the stored series afterwards
    /// and whether episodes changed.
    pub async fn update(&self, changes: Series, move_files: bool) -> SeriesResult<Series> {
        let stored = self.get(changes.id).await?;
        if changes.path.trim().is_empty() {
            return Err(SeriesError::Validation(vec![FieldFailure::new(
                "Path",
                "'Path' must not be empty.",
            )
            .with_code("NotEmptyValidator")]));
        }
        if !is_path_valid(&changes.path, PathValidation::CurrentOs) {
            return Err(SeriesError::Validation(vec![FieldFailure::new(
                "Path",
                format!("Invalid Path: '{}'", changes.path),
            )
            .with_code("PathValidator")
            .with_value(changes.path.clone())]));
        }
        let paths = self.store().all_paths().await?;
        if paths
            .iter()
            .any(|(id, p)| *id != stored.id && crate::disk::path_ext::path_equals(p, &changes.path))
        {
            return Err(SeriesError::Validation(vec![FieldFailure::new(
                "Path",
                format!(
                    "Path '{}' is already configured for another series",
                    changes.path
                ),
            )
            .with_code("SeriesPathValidator")
            .with_value(changes.path.clone())]));
        }
        if changes.quality_profile_id.get() <= 0
            || !self
                .quality_profile_exists(changes.quality_profile_id)
                .await?
        {
            return Err(SeriesError::Validation(vec![FieldFailure::new(
                "QualityProfileId",
                "Quality Profile does not exist",
            )
            .with_code("QualityProfileExistsValidator")
            .with_value(changes.quality_profile_id.get())]));
        }

        let source_path = stored.path.clone();
        let destination_path = changes.path.clone();
        let mut model = stored.clone();
        model.tvdb_id = changes.tvdb_id;
        model.seasons = changes.seasons;
        model.path = changes.path;
        model.quality_profile_id = changes.quality_profile_id;
        model.season_folder = changes.season_folder;
        model.monitored = changes.monitored;
        model.monitor_new_items = changes.monitor_new_items;
        model.series_type = changes.series_type;
        model.root_folder_path = changes.root_folder_path;
        model.tags = changes.tags;
        model.add_options = changes.add_options;
        if changes.language.id > 0 {
            model.language = changes.language;
        }

        let events = CollectingEvents::default();
        let tv = self.tv_service(&events).await?;
        let updated = tv
            .update_series_path(model, &source_path, &destination_path, move_files)
            .await?;
        self.handle_events(&events).await?;
        Ok(updated)
    }

    /// `PUT /series/editor` (`SeriesEditorController.SaveAll`).
    pub async fn bulk_edit(&self, changes: SeriesEditorChanges) -> SeriesResult<Vec<Series>> {
        let mut series = self.get_many(&changes.series_ids).await?;
        for s in &mut series {
            if let Some(m) = changes.monitored {
                s.monitored = m;
            }
            if let Some(m) = changes.monitor_new_items {
                s.monitor_new_items = m;
            }
            if let Some(q) = changes.quality_profile_id {
                s.quality_profile_id = q;
            }
            if let Some(t) = changes.series_type {
                s.series_type = t;
            }
            if let Some(f) = changes.season_folder {
                s.season_folder = f;
            }
            if let Some(r) = changes
                .root_folder_path
                .as_ref()
                .filter(|r| !r.trim().is_empty())
            {
                s.root_folder_path = Some(r.clone());
            }
            if let Some(tags) = &changes.tags {
                match changes.apply_tags {
                    ApplyTags::Add => s.tags.extend(tags.iter().copied()),
                    ApplyTags::Remove => {
                        for t in tags {
                            s.tags.remove(t);
                        }
                    }
                    ApplyTags::Replace => s.tags = tags.iter().copied().collect::<BTreeSet<_>>(),
                }
            }
            // `SeriesEditorValidator`.
            if let Some(root) = s.root_folder_path.as_deref() {
                if !is_path_valid(root, PathValidation::CurrentOs) {
                    return Err(SeriesError::Validation(vec![FieldFailure::new(
                        "RootFolderPath",
                        format!("Invalid Path: '{root}'"),
                    )
                    .with_code("PathValidator")
                    .with_value(root)]));
                }
            }
            if changes.quality_profile_id.is_some()
                && !self.quality_profile_exists(s.quality_profile_id).await?
            {
                return Err(SeriesError::Validation(vec![FieldFailure::new(
                    "QualityProfileId",
                    "Quality Profile does not exist",
                )
                .with_code("QualityProfileExistsValidator")
                .with_value(s.quality_profile_id.get())]));
            }
        }

        let events = CollectingEvents::default();
        let tv = self.tv_service(&events).await?;
        let updated = tv.update_many_series(series, changes.move_files).await?;
        self.handle_events(&events).await?;
        Ok(updated)
    }

    /// `POST /seasonpass` (`SeasonPassController.UpdateAll`).
    pub async fn season_pass(
        &self,
        updates: Vec<SeasonPassSeries>,
        monitoring: Option<MonitoringOptions>,
    ) -> SeriesResult<Vec<Series>> {
        let ids: Vec<SeriesId> = updates.iter().map(|u| u.id).collect();
        let stored = self.get_many(&ids).await?;
        let events = CollectingEvents::default();
        let tv = self.tv_service(&events).await?;
        let monitored_service =
            EpisodeMonitoredService::new(tv.clone(), Arc::new(DbEpisodeStore::new(self.pool())));
        let mut out = Vec::new();
        for update in updates {
            let mut series = stored
                .iter()
                .find(|s| s.id == update.id)
                .cloned()
                .ok_or(SeriesError::SeriesNotFound(update.id.get()))?;
            if let Some(m) = update.monitored {
                series.monitored = m;
            }
            if !update.seasons.is_empty() {
                for season in &mut series.seasons {
                    if let Some((_, m)) = update
                        .seasons
                        .iter()
                        .find(|(n, _)| *n == season.season_number)
                    {
                        season.monitored = *m;
                    }
                }
            }
            if monitoring.is_some_and(|o| o.monitor == MonitorType::None) {
                series.monitored = false;
            }
            monitored_service
                .set_episode_monitored_status(&mut series, monitoring, Utc::now())
                .await?;
            out.push(series);
        }
        self.handle_events(&events).await?;
        Ok(out)
    }

    // ---- Delete --------------------------------------------------------

    /// `DeleteSeries(ids, deleteFiles, addImportListExclusion)` and the
    /// `SeriesDeletedEvent` handlers: rows of the series, its folder (via
    /// the recycle bin) when `delete_files`, an import list exclusion when
    /// asked, and its media covers. Returns the deleted series.
    pub async fn delete(
        &self,
        ids: &[SeriesId],
        delete_files: bool,
        add_import_list_exclusion: bool,
    ) -> SeriesResult<Vec<Series>> {
        let series = self.get_many(ids).await?;
        let raw: Vec<i32> = series.iter().map(|s| s.id.get()).collect();
        delete_series_cascade(self.pool(), &raw).await?;

        if add_import_list_exclusion {
            let repo = ImportListExclusionRepository::new(self.pool());
            for s in &series {
                if repo.find_by_tvdb_id(s.tvdb_id).await?.is_none() {
                    repo.insert(ImportListExclusionRow {
                        id: 0,
                        tvdb_id: s.tvdb_id,
                        title: s.title.clone(),
                    })
                    .await?;
                }
            }
        }

        let recycle = ConfigRepository::new(self.pool())
            .get_value("recyclebin")
            .await?;
        let cleanup_days = ConfigRepository::new(self.pool())
            .get_value("recyclebincleanupdays")
            .await?
            .and_then(|v| v.parse().ok())
            .unwrap_or(7);
        let settings = RecycleBinSettings {
            path: recycle,
            cleanup_days,
        };
        let remaining = self.store().all_paths().await?;
        for s in &series {
            let covers = media_covers::series_cover_folder(&self.ctx, s.id.get());
            // `MediaFileDeletionService`: never delete a folder another
            // series lives in.
            let shared = remaining.iter().any(|(id, p)| {
                *id != s.id
                    && (crate::disk::path_ext::is_parent_path(&s.path, p)
                        || crate::disk::path_ext::path_equals(&s.path, p))
            });
            if delete_files && shared {
                tracing::error!(
                    "Series path: '{}' is a parent of or the same as another series, not deleting files.",
                    s.path
                );
            } else if delete_files && !s.path.trim().is_empty() {
                let path = s.path.clone();
                let settings = settings.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let disk = Arc::new(LocalDiskProvider::new());
                    if !disk.folder_exists(&path) {
                        return Ok(());
                    }
                    let transfer = Arc::new(crate::disk::transfer::DiskTransferService::new(
                        disk.clone(),
                    ));
                    RecycleBinProvider::new(disk, transfer).delete_folder(&settings, &path)
                })
                .await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!("Unable to delete series folder {}: {e}", s.path),
                    Err(e) => tracing::warn!("Unable to delete series folder {}: {e}", s.path),
                }
            }
            if tokio::fs::metadata(&covers).await.is_ok() {
                if let Err(e) = tokio::fs::remove_dir_all(&covers).await {
                    tracing::warn!("Unable to delete media covers {}: {e}", covers.display());
                }
            }
        }

        // `NotificationService.Handle(SeriesDeletedEvent)`, then
        // `DeleteCompletedEvent` (files deleted) → `ProcessQueue`.
        if !series.is_empty() {
            let input = crate::services::maintenance::notifications::SeriesDeleteInput {
                series: series.clone(),
                delete_files,
            };
            let dispatcher =
                crate::services::maintenance::notifications::NotificationDispatcher::new(&self.ctx);
            crate::services::maintenance::notifications::dispatch_in_background(
                &self.ctx,
                async move {
                    dispatcher.on_series_delete(&input).await;
                    if input.delete_files {
                        dispatcher.process_queue().await;
                    }
                },
            );
        }
        Ok(series)
    }
}

/// Startup work for the series area (upstream `ClearStalePendingPaths` on
/// `ApplicationStartedEvent`).
pub async fn on_startup(ctx: &AppContext) -> SeriesResult<()> {
    let service = SeriesService::new(ctx);
    let events = CollectingEvents::default();
    let tv = service.tv_service(&events).await?;
    let cleared = tv.clear_stale_pending_paths().await?;
    if !cleared.is_empty() {
        tracing::info!("Cleared stale pending paths of {} series", cleared.len());
    }
    Ok(())
}

/// Scene mappings grouped by TVDB id as `AlternateTitle`s.
fn group_alternate_titles(
    mappings: Vec<sonarr_db::repositories::media::SceneMappingRow>,
) -> HashMap<i32, Vec<AlternateTitle>> {
    let mut out: HashMap<i32, Vec<AlternateTitle>> = HashMap::new();
    for m in mappings {
        let comment = match m.comment.filter(|c| !c.trim().is_empty()) {
            None if m
                .filter_regex
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty()) =>
            {
                Some("Limited matching".to_string())
            }
            c => c,
        };
        out.entry(m.tvdb_id).or_default().push(AlternateTitle {
            title: m.title,
            season_number: m.season_number,
            scene_season_number: m.scene_season_number,
            scene_origin: m.scene_origin,
            comment,
        });
    }
    out
}
