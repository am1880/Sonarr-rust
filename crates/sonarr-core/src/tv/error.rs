//! Errors returned by the series/episode services.

use thiserror::Error;

use super::add::AddSeriesValidationFailure;

/// Errors from the `tv` module.
#[derive(Debug, Error)]
pub enum TvError {
    /// The requested series does not exist in the library.
    #[error("series {0} was not found")]
    SeriesNotFound(i32),

    /// The requested episode does not exist in the library.
    #[error("episode {0} was not found")]
    EpisodeNotFound(i32),

    /// The metadata source does not know this TVDB id (upstream
    /// `SeriesNotFoundException`).
    #[error("series with TVDB id {0} was not found on the metadata source")]
    MetadataSeriesNotFound(i32),

    /// Any other metadata source failure.
    #[error("metadata source error: {0}")]
    Metadata(#[from] sonarr_metadata::MetadataError),

    /// Adding a series failed validation (upstream `ValidationException`).
    #[error("series validation failed: {}", format_failures(.0))]
    Validation(Vec<AddSeriesValidationFailure>),

    /// Several regular episodes share the air date and no part was given
    /// (upstream `InvalidOperationException` in `FindOneByAirDate`).
    #[error("multiple episodes with the same air date found. Date: {0}")]
    MultipleEpisodesForAirDate(String),

    /// `SeriesPathBuilder.BuildPath` without a root folder (upstream
    /// `ArgumentException`).
    #[error("root folder was not provided")]
    RootFolderNotProvided,

    /// A port implementation (storage, disk, command queue) failed.
    #[error("{0}")]
    Port(String),
}

fn format_failures(failures: &[AddSeriesValidationFailure]) -> String {
    failures
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Result alias for the `tv` module.
pub type TvResult<T> = Result<T, TvError>;
