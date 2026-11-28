//! Episodes and episode files over the database: row ↔ model mapping, the
//! episode port traits ([`DbEpisodes`]), and the [`EpisodeService`] /
//! [`EpisodeFileService`] facades the API's episode, episode file,
//! calendar and wanted controllers use.

mod error;
mod files;
pub(crate) mod lookups;
pub mod mapping;
mod ports;
mod service;

pub use error::{EpisodeError, EpisodeResult};
pub use files::{EpisodeFileCalculator, EpisodeFileDetails, EpisodeFileService};
pub use ports::DbEpisodes;
pub use service::{
    qualities_below_cutoff, EpisodeService, EpisodeWithSeries, EpisodeWithSeriesAndFile,
};

pub use crate::tv::episode_service::DeleteMediaFileReason;
/// Paging types of the wanted queries.
pub use sonarr_db::repositories::media::{
    MonitoredFilter, Page, PagingSpec, QualitiesBelowCutoff, SortDirection,
};
/// Upstream `SceneChecker.IsSceneTitle` (the API applies scene names only
/// when they look like scene releases).
pub use sonarr_parser::title::is_scene_title;
