//! SQLite persistence for Sonarr: `sqlx` repositories and migrations.
//!
//! The schema is upstream Sonarr's schema (table and column names, value
//! encodings), so an existing upstream `sonarr.db` opens as-is. Migrations
//! live in the workspace `migrations/` directory and only move forward from
//! upstream's latest schema version.
//!
//! Owner: the database module (this whole crate).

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
}

/// Result alias for database operations.
pub type DbResult<T> = Result<T, DbError>;
