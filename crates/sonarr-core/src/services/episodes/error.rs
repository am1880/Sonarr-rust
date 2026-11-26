//! Errors of the episode services.

use sonarr_db::DbError;
use thiserror::Error;

/// Errors from [`super::EpisodeService`] and [`super::EpisodeFileService`].
#[derive(Debug, Error)]
pub enum EpisodeError {
    /// A row does not exist (upstream `ModelNotFoundException`):
    /// `"{entity} with ID {id} does not exist"`.
    #[error("{entity} with ID {id} does not exist")]
    NotFound { entity: &'static str, id: i32 },

    /// Upstream `NzbDroneClientException(HttpStatusCode.Conflict, ..)`, e.g.
    /// the series' root folder is missing when deleting a file.
    #[error("{0}")]
    Conflict(String),

    /// The file could not be removed from disk
    /// (`NzbDroneClientException(InternalServerError, ..)`).
    #[error("{0}")]
    Disk(String),

    /// A caller-supplied value is invalid (e.g. an unknown tag).
    #[error("{0}")]
    Invalid(String),

    /// Several regular episodes share an air date and no part was given.
    #[error("{0}")]
    InvalidOperation(String),

    /// Database failure.
    #[error(transparent)]
    Db(DbError),
}

impl From<DbError> for EpisodeError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::NotFound { entity, id } => EpisodeError::NotFound {
                entity,
                id: i32::try_from(id).unwrap_or(i32::MAX),
            },
            other => EpisodeError::Db(other),
        }
    }
}

impl From<crate::tv::TvError> for EpisodeError {
    fn from(e: crate::tv::TvError) -> Self {
        match e {
            crate::tv::TvError::MultipleEpisodesForAirDate(_) => {
                EpisodeError::InvalidOperation(e.to_string())
            }
            other => EpisodeError::Invalid(other.to_string()),
        }
    }
}

/// Result alias.
pub type EpisodeResult<T> = Result<T, EpisodeError>;
