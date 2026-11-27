//! Errors of the import services.

/// An import failure that is not a per-file rejection.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("database error: {0}")]
    Db(String),
    /// Upstream `ModelNotFoundException`.
    #[error("{0}")]
    NotFound(String),
    /// Upstream `ArgumentException` / `BadRequestException`.
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Disk(String),
    #[error("{0}")]
    Other(String),
}

impl ImportError {
    pub fn other(e: impl std::fmt::Display) -> Self {
        Self::Other(e.to_string())
    }
}

/// Result alias.
pub type ImportResultT<T> = Result<T, ImportError>;

impl From<sonarr_db::DbError> for ImportError {
    fn from(e: sonarr_db::DbError) -> Self {
        Self::Db(e.to_string())
    }
}

impl From<crate::services::episodes::EpisodeError> for ImportError {
    fn from(e: crate::services::episodes::EpisodeError) -> Self {
        match e {
            crate::services::episodes::EpisodeError::NotFound { .. } => {
                Self::NotFound(e.to_string())
            }
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<crate::services::settings::SettingsError> for ImportError {
    fn from(e: crate::services::settings::SettingsError) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<crate::services::series::SeriesError> for ImportError {
    fn from(e: crate::services::series::SeriesError) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<crate::services::activity::ActivityError> for ImportError {
    fn from(e: crate::services::activity::ActivityError) -> Self {
        match e {
            crate::services::activity::ActivityError::NotFound(m) => Self::NotFound(m),
            other => Self::Other(other.to_string()),
        }
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for ImportError {
    fn from(e: Box<dyn std::error::Error + Send + Sync>) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<ImportError> for crate::services::commands::CommandError {
    fn from(e: ImportError) -> Self {
        match e {
            ImportError::BadRequest(m) => Self::Failed(m),
            other => Self::Other(other.to_string()),
        }
    }
}
