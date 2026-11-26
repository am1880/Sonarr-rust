//! Mapping parsed release names to series and episodes (upstream `ParsingService`).
//!
//! - [`ParsingService`] (upstream `Parser/ParsingService.cs`): series lookup
//!   by title, scene mapping and ids, and episode lookup for daily, anime
//!   (absolute / scene absolute), standard (scene numbering), season and
//!   multi-season releases, plus special-episode title parsing.
//! - [`scene_mapping`] (upstream `SceneMappingService` lookups) as pure
//!   functions, and [`InMemorySceneMappings`] over a loaded list.
//! - [`aggregation`] (upstream `Download/Aggregation`): release language
//!   resolution.
//! - [`validate`] (upstream `ValidateParsedEpisodeInfo`).
//! - [`ParsingReleaseMapper`] implements the decision engine's
//!   [`crate::decision::ports::ReleaseMapper`] on top of all of these.
//!
//! The series, episode, scene-mapping and indexer services upstream injects
//! are the [`ports`] traits the caller implements.
//!
//! Owner: the parsing module.

pub mod aggregation;
pub mod ports;
pub mod release_mapper;
pub mod scene_mapping;
pub mod service;
pub mod validate;

pub use aggregation::{
    aggregate_languages, resolve_indexer_multi_languages, RemoteEpisodeAggregator,
};
pub use ports::{
    EpisodeFinder, IndexerLanguageSettings, IndexerSettingsLookup, NoIndexers, SceneMappingSource,
    SeriesFinder,
};
pub use release_mapper::ParsingReleaseMapper;
pub use scene_mapping::{InMemorySceneMappings, InvalidSceneMapping};
pub use service::{
    map_season_number, uses_official_season_order, FindSeriesResult, ParsingService,
};
pub use validate::validate_for_series_type;
