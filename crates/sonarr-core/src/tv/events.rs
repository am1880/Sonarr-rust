//! Upstream `Tv/Events/*` as one enum published through
//! [`super::ports::TvEventSink`].

use crate::ids::SeriesId;
use crate::models::{Episode, Series};

/// Upstream `SeriesScanSkippedReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesScanSkippedReason {
    RootFolderDoesNotExist,
    RootFolderIsEmpty,
    NeverRescanAfterRefresh,
    RescanAfterManualRefreshOnly,
}

/// Events published by the series services. Variants carry whole series
/// (like upstream's event objects); events are rare, so size is not a
/// concern.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum TvEvent {
    /// `SeriesAddedEvent`.
    SeriesAdded(Series),
    /// `SeriesImportedEvent` (bulk add).
    SeriesImported(Vec<SeriesId>),
    /// `SeriesAddCompletedEvent`.
    SeriesAddCompleted(Series),
    /// `SeriesEditedEvent`.
    SeriesEdited {
        series: Series,
        old_series: Series,
        episodes_changed: bool,
    },
    /// `SeriesBulkEditedEvent`.
    SeriesBulkEdited(Vec<Series>),
    /// `SeriesUpdatedEvent` (after a refresh).
    SeriesUpdated(Series),
    /// `SeriesRefreshStartingEvent`.
    SeriesRefreshStarting { manual_trigger: bool },
    /// `SeriesRefreshCompleteEvent`.
    SeriesRefreshComplete,
    /// `EpisodeInfoRefreshedEvent`.
    EpisodeInfoRefreshed {
        series: Series,
        added: Vec<Episode>,
        updated: Vec<Episode>,
        removed: Vec<Episode>,
    },
    /// `SeriesScanSkippedEvent`.
    SeriesScanSkipped {
        series: Series,
        reason: SeriesScanSkippedReason,
    },
    /// `SeriesMovedEvent`.
    SeriesMoved {
        series: Series,
        source_path: String,
        destination_path: String,
    },
    /// `SeriesEpisodesMonitoredChangedEvent`.
    SeriesEpisodesMonitoredChanged(Vec<SeriesId>),
}
