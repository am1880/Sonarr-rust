//! Import list items, list types and errors (upstream
//! `Parser/Model/ImportListItemInfo.cs`, `ImportListType.cs`,
//! `ListSyncLevelType.cs`, `Exceptions/ImportListException.cs`).

use std::time::Duration;

use chrono::{DateTime, Datelike, Utc};
use sonarr_db::repositories::providers::ImportListItemRow;

use crate::models::Season;
use crate::services::providers::ProviderFailure;

/// Upstream `ImportListType` (the UI groups the add dialog by it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ImportListType {
    #[default]
    Program = 0,
    Plex = 1,
    Trakt = 2,
    Simkl = 3,
    Other = 4,
    Advanced = 5,
}

/// Upstream `ListSyncLevelType` (`Config.ListSyncLevel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListSyncLevel {
    #[default]
    Disabled,
    LogOnly,
    KeepAndUnmonitor,
    KeepAndTag,
}

impl ListSyncLevel {
    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::LogOnly,
            2 => Self::KeepAndUnmonitor,
            3 => Self::KeepAndTag,
            _ => Self::Disabled,
        }
    }
}

/// One series found on a list (upstream `ImportListItemInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportListItem {
    pub id: i32,
    pub import_list_id: i32,
    /// Name of the list definition (not persisted).
    pub import_list: String,
    pub title: String,
    pub year: i32,
    pub tvdb_id: i32,
    pub tmdb_id: i32,
    pub imdb_id: Option<String>,
    pub mal_id: i32,
    pub ani_list_id: i32,
    pub release_date: Option<DateTime<Utc>>,
    /// Season monitoring from the source (not persisted).
    pub seasons: Vec<Season>,
}

impl ImportListItem {
    pub fn imdb(&self) -> Option<&str> {
        self.imdb_id.as_deref().filter(|i| !i.trim().is_empty())
    }

    pub(crate) fn from_row(row: ImportListItemRow) -> Self {
        Self {
            id: row.id,
            import_list_id: row.import_list_id,
            import_list: String::new(),
            title: row.title,
            year: row.year,
            tvdb_id: row.tvdb_id,
            tmdb_id: row.tmdb_id,
            imdb_id: row.imdb_id,
            mal_id: row.mal_id,
            ani_list_id: row.ani_list_id,
            // Upstream writes `DateTime.MinValue` for "no date".
            release_date: row.release_date.filter(|d| d.year() > 1),
            seasons: Vec::new(),
        }
    }

    pub(crate) fn to_row(&self) -> ImportListItemRow {
        ImportListItemRow {
            id: self.id,
            import_list_id: self.import_list_id,
            title: self.title.clone(),
            tvdb_id: self.tvdb_id,
            year: self.year,
            tmdb_id: self.tmdb_id,
            imdb_id: self.imdb_id.clone(),
            mal_id: self.mal_id,
            ani_list_id: self.ani_list_id,
            release_date: Some(self.release_date.unwrap_or_else(dotnet_min_date)),
        }
    }
}

/// `DateTime.MinValue` as upstream stores it.
pub(crate) fn dotnet_min_date() -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(-62_135_596_800, 0).unwrap_or(DateTime::<Utc>::MIN_UTC)
}

/// Why fetching or testing a list failed; decides how the failure is
/// recorded in `ImportListStatus` (upstream `HttpImportListBase.FetchItems`).
#[derive(Debug, Clone, thiserror::Error)]
pub enum ImportListError {
    /// Name resolution / connection failures: recorded without escalation.
    #[error("{0}")]
    Connection(String),
    /// HTTP status >= 400 (upstream `HttpException`).
    #[error("HTTP request failed: [{status}] {message}")]
    Http { status: u16, message: String },
    /// 429 (upstream `TooManyRequestsException`): back off at least
    /// `retry_after` (one hour when the server gives none).
    #[error("Too many requests")]
    TooManyRequests { retry_after: Option<Duration> },
    /// The response was unusable (upstream `ImportListException`).
    #[error("{0}")]
    Response(String),
    /// Settings rejected (upstream `ValidationException`).
    #[error("{}", .0.iter().map(|f| f.error_message.clone()).collect::<Vec<_>>().join("; "))]
    Validation(Vec<ProviderFailure>),
    /// A bad action request (upstream `BadRequestException`).
    #[error("{0}")]
    BadRequest(String),
    /// Nothing changed on the source since the last sync (Simkl): no
    /// items, counted as a failure so nothing is cleaned, but not recorded
    /// in the status.
    #[error("no changes since the last sync")]
    Unchanged,
    #[error("{0}")]
    Other(String),
}

/// Result of the import list providers.
pub type ImportListResult<T> = Result<T, ImportListError>;

/// Upstream `ImportListFetchResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchResult {
    pub series: Vec<ImportListItem>,
    pub any_failure: bool,
}
