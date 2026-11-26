//! Services for the `library` feature area: the work behind the series
//! commands.
//!
//! | Command | Upstream | Here |
//! |---|---|---|
//! | `RefreshSeries` | `Tv/RefreshSeriesService`, `MediaCover/MediaCoverService`, `SeriesScannedHandler`, `EpisodeRefreshedService` | [`refresh`], [`covers`] |
//! | `RenameFiles`, `RenameSeries` | `MediaFiles/RenameEpisodeFileService` | [`rename`] |
//! | `MoveSeries`, `BulkMoveSeries` | `Tv/MoveSeriesService` | [`move_series`] |

pub mod covers;
pub mod move_series;
pub mod refresh;
pub mod rename;

use crate::services::commands::HandlerRegistry;

pub use refresh::{queue_rescan, series_scanned, start_scan_listener};
pub use rename::{rename_previews, RenamePreview};

/// Names of the commands this area handles.
pub const HANDLED_COMMANDS: &[&str] = &[
    "RefreshSeries",
    "RenameFiles",
    "RenameSeries",
    "MoveSeries",
    "BulkMoveSeries",
];

/// Registers this area's command handlers.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    registry.register_fn("RefreshSeries", |ctx, command| async move {
        refresh::refresh_series(&ctx, &command).await
    });
    registry.register_fn("RenameFiles", |ctx, command| async move {
        rename::execute_rename_files(&ctx, &command).await
    });
    registry.register_fn("RenameSeries", |ctx, command| async move {
        rename::execute_rename_series(&ctx, &command).await
    });
    registry.register_fn("MoveSeries", |ctx, command| async move {
        move_series::move_series(&ctx, &command).await
    });
    registry.register_fn("BulkMoveSeries", |ctx, command| async move {
        move_series::move_series(&ctx, &command).await
    });
}
