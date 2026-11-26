//! Series metadata source and Sonarr cloud-service clients.
//!
//! * [`SkyHookProxy`]: SkyHook (Sonarr's TVDB proxy at `skyhook.sonarr.tv`),
//!   ported from upstream `NzbDrone.Core/MetadataSource/SkyHook`. Implements
//!   [`SeriesMetadataSource`] so core can mock it.
//! * [`SceneMappingProxy`]: scene mappings from `services.sonarr.tv`
//!   (`DataAugmentation/Scene/SceneMappingProxy`).
//! * [`DailySeriesDataProxy`]: the daily-series list from
//!   `services.sonarr.tv` (`DataAugmentation/DailySeries`).
//! * [`XemProxy`]: TheXEM scene numbering and names
//!   (`DataAugmentation/Xem/XemProxy`).
//! * [`CloudUrls`]: the service base URLs
//!   (`NzbDrone.Common/Cloud/SonarrCloudRequestBuilder`), injectable for
//!   tests.
//!
//! This crate is a leaf: it defines its own result types ([`model`]) and
//! `sonarr-core` maps them to domain types.

pub mod cloud;
pub mod daily;
pub mod error;
pub mod http;
pub mod model;
pub mod scene;
pub mod skyhook;
pub mod xem;

pub use cloud::CloudUrls;
pub use daily::{DailySeriesDataProxy, DailySeriesSource};
pub use error::{MetadataError, Result};
pub use model::{
    Actor, MediaCover, MediaCoverType, Ratings, RemoteEpisode, RemoteSeason, RemoteSeries,
    SeasonType, SeriesInfo, SeriesStatus, SeriesTranslation, SeriesType, SEASON_TYPE_OFFICIAL,
};
pub use scene::{SceneMapping, SceneMappingProxy, SceneMappingSource, SearchMode};
pub use skyhook::{
    normalize_imdb_id, parse_search_term, DailySeriesLookup, SearchTerm, SeriesMetadataSource,
    SkyHookProxy, DEFAULT_LANGUAGE,
};
pub use xem::{XemProxy, XemSceneTvdbMapping, XemSource, XemValues};
