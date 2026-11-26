//! Domain types ported from upstream `NzbDrone.Core` (`Tv`, `MediaFiles`,
//! `Profiles`, `Qualities`, `Organizer`, `CustomFormats`, `Parser/Model`,
//! `DataAugmentation/Scene`).
//!
//! Idiomatic Rust: related entities are referenced by id, not lazily
//! loaded. Serde derives use upstream's embedded-document JSON encoding
//! (camelCase fields, camelCase enum strings, qualities and languages as
//! integer ids); enums upstream stores in integer columns also provide
//! `as_i32` / `from_i32`.
//!
//! Owned by the foundation; extend additively.

mod custom_format;
mod delay_profile;
mod episode;
mod episode_file;
mod local_episode;
mod media_info;
mod naming_config;
mod quality_definition;
mod quality_profile;
mod release;
mod release_profile;
mod remote_episode;
mod scene_mapping;
mod series;

pub use custom_format::CustomFormat;
pub use delay_profile::DelayProfile;
pub use episode::Episode;
pub use episode_file::EpisodeFile;
pub use local_episode::{DeletedEpisodeFile, LocalDownloadItem, LocalEpisode};
pub use media_info::{HdrFormat, MediaInfo, MediaInfoAudioStream, MediaInfoSubtitleStream};
pub use naming_config::{ColonReplacementFormat, MultiEpisodeStyle, NamingConfig};
pub use quality_definition::QualityDefinition;
pub use quality_profile::{
    ProfileFormatItem, QualityIndex, QualityProfile, QualityProfileQualityItem,
};
pub use release::{DownloadProtocol, GrabbedReleaseInfo, ReleaseInfo, TorrentSeedConfiguration};
pub use release_profile::ReleaseProfile;
pub use remote_episode::{ReleaseSourceType, RemoteEpisode, SeriesMatchType};
pub use scene_mapping::{SceneMapping, SearchMode};
pub use series::{
    Actor, AddSeriesOptions, MediaCover, MediaCoverType, MonitorType, NewItemMonitorType, Ratings,
    Season, SeasonType, Series, SeriesStatus, SeriesTranslation, SeriesType,
};

pub use sonarr_parser::{
    IndexerFlags, Language, ParsedEpisodeInfo, Quality, QualityModel, QualitySource, ReleaseType,
    Revision, SeriesTitleInfo,
};
