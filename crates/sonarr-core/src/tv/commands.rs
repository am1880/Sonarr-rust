//! Upstream `Tv/Commands/*` as plain data, plus the search commands the
//! series handlers queue (`IndexerSearch/*Command`).

use serde::{Deserialize, Serialize};

use crate::ids::{EpisodeId, SeriesId};

/// Upstream `CommandTrigger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandTrigger {
    #[default]
    Unspecified,
    Manual,
    Scheduled,
}

/// Upstream `RefreshSeriesCommand` (`name: "RefreshSeries"`). An empty
/// `series_ids` refreshes every series (and updates the scheduled task).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefreshSeriesCommand {
    pub series_ids: Vec<SeriesId>,
    pub is_new_series: bool,
}

impl RefreshSeriesCommand {
    /// Refresh the given series.
    pub fn new(series_ids: Vec<SeriesId>, is_new_series: bool) -> Self {
        Self {
            series_ids,
            is_new_series,
        }
    }

    /// Refresh every series.
    pub fn all() -> Self {
        Self::default()
    }

    /// Upstream `UpdateScheduledTask`.
    pub fn updates_scheduled_task(&self) -> bool {
        self.series_ids.is_empty()
    }
}

/// Upstream `MoveSeriesCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MoveSeriesCommand {
    pub series_id: SeriesId,
    pub source_path: String,
    pub destination_path: String,
}

/// Upstream `BulkMoveSeries` (equality by series id only, as upstream).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BulkMoveSeries {
    pub series_id: SeriesId,
    pub source_path: String,
}

impl PartialEq for BulkMoveSeries {
    fn eq(&self, other: &Self) -> bool {
        self.series_id == other.series_id
    }
}

impl Eq for BulkMoveSeries {}

impl std::hash::Hash for BulkMoveSeries {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.series_id.hash(state);
    }
}

/// Upstream `BulkMoveSeriesCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BulkMoveSeriesCommand {
    pub series: Vec<BulkMoveSeries>,
    pub destination_root_folder: String,
}

/// Commands the series services queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TvCommand {
    RefreshSeries(RefreshSeriesCommand),
    MoveSeries(MoveSeriesCommand),
    BulkMoveSeries(BulkMoveSeriesCommand),
    /// Upstream `SeriesSearchCommand`.
    SeriesSearch {
        series_id: SeriesId,
    },
    /// Upstream `MissingEpisodeSearchCommand(seriesId)`.
    MissingEpisodeSearch {
        series_id: SeriesId,
    },
    /// Upstream `CutoffUnmetEpisodeSearchCommand(seriesId)`.
    CutoffUnmetEpisodeSearch {
        series_id: SeriesId,
    },
    /// Upstream `EpisodeSearchCommand(episodeIds)`.
    EpisodeSearch {
        episode_ids: Vec<EpisodeId>,
    },
}

impl TvCommand {
    /// Upstream command name (`Command.Name`).
    pub fn name(&self) -> &'static str {
        match self {
            Self::RefreshSeries(_) => "RefreshSeries",
            Self::MoveSeries(_) => "MoveSeries",
            Self::BulkMoveSeries(_) => "BulkMoveSeries",
            Self::SeriesSearch { .. } => "SeriesSearch",
            Self::MissingEpisodeSearch { .. } => "MissingEpisodeSearch",
            Self::CutoffUnmetEpisodeSearch { .. } => "CutoffUnmetEpisodeSearch",
            Self::EpisodeSearch { .. } => "EpisodeSearch",
        }
    }

    /// The series ids this command moves, if it is a (bulk) move.
    pub fn moved_series_ids(&self) -> Vec<SeriesId> {
        match self {
            Self::MoveSeries(c) => vec![c.series_id],
            Self::BulkMoveSeries(c) => c.series.iter().map(|s| s.series_id).collect(),
            _ => Vec::new(),
        }
    }
}

/// Upstream `SeriesService.GetSeriesIdsWithPendingMove`: series with a
/// queued or started (bulk) move. `active_commands` must only hold commands
/// whose status is queued or started.
pub fn series_ids_with_pending_move<'a, I>(
    active_commands: I,
) -> std::collections::BTreeSet<SeriesId>
where
    I: IntoIterator<Item = &'a TvCommand>,
{
    active_commands
        .into_iter()
        .flat_map(TvCommand::moved_series_ids)
        .collect()
}
