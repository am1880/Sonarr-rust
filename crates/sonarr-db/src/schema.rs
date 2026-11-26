//! Upstream schema baseline and our forward migrations.

use sqlx::migrate::Migrator;

/// The latest upstream Sonarr FluentMigrator migration whose schema this
/// crate's baseline reproduces (`241_add_oidc_logouts.cs`). Both `sonarr.db`
/// and `logs.db` record every migration in their own `VersionInfo` table, so
/// this is the expected `MAX("Version")` of both.
pub const UPSTREAM_SCHEMA_VERSION: i64 = 241;

/// Number of rows upstream writes to `VersionInfo` when it creates a database
/// from scratch (one per migration class; the numbering has gaps).
pub const UPSTREAM_MIGRATION_COUNT: usize = 231;

/// Which of upstream's two SQLite databases a [`crate::Database`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DbKind {
    /// `sonarr.db`: everything except logs.
    Main,
    /// `logs.db`: the `Logs` and `UpdateHistory` tables.
    Log,
}

static MAIN_MIGRATOR: Migrator = sqlx::migrate!("../../migrations/main");
static LOG_MIGRATOR: Migrator = sqlx::migrate!("../../migrations/log");

const MAIN_BASELINE: &str = include_str!("../../../migrations/main/baseline/upstream_v241.sql");
const LOG_BASELINE: &str = include_str!("../../../migrations/log/baseline/upstream_v241.sql");

impl DbKind {
    /// File name upstream uses inside the app-data (`/config`) directory.
    pub fn file_name(self) -> &'static str {
        match self {
            DbKind::Main => "sonarr.db",
            DbKind::Log => "logs.db",
        }
    }

    /// SQL that creates a fresh database exactly as upstream would at
    /// [`UPSTREAM_SCHEMA_VERSION`], including `VersionInfo` and the rows
    /// upstream's migrations seed.
    pub fn baseline_sql(self) -> &'static str {
        match self {
            DbKind::Main => MAIN_BASELINE,
            DbKind::Log => LOG_BASELINE,
        }
    }

    /// Our own forward migrations (`migrations/<main|log>/NNNN_*.sql`),
    /// tracked by sqlx in `_sqlx_migrations`.
    pub fn migrator(self) -> &'static Migrator {
        match self {
            DbKind::Main => &MAIN_MIGRATOR,
            DbKind::Log => &LOG_MIGRATOR,
        }
    }
}
