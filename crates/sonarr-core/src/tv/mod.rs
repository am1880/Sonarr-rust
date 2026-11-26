//! Series and episode domain logic: title normalisation, refresh from metadata, monitoring.
//!
//! Ported from upstream `NzbDrone.Core/Tv/**` and `SeriesStats/*`. The
//! decision logic is in pure functions that take the current state and
//! return (or apply in memory) the changes; the `*Service` structs wire
//! those to the narrow async ports in [`ports`], which the database crate
//! and binary implement ([`memory`] has in-memory versions).
//!
//! | Upstream | Here |
//! |---|---|
//! | `SkyHookProxy.MapSeries` (core parts) | [`mapping`] |
//! | `SeriesTitleNormalizer` | [`title::normalize_sort_title`] |
//! | `AddSeriesService`, `AddSeriesValidator` | [`add`] |
//! | `RefreshSeriesService` | [`refresh_series`] |
//! | `RefreshEpisodeService` | [`refresh_episodes`] |
//! | `ShouldRefreshSeries` | [`should_refresh`] |
//! | `EpisodeMonitoredService`, `EpisodeRepository.SetMonitored` | [`monitoring`] |
//! | `SeriesService`, `SeriesTranslationService` | [`series_service`] |
//! | `EpisodeService` | [`episode_service`] |
//! | `SeriesPathBuilder` | [`path_builder`] |
//! | `MoveSeriesService` | [`move_series`] |
//! | `SeriesAddedHandler`, `SeriesScannedHandler`, `SeriesEditedService`, `EpisodeRefreshedService` | [`handlers`] |
//! | `Tv/Commands/*` | [`commands`] |
//! | `Tv/Events/*` | [`events`] |
//! | `SeriesStats/*` | [`stats`] |

pub mod add;
pub mod commands;
pub mod episode_service;
pub mod error;
pub mod events;
pub mod handlers;
pub mod mapping;
pub mod memory;
pub mod monitoring;
pub mod move_series;
pub mod path_builder;
pub mod ports;
pub mod refresh_episodes;
pub mod refresh_series;
pub mod series_service;
pub mod should_refresh;
pub mod stats;
pub mod title;

pub use error::{TvError, TvResult};
