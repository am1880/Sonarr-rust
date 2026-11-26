//! Services for the `releases` feature area: the release pipeline from
//! indexers to download clients.
//!
//! | Upstream | Here |
//! |---|---|
//! | `Indexers/FetchAndParseRssService.cs` (+ `HttpIndexerBase` status bookkeeping) | [`fetch`] |
//! | `IndexerSearch/ReleaseSearchService.cs` | [`search`] |
//! | `DecisionEngine/DownloadDecisionMaker.cs` wiring, `DownloadDecisionPriorizationService` | [`decisions`] |
//! | `Download/ProcessDownloadDecisions.cs` | [`process`] |
//! | `Download/DownloadService.cs` | [`download`] |
//! | `Download/Pending/PendingReleaseService.cs` (storing / reprocessing) | [`pending`] |
//! | `Indexers/RssSyncService.cs`, `IndexerSearch/*SearchService.cs` | [`handlers`] |
//! | `ReleaseController`, `ReleasePushController`, `QueueActionController.Grab` | [`interactive`] |
//!
//! The indexer crate's wire types are mapped in [`convert`].

pub mod convert;
pub mod decisions;
pub mod download;
mod error;
pub mod fetch;
pub mod handlers;
pub mod interactive;
pub mod pending;
pub mod process;
pub mod progress;
pub mod search;

pub use error::{ReleaseError, ReleaseResult};
pub use process::{ProcessedDecisionResult, ProcessedDecisions};
pub use progress::Progress;

use crate::services::commands::HandlerRegistry;

/// Registers this area's command handlers: `RssSync`, `EpisodeSearch`,
/// `SeasonSearch`, `SeriesSearch`, `MissingEpisodeSearch` and
/// `CutoffUnmetEpisodeSearch`.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    handlers::register(registry);
}
