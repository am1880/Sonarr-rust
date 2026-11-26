//! File and folder naming: the naming-token engine ported from upstream
//! `NzbDrone.Core/Organizer` (`FileNameBuilder`, `FileNameValidation`,
//! `FileNameValidationService`, `FileNameSampleService`) and the
//! media-info formatting it uses (`MediaFiles/MediaInfo/MediaInfoFormatter`).
//! The persisted settings type is [`crate::models::NamingConfig`].
//!
//! Everything here is pure: [`FileNameBuilder`] takes the naming config,
//! series, episodes, episode file and matching custom formats as inputs and
//! does no I/O.
//!
//! Owner: the naming module.

mod builder;
mod languages;
pub mod media_info_format;
mod patterns;
mod sample;
mod titles;
mod tokens;
pub mod validation;

pub use builder::{FileNameBuilder, MediaInfoUpdater, PathLimits};
pub use languages::two_letter_code;
pub use patterns::{
    absolute_episode_formats, has_episode_identifier, season_episode_formats,
    AbsoluteEpisodeFormat, EpisodeFormat,
};
pub use sample::{FileNameSampleService, SampleResult};
pub use titles::{
    clean_title, clean_title_the, clean_title_the_year, remove_diacritics, title_first_character,
    title_the, title_without_year, title_year,
};
pub use tokens::{
    clean_file_name, clean_file_name_with, clean_folder_name, TokenMatch, BAD_CHARACTERS,
    GOOD_CHARACTERS,
};

/// Errors building a file name (upstream `NamingFormatException` and the
/// argument checks of `FileNameBuilder`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NamingError {
    /// The episode format needed for the series type is empty.
    #[error("{0}")]
    Format(String),
    /// No episodes were given.
    #[error("at least one episode is required to build a file name")]
    NoEpisodes,
    /// `build_file_path` needs a non-empty extension.
    #[error("extension must not be empty")]
    EmptyExtension,
}
