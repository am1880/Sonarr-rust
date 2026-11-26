//! Provider definitions: `Indexers`, `DownloadClients`, `Notifications`,
//! `ImportLists`, `Metadata` (upstream `ThingiProvider/ProviderRepository.cs`
//! and the per-type repositories).
//!
//! # Settings
//!
//! `Settings` is the provider's settings document as a [`serde_json::Value`];
//! the provider crates own its shape. `ConfigContract` names the settings
//! class (`NewznabSettings`) and `Implementation` the provider (`Newznab`).
//! As upstream's `ProviderRepository.Query`, a NULL or blank `Settings`
//! reads as `Value::Null` (upstream `NullConfig`); resolving the contract,
//! and falling back to `NullConfig` for an unknown one, is the caller's job.
//! Written as System.Text.Json-style indented JSON
//! ([`to_upstream_json`](super::base::to_upstream_json)); `Value::Null` is
//! written as SQL NULL where the column allows it and as `{}` (serialised
//! `NullConfig`) where it does not.
//!
//! Settings hold credentials: never log them.
//!
//! # Tags
//!
//! `HashSet<int>` columns are `BTreeSet<i32>`: NULL reads as empty, written
//! as an indented JSON array.

use std::collections::BTreeSet;

use serde_json::Value;

use super::base::{
    table_row, Bool, BoolOrFalse, IntOrZero, JsonNullable, JsonRequired, Plain, Repository, Tags,
};
use crate::error::DbResult;

/// A row of `Indexers` (upstream `IndexerDefinition`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IndexerRow {
    pub id: i32,
    pub name: String,
    pub implementation: String,
    /// Settings document; see the module docs.
    pub settings: Value,
    /// Settings class name, e.g. `NewznabSettings` (nullable column).
    pub config_contract: Option<String>,
    /// Nullable column; NULL reads as `false`.
    pub enable_rss: bool,
    /// Nullable column; NULL reads as `false`.
    pub enable_automatic_search: bool,
    pub enable_interactive_search: bool,
    /// 1 (highest) to 50; upstream default 25.
    pub priority: i32,
    pub tags: BTreeSet<i32>,
    /// Download client to use, 0 = any.
    pub download_client_id: i32,
    pub season_search_maximum_single_episode_age: i32,
}

table_row!(IndexerRow, "Indexers", {
    name: "Name" => Plain,
    implementation: "Implementation" => Plain,
    settings: "Settings" => JsonNullable,
    config_contract: "ConfigContract" => Plain,
    enable_rss: "EnableRss" => BoolOrFalse,
    enable_automatic_search: "EnableAutomaticSearch" => BoolOrFalse,
    enable_interactive_search: "EnableInteractiveSearch" => Bool,
    priority: "Priority" => Plain,
    tags: "Tags" => Tags,
    download_client_id: "DownloadClientId" => Plain,
    season_search_maximum_single_episode_age: "SeasonSearchMaximumSingleEpisodeAge" => Plain,
});

/// A row of `DownloadClients` (upstream `DownloadClientDefinition`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadClientRow {
    pub id: i32,
    pub enable: bool,
    pub name: String,
    pub implementation: String,
    /// Settings document (NOT NULL column); see the module docs.
    pub settings: Value,
    pub config_contract: String,
    /// 1 (highest) to 50; upstream default 1.
    pub priority: i32,
    /// May hold the text `'false'` after upstream migration 158; read
    /// tolerantly, written as 0/1.
    pub remove_completed_downloads: bool,
    pub remove_failed_downloads: bool,
    pub tags: BTreeSet<i32>,
}

table_row!(DownloadClientRow, "DownloadClients", {
    enable: "Enable" => Bool,
    name: "Name" => Plain,
    implementation: "Implementation" => Plain,
    settings: "Settings" => JsonRequired,
    config_contract: "ConfigContract" => Plain,
    priority: "Priority" => Plain,
    remove_completed_downloads: "RemoveCompletedDownloads" => Bool,
    remove_failed_downloads: "RemoveFailedDownloads" => Bool,
    tags: "Tags" => Tags,
});

/// A row of `Notifications` (upstream `NotificationDefinition`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotificationRow {
    pub id: i32,
    pub name: String,
    pub on_grab: bool,
    pub on_download: bool,
    /// Settings document (NOT NULL column); see the module docs.
    pub settings: Value,
    pub implementation: String,
    pub config_contract: Option<String>,
    /// Nullable column; NULL reads as `false`.
    pub on_upgrade: bool,
    pub tags: BTreeSet<i32>,
    pub on_rename: bool,
    pub on_health_issue: bool,
    pub include_health_warnings: bool,
    pub on_series_delete: bool,
    pub on_episode_file_delete: bool,
    pub on_episode_file_delete_for_upgrade: bool,
    pub on_application_update: bool,
    pub on_manual_interaction_required: bool,
    pub on_series_add: bool,
    pub on_health_restored: bool,
    pub on_import_complete: bool,
}

table_row!(NotificationRow, "Notifications", {
    name: "Name" => Plain,
    on_grab: "OnGrab" => Bool,
    on_download: "OnDownload" => Bool,
    settings: "Settings" => JsonRequired,
    implementation: "Implementation" => Plain,
    config_contract: "ConfigContract" => Plain,
    on_upgrade: "OnUpgrade" => BoolOrFalse,
    tags: "Tags" => Tags,
    on_rename: "OnRename" => Bool,
    on_health_issue: "OnHealthIssue" => Bool,
    include_health_warnings: "IncludeHealthWarnings" => Bool,
    on_series_delete: "OnSeriesDelete" => Bool,
    on_episode_file_delete: "OnEpisodeFileDelete" => Bool,
    on_episode_file_delete_for_upgrade: "OnEpisodeFileDeleteForUpgrade" => Bool,
    on_application_update: "OnApplicationUpdate" => Bool,
    on_manual_interaction_required: "OnManualInteractionRequired" => Bool,
    on_series_add: "OnSeriesAdd" => Bool,
    on_health_restored: "OnHealthRestored" => Bool,
    on_import_complete: "OnImportComplete" => Bool,
});

/// A row of `ImportLists` (upstream `ImportListDefinition`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportListRow {
    pub id: i32,
    pub name: String,
    pub implementation: String,
    /// Settings document; see the module docs.
    pub settings: Value,
    pub config_contract: Option<String>,
    /// Nullable column; NULL reads as `false`.
    pub enable_automatic_add: bool,
    pub root_folder_path: String,
    /// `MonitorTypes`: Unknown=0, All=1, Future=2, Missing=3, Existing=4,
    /// FirstSeason=5, LastSeason=6, LatestSeason=7, Pilot=8, Recent=9,
    /// MonitorSpecials=10, UnmonitorSpecials=11, None=12, Skip=13.
    pub should_monitor: i32,
    pub quality_profile_id: i32,
    pub tags: BTreeSet<i32>,
    /// `SeriesTypes`: Standard=0, Daily=1, Anime=2.
    pub series_type: i32,
    pub season_folder: bool,
    pub search_for_missing_episodes: bool,
    /// `NewItemMonitorTypes`: All=0, None=1.
    pub monitor_new_items: i32,
    /// Language id; NULL reads as Unknown (0).
    pub language: i32,
    /// `TagExistingType`: None=0, Add=1, Sync=2.
    pub tag_existing: i32,
}

table_row!(ImportListRow, "ImportLists", {
    name: "Name" => Plain,
    implementation: "Implementation" => Plain,
    settings: "Settings" => JsonNullable,
    config_contract: "ConfigContract" => Plain,
    enable_automatic_add: "EnableAutomaticAdd" => BoolOrFalse,
    root_folder_path: "RootFolderPath" => Plain,
    should_monitor: "ShouldMonitor" => Plain,
    quality_profile_id: "QualityProfileId" => Plain,
    tags: "Tags" => Tags,
    series_type: "SeriesType" => Plain,
    season_folder: "SeasonFolder" => Bool,
    search_for_missing_episodes: "SearchForMissingEpisodes" => Bool,
    monitor_new_items: "MonitorNewItems" => Plain,
    language: "Language" => IntOrZero,
    tag_existing: "TagExisting" => Plain,
});

/// A row of `Metadata` (upstream `MetadataDefinition`; it has no `Tags`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MetadataRow {
    pub id: i32,
    pub enable: bool,
    pub name: String,
    pub implementation: String,
    /// Settings document (NOT NULL column); see the module docs.
    pub settings: Value,
    pub config_contract: String,
}

table_row!(MetadataRow, "Metadata", {
    enable: "Enable" => Bool,
    name: "Name" => Plain,
    implementation: "Implementation" => Plain,
    settings: "Settings" => JsonRequired,
    config_contract: "ConfigContract" => Plain,
});

/// Upstream `IndexerRepository`.
pub type IndexerRepository = Repository<IndexerRow>;
/// Upstream `DownloadClientRepository`.
pub type DownloadClientRepository = Repository<DownloadClientRow>;
/// Upstream `NotificationRepository`.
pub type NotificationRepository = Repository<NotificationRow>;
/// Upstream `ImportListRepository`.
pub type ImportListRepository = Repository<ImportListRow>;
/// Upstream `MetadataRepository`.
pub type MetadataRepository = Repository<MetadataRow>;

impl Repository<IndexerRow> {
    /// The indexer named exactly `name` (case-sensitive, as upstream's
    /// `FindByName`).
    pub async fn find_by_name(&self, name: &str) -> DbResult<Option<IndexerRow>> {
        let name = name.to_owned();
        Ok(self
            .query_where("\"Name\" = ?", "", |q| q.bind(name))
            .await?
            .into_iter()
            .next())
    }
}

impl Repository<NotificationRow> {
    /// Write only `Settings` (upstream `UpdateSettings`).
    pub async fn update_settings(&self, row: &NotificationRow) -> DbResult<()> {
        self.set_fields(row, &["Settings"]).await
    }
}

impl Repository<ImportListRow> {
    /// Write only `Settings` (upstream `UpdateSettings`).
    pub async fn update_settings(&self, row: &ImportListRow) -> DbResult<()> {
        self.set_fields(row, &["Settings"]).await
    }
}
