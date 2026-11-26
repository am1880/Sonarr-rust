//! Opening, creating, adopting and migrating the SQLite databases.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};

use crate::backup;
use crate::error::{DbError, DbResult};
use crate::schema::{DbKind, UPSTREAM_SCHEMA_VERSION};

/// Upstream's busy timeout is 1000 ms (`ConnectionStringFactory`). It is a
/// per-connection setting, not stored in the file, so we use a more forgiving
/// value: unlike upstream we run several pooled connections concurrently.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Upstream sets `Cache Size=-20000` (20 MB) on its connection string.
const CACHE_SIZE: &str = "-20000";

const MAX_CONNECTIONS: u32 = 8;

/// How the schema looked when we opened the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaOrigin {
    /// The database was empty and we created the upstream baseline schema.
    Created,
    /// An existing database at [`UPSTREAM_SCHEMA_VERSION`] was adopted as-is.
    Adopted,
}

/// An open, migrated Sonarr database (`sonarr.db` or `logs.db`).
#[derive(Debug, Clone)]
pub struct Database {
    pool: SqlitePool,
    kind: DbKind,
    path: Option<PathBuf>,
    origin: SchemaOrigin,
    backup: Option<PathBuf>,
}

/// Where a pre-migration backup goes.
struct BackupTarget<'a> {
    dir: &'a Path,
    stem: &'a str,
}

impl Database {
    /// Open (creating or adopting as needed) `<config_dir>/sonarr.db`.
    /// Backups go to `<config_dir>/Backups`.
    pub async fn open_main(config_dir: impl AsRef<Path>) -> DbResult<Self> {
        Self::open_in_config_dir(config_dir.as_ref(), DbKind::Main).await
    }

    /// Open (creating or adopting as needed) `<config_dir>/logs.db`.
    pub async fn open_log(config_dir: impl AsRef<Path>) -> DbResult<Self> {
        Self::open_in_config_dir(config_dir.as_ref(), DbKind::Log).await
    }

    async fn open_in_config_dir(config_dir: &Path, kind: DbKind) -> DbResult<Self> {
        tokio::fs::create_dir_all(config_dir).await?;
        let path = config_dir.join(kind.file_name());
        let backups = config_dir.join("Backups");
        Self::open_file(&path, kind, &backups, kind.migrator()).await
    }

    /// Open the database file at `path` with an explicit set of forward
    /// migrations. [`Database::open_main`] / [`Database::open_log`] call this
    /// with the embedded migrations; tests use it with their own.
    pub async fn open_file(
        path: &Path,
        kind: DbKind,
        backup_dir: &Path,
        migrator: &Migrator,
    ) -> DbResult<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let pool = SqlitePoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .connect_with(upstream_pragmas(options))
            .await?;

        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| kind.file_name().to_owned());
        let target = BackupTarget {
            dir: backup_dir,
            stem: &stem,
        };

        match Self::prepare(pool.clone(), kind, path, Some(target), migrator).await {
            Ok(mut db) => {
                db.path = Some(path.to_owned());
                Ok(db)
            }
            Err(e) => {
                pool.close().await;
                Err(e)
            }
        }
    }

    /// A private in-memory database with the full baseline schema, for tests.
    pub async fn open_in_memory(kind: DbKind) -> DbResult<Self> {
        Self::open_in_memory_with(kind, kind.migrator()).await
    }

    /// Like [`Database::open_in_memory`] with explicit forward migrations.
    pub async fn open_in_memory_with(kind: DbKind, migrator: &Migrator) -> DbResult<Self> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
        // Every connection to `:memory:` is its own database, so pin the pool
        // to a single connection that never expires.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(upstream_pragmas(options))
            .await?;
        Self::prepare(pool, kind, Path::new(":memory:"), None, migrator).await
    }

    async fn prepare(
        pool: SqlitePool,
        kind: DbKind,
        path: &Path,
        backup_target: Option<BackupTarget<'_>>,
        migrator: &Migrator,
    ) -> DbResult<Self> {
        let state = inspect(&pool, kind, path).await?;
        let origin = match state {
            DbState::Empty => {
                create_baseline(&pool, kind).await?;
                tracing::info!(
                    db = kind.file_name(),
                    "created database from upstream baseline"
                );
                SchemaOrigin::Created
            }
            DbState::Upstream(version) if version < UPSTREAM_SCHEMA_VERSION => {
                return Err(DbError::UpstreamSchemaTooOld {
                    database: kind.file_name(),
                    found: version,
                    required: UPSTREAM_SCHEMA_VERSION,
                });
            }
            DbState::Upstream(version) if version > UPSTREAM_SCHEMA_VERSION => {
                return Err(DbError::UpstreamSchemaTooNew {
                    database: kind.file_name(),
                    found: version,
                    supported: UPSTREAM_SCHEMA_VERSION,
                });
            }
            DbState::Upstream(_) => SchemaOrigin::Adopted,
        };

        let pending = pending_migrations(&pool, migrator).await?;
        let mut backup_path = None;
        if let Some(first) = pending.first() {
            if origin == SchemaOrigin::Adopted {
                if let Some(target) = backup_target {
                    let tag = format!("m{first}");
                    backup_path = backup::backup_once(&pool, target.dir, target.stem, &tag).await?;
                }
            }
            tracing::info!(
                db = kind.file_name(),
                count = pending.len(),
                "applying forward migrations"
            );
            migrator.run(&pool).await?;
        }

        Ok(Database {
            pool,
            kind,
            path: None,
            origin,
            backup: backup_path,
        })
    }

    /// The connection pool.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Which database this is.
    pub fn kind(&self) -> DbKind {
        self.kind
    }

    /// Path of the database file (`None` for in-memory databases).
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether we created the schema or adopted an existing upstream one.
    pub fn origin(&self) -> SchemaOrigin {
        self.origin
    }

    /// Path of the backup written during this open, if one was needed.
    pub fn backup_written(&self) -> Option<&Path> {
        self.backup.as_deref()
    }

    /// The upstream schema version recorded in `VersionInfo`.
    pub async fn upstream_version(&self) -> DbResult<i64> {
        let version: Option<i64> =
            sqlx::query_scalar(r#"SELECT MAX("Version") FROM "VersionInfo""#)
                .fetch_one(&self.pool)
                .await?;
        Ok(version.unwrap_or(0))
    }

    /// Close every connection (checkpointing the WAL).
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

/// Connection settings matching upstream's System.Data.SQLite connection
/// string where they matter: foreign keys off (System.Data.SQLite's default;
/// upstream's schema declares none), synchronous NORMAL, 20 MB page cache.
/// Journal mode (WAL, as upstream on Linux/Windows) is set by the caller for
/// file databases only.
fn upstream_pragmas(options: SqliteConnectOptions) -> SqliteConnectOptions {
    options
        .foreign_keys(false)
        .busy_timeout(BUSY_TIMEOUT)
        .synchronous(SqliteSynchronous::Normal)
        .pragma("cache_size", CACHE_SIZE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DbState {
    /// No tables at all: a brand-new file.
    Empty,
    /// Upstream schema at this `VersionInfo` version.
    Upstream(i64),
}

async fn inspect(pool: &SqlitePool, kind: DbKind, path: &Path) -> DbResult<DbState> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(pool)
    .await?;

    if tables.is_empty() {
        return Ok(DbState::Empty);
    }
    if !tables.iter().any(|t| t == "VersionInfo") {
        return Err(DbError::NotSonarrDatabase {
            path: path.to_owned(),
            reason: format!(
                "it has tables but no VersionInfo table (expected an upstream {})",
                kind.file_name()
            ),
        });
    }

    let version: Option<i64> = sqlx::query_scalar(r#"SELECT MAX("Version") FROM "VersionInfo""#)
        .fetch_one(pool)
        .await?;
    match version {
        Some(v) => Ok(DbState::Upstream(v)),
        // FluentMigrator creates VersionInfo before running the first
        // migration; a crash right then leaves it empty and alone.
        None if tables.len() == 1 => {
            sqlx::query(r#"DROP TABLE "VersionInfo""#)
                .execute(pool)
                .await?;
            Ok(DbState::Empty)
        }
        None => Err(DbError::NotSonarrDatabase {
            path: path.to_owned(),
            reason: "VersionInfo is empty but other tables exist".to_owned(),
        }),
    }
}

async fn create_baseline(pool: &SqlitePool, kind: DbKind) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(kind.baseline_sql()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Versions of forward migrations not yet recorded as applied.
async fn pending_migrations(pool: &SqlitePool, migrator: &Migrator) -> DbResult<Vec<i64>> {
    let has_table: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await?;
    let applied: HashSet<i64> = if has_table > 0 {
        sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect()
    } else {
        HashSet::new()
    };
    let mut pending: Vec<i64> = migrator
        .iter()
        .filter(|m| !m.migration_type.is_down_migration() && !applied.contains(&m.version))
        .map(|m| m.version)
        .collect();
    pending.sort_unstable();
    Ok(pending)
}
