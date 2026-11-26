//! Error type for the database layer.

use std::path::PathBuf;

/// Errors returned by the database layer.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// An error from the underlying `sqlx` driver.
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),

    /// Applying a migration failed.
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    /// A requested row does not exist.
    #[error("{entity} with id {id} not found")]
    NotFound { entity: &'static str, id: i64 },

    /// A stored embedded JSON document could not be (de)serialised.
    #[error("invalid embedded document in {column}: {source}")]
    Json {
        column: &'static str,
        #[source]
        source: serde_json::Error,
    },

    /// A stored value could not be mapped to a domain value.
    #[error("invalid value in {column}: {message}")]
    InvalidValue {
        column: &'static str,
        message: String,
    },

    /// Filesystem error, e.g. while writing a backup before migrating.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// The database was written by an upstream Sonarr that is older than the
    /// schema this build understands. We do not port upstream's historical
    /// migrations; the user has to let upstream Sonarr upgrade it first.
    #[error(
        "{database} is at upstream Sonarr schema version {found}, but version {required} is \
         required. Start the latest upstream Sonarr (v4 or newer, schema migration {required}) \
         once with this /config so it upgrades the database, then switch back to this image"
    )]
    UpstreamSchemaTooOld {
        database: &'static str,
        found: i64,
        required: i64,
    },

    /// The database was written by an upstream Sonarr newer than this build
    /// knows. Opening it could corrupt data, so we refuse.
    #[error(
        "{database} is at upstream Sonarr schema version {found}, which is newer than the \
         latest version this build supports ({supported}). Restore a backup taken before the \
         upgrade or use a newer build of this image"
    )]
    UpstreamSchemaTooNew {
        database: &'static str,
        found: i64,
        supported: i64,
    },

    /// The file is an SQLite database but not one written by Sonarr.
    #[error("{} is not a Sonarr database: {reason}", path.display())]
    NotSonarrDatabase { path: PathBuf, reason: String },
}

/// Result alias for database operations.
pub type DbResult<T> = Result<T, DbError>;
