//! The log database (`logs.db`): `Logs` (upstream
//! `Instrumentation/LogRepository.cs` and `DatabaseTarget`) and
//! `UpdateHistory` (upstream `Update/History/UpdateHistoryRepository.cs`).
//! Open the pool with [`DbKind::Log`](crate::DbKind::Log).

use chrono::{DateTime, TimeDelta, Utc};

use super::base::{table_row, Page, PagingSpec, Plain, Repository, Utc_};
use crate::encoding::DbDateTime;
use crate::error::DbResult;

/// NLog level names as upstream stores them in `Logs.Level`, most severe
/// first.
pub const LOG_LEVELS: [&str; 6] = ["Fatal", "Error", "Warn", "Info", "Debug", "Trace"];

/// A row of `Logs` (upstream `Log`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogRow {
    pub id: i32,
    /// Already cleansed of secrets by the writer (upstream
    /// `CleanseLogMessage`).
    pub message: String,
    pub time: DateTime<Utc>,
    /// Logger name with a leading `NzbDrone.` removed.
    pub logger: String,
    pub exception: Option<String>,
    pub exception_type: Option<String>,
    /// One of [`LOG_LEVELS`].
    pub level: String,
}

table_row!(LogRow, "Logs", {
    message: "Message" => Plain,
    time: "Time" => Utc_,
    logger: "Logger" => Plain,
    exception: "Exception" => Plain,
    exception_type: "ExceptionType" => Plain,
    level: "Level" => Plain,
});

/// Upstream `LogRepository`.
pub type LogRepository = Repository<LogRow>;

/// The level names a `level` filter of the logs API selects: `"warn"`
/// selects Fatal, Error and Warn. `None` (no filter) for an unknown or
/// missing filter, as upstream's `LogController` (which matches the
/// lower-case names exactly).
pub fn levels_for_filter(level: &str) -> Option<&'static [&'static str]> {
    let count = match level {
        "fatal" => 1,
        "error" => 2,
        "warn" => 3,
        "info" => 4,
        "debug" => 5,
        "trace" => 6,
        _ => return None,
    };
    Some(&LOG_LEVELS[..count])
}

impl Repository<LogRow> {
    /// One page of log rows, filtered by the API's `level` parameter
    /// ([`levels_for_filter`]). Upstream's API sorts by `Id` when asked for
    /// `time`; that mapping belongs to the API layer.
    pub async fn paged_with_level(
        &self,
        spec: &PagingSpec,
        level: Option<&str>,
    ) -> DbResult<Page<LogRow>> {
        match level.and_then(levels_for_filter) {
            Some(levels) => {
                let placeholders = vec!["?"; levels.len()].join(", ");
                self.paged_where(spec, &format!("\"Level\" IN ({placeholders})"), levels)
                    .await
            }
            None => self.get_paged(spec).await,
        }
    }

    /// Delete rows from before the start of the day seven days ago (UTC)
    /// and `VACUUM` (upstream `Trim`).
    pub async fn trim(&self) -> DbResult<u64> {
        self.trim_older_than_days(7).await
    }

    /// Delete rows with `Time <= (now - days)` truncated to midnight UTC,
    /// then `VACUUM`.
    pub async fn trim_older_than_days(&self, days: i64) -> DbResult<u64> {
        let cutoff = (Utc::now() - TimeDelta::days(days))
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|d| d.and_utc())
            .unwrap_or_else(Utc::now);
        let deleted = self.delete_up_to(cutoff).await?;
        self.vacuum().await?;
        Ok(deleted)
    }

    /// Delete rows with `Time <= cutoff`.
    pub async fn delete_up_to(&self, cutoff: DateTime<Utc>) -> DbResult<u64> {
        let result = sqlx::query(r#"DELETE FROM "Logs" WHERE "Time" <= ?"#)
            .bind(DbDateTime(cutoff))
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected())
    }

    /// Delete every row and `VACUUM` (upstream `ClearLogCommand`).
    pub async fn clear(&self) -> DbResult<()> {
        self.purge(true).await
    }
}

/// `UpdateHistoryEventType` values.
pub mod update_history_event_type {
    pub const UNKNOWN: i32 = 0;
    pub const INITIATED: i32 = 1;
    pub const INSTALLED: i32 = 2;
}

/// A row of `UpdateHistory` (upstream `UpdateHistory`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateHistoryRow {
    pub id: i32,
    pub date: DateTime<Utc>,
    /// `System.Version` text, e.g. `4.0.0.1`.
    pub version: String,
    /// See [`update_history_event_type`].
    pub event_type: i32,
}

table_row!(UpdateHistoryRow, "UpdateHistory", {
    date: "Date" => Utc_,
    version: "Version" => Plain,
    event_type: "EventType" => Plain,
});

/// Upstream `UpdateHistoryRepository`.
pub type UpdateHistoryRepository = Repository<UpdateHistoryRow>;

impl Repository<UpdateHistoryRow> {
    /// Every `Installed` entry, newest first. Sorted in Rust on the parsed
    /// date, as upstream sorts in memory (the stored text does not sort
    /// correctly when fraction lengths differ).
    async fn installed_newest_first(&self) -> DbResult<Vec<UpdateHistoryRow>> {
        let mut rows = self
            .query_where("\"EventType\" = ?", "", |q| {
                q.bind(update_history_event_type::INSTALLED)
            })
            .await?;
        rows.sort_by_key(|r| std::cmp::Reverse(r.date));
        Ok(rows)
    }

    /// The most recent `Installed` entry (upstream `LastInstalled`).
    pub async fn last_installed(&self) -> DbResult<Option<UpdateHistoryRow>> {
        Ok(self.installed_newest_first().await?.into_iter().next())
    }

    /// The `Installed` entry before the most recent one (upstream
    /// `PreviouslyInstalled`).
    pub async fn previously_installed(&self) -> DbResult<Option<UpdateHistoryRow>> {
        Ok(self.installed_newest_first().await?.into_iter().nth(1))
    }

    /// `Installed` entries with `Date >= since`, oldest first (upstream
    /// `InstalledSince`).
    pub async fn installed_since(&self, since: DateTime<Utc>) -> DbResult<Vec<UpdateHistoryRow>> {
        let mut rows = self.installed_newest_first().await?;
        rows.retain(|r| r.date >= since);
        rows.reverse();
        Ok(rows)
    }
}
