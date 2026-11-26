//! Provider status tables (upstream `ThingiProvider/Status/ProviderStatusRepository.cs`):
//! `IndexerStatus`, `DownloadClientStatus`, `NotificationStatus`,
//! `ImportListStatus`. Each has a unique index on `ProviderId`.

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::base::{table_row, Bool, JsonOpt, Plain, Repository, Table, UtcOpt};
use crate::error::DbResult;

/// A row of `IndexerStatus` (upstream `IndexerStatus`).
///
/// Upstream's model has no cookie columns at schema 241 (they were dropped
/// long ago); only `LastRssSyncReleaseInfo` is indexer specific.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IndexerStatusRow {
    pub id: i32,
    pub provider_id: i32,
    pub initial_failure: Option<DateTime<Utc>>,
    pub most_recent_failure: Option<DateTime<Utc>>,
    pub escalation_level: i32,
    pub disabled_till: Option<DateTime<Utc>>,
    /// The newest release seen by the last RSS sync, as upstream's
    /// `ReleaseInfo` JSON document (camelCase; enums as camelCase strings,
    /// `indexerFlags` as comma-separated flag names). The indexer crate owns
    /// its shape.
    pub last_rss_sync_release_info: Option<Value>,
}

table_row!(IndexerStatusRow, "IndexerStatus", {
    provider_id: "ProviderId" => Plain,
    initial_failure: "InitialFailure" => UtcOpt,
    most_recent_failure: "MostRecentFailure" => UtcOpt,
    escalation_level: "EscalationLevel" => Plain,
    disabled_till: "DisabledTill" => UtcOpt,
    last_rss_sync_release_info: "LastRssSyncReleaseInfo" => JsonOpt,
});

/// A row of `DownloadClientStatus`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadClientStatusRow {
    pub id: i32,
    pub provider_id: i32,
    pub initial_failure: Option<DateTime<Utc>>,
    pub most_recent_failure: Option<DateTime<Utc>>,
    pub escalation_level: i32,
    pub disabled_till: Option<DateTime<Utc>>,
}

table_row!(DownloadClientStatusRow, "DownloadClientStatus", {
    provider_id: "ProviderId" => Plain,
    initial_failure: "InitialFailure" => UtcOpt,
    most_recent_failure: "MostRecentFailure" => UtcOpt,
    escalation_level: "EscalationLevel" => Plain,
    disabled_till: "DisabledTill" => UtcOpt,
});

/// A row of `NotificationStatus`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotificationStatusRow {
    pub id: i32,
    pub provider_id: i32,
    pub initial_failure: Option<DateTime<Utc>>,
    pub most_recent_failure: Option<DateTime<Utc>>,
    pub escalation_level: i32,
    pub disabled_till: Option<DateTime<Utc>>,
}

table_row!(NotificationStatusRow, "NotificationStatus", {
    provider_id: "ProviderId" => Plain,
    initial_failure: "InitialFailure" => UtcOpt,
    most_recent_failure: "MostRecentFailure" => UtcOpt,
    escalation_level: "EscalationLevel" => Plain,
    disabled_till: "DisabledTill" => UtcOpt,
});

/// A row of `ImportListStatus`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportListStatusRow {
    pub id: i32,
    pub provider_id: i32,
    pub initial_failure: Option<DateTime<Utc>>,
    pub most_recent_failure: Option<DateTime<Utc>>,
    pub escalation_level: i32,
    pub disabled_till: Option<DateTime<Utc>>,
    pub last_info_sync: Option<DateTime<Utc>>,
    pub has_removed_item_since_last_clean: bool,
}

table_row!(ImportListStatusRow, "ImportListStatus", {
    provider_id: "ProviderId" => Plain,
    initial_failure: "InitialFailure" => UtcOpt,
    most_recent_failure: "MostRecentFailure" => UtcOpt,
    escalation_level: "EscalationLevel" => Plain,
    disabled_till: "DisabledTill" => UtcOpt,
    last_info_sync: "LastInfoSync" => UtcOpt,
    has_removed_item_since_last_clean: "HasRemovedItemSinceLastClean" => Bool,
});

/// Status rows: the methods of upstream `ProviderStatusRepository<T>`.
pub trait ProviderStatusTable: Table {}

impl ProviderStatusTable for IndexerStatusRow {}
impl ProviderStatusTable for DownloadClientStatusRow {}
impl ProviderStatusTable for NotificationStatusRow {}
impl ProviderStatusTable for ImportListStatusRow {}

/// Upstream `IndexerStatusRepository`.
pub type IndexerStatusRepository = Repository<IndexerStatusRow>;
/// Upstream `DownloadClientStatusRepository`.
pub type DownloadClientStatusRepository = Repository<DownloadClientStatusRow>;
/// Upstream `NotificationStatusRepository`.
pub type NotificationStatusRepository = Repository<NotificationStatusRow>;
/// Upstream `ImportListStatusRepository`.
pub type ImportListStatusRepository = Repository<ImportListStatusRow>;

impl<R: ProviderStatusTable> Repository<R> {
    /// The status of provider `provider_id`, if any (upstream
    /// `FindByProviderId`).
    pub async fn find_by_provider_id(&self, provider_id: i32) -> DbResult<Option<R>> {
        Ok(self
            .query_where("\"ProviderId\" = ?", "", |q| q.bind(provider_id))
            .await?
            .into_iter()
            .next())
    }

    /// Delete the status of provider `provider_id` (upstream
    /// `DeleteByProviderId`).
    pub async fn delete_by_provider_id(&self, provider_id: i32) -> DbResult<()> {
        self.delete_by_int_column("ProviderId", &[provider_id])
            .await?;
        Ok(())
    }
}
