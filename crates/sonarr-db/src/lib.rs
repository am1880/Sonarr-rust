//! SQLite persistence for Sonarr: connection handling, schema bookkeeping and
//! value encodings shared by the `sqlx` repositories.
//!
//! # The schema is upstream's schema
//!
//! A user swaps the upstream Sonarr container for ours and keeps `/config`, so
//! `sonarr.db` and `logs.db` must stay readable by both. Table names, column
//! names, column types and value encodings are exactly upstream's; see
//! `SCHEMA.md` next to this crate's `Cargo.toml` for every table and column.
//!
//! The baseline is upstream's schema at FluentMigrator migration
//! [`UPSTREAM_SCHEMA_VERSION`] (241), stored as generated SQL in
//! `migrations/main/baseline/` and `migrations/log/baseline/`.
//!
//! # Opening a database
//!
//! [`Database::open_main`] / [`Database::open_log`] inspect the file:
//!
//! * **empty or missing** — run the baseline in one transaction: every table
//!   and index, the rows upstream's migrations seed (`Config`
//!   `enablecompleteddownloadhandling`, the default `DelayProfiles` row) and one
//!   `VersionInfo` row per upstream migration, as upstream's FluentMigrator
//!   would have written them. Upstream Sonarr can open the result.
//! * **upstream database at version 241** with every upstream migration
//!   recorded — adopted unchanged.
//! * **upstream database at 217..=241 lacking some upstream migrations** —
//!   upgraded ([`SchemaOrigin::Upgraded`]). Stable Sonarr v4, which every
//!   real user runs, stops at 217 and also lacks develop's 207 and 208. We
//!   first write `<config>/Backups/<stem>_pre_upgrade_from_v<N>_<timestamp>.db`,
//!   then apply our ports of the missing upstream migrations (schema changes
//!   and data conversions) in one transaction, appending to `VersionInfo` as
//!   upstream's FluentMigrator would; on any error everything is rolled back
//!   and [`DbError::UpstreamUpgradeFailed`] is returned. Afterwards upstream
//!   stable v4 can no longer open the database (the backup is the way back),
//!   which is logged as a warning.
//! * **older upstream version** (below [`UPSTREAM_MIN_SCHEMA_VERSION`], 217) —
//!   [`DbError::UpstreamSchemaTooOld`]: the user has to update upstream Sonarr
//!   to the latest v4 release and run it once (we do not port the older
//!   historical migrations). A database missing one of those older migrations
//!   gets [`DbError::UpstreamHistoryIncomplete`].
//! * **newer upstream version** — [`DbError::UpstreamSchemaTooNew`].
//! * anything else — [`DbError::NotSonarrDatabase`].
//!
//! # Our own migrations
//!
//! Apart from the upstream upgrade above (which writes exactly the rows
//! upstream would), we never write upstream's `VersionInfo` table: it keeps
//! meaning "upstream schema version", so upstream's runner sees an up-to-date
//! database and does nothing. Our schema changes are ordinary sqlx migrations
//! in `migrations/main/NNNN_description.sql` and `migrations/log/…`
//! (embedded at compile time; the `baseline/` sub-directory is ignored by sqlx),
//! tracked by sqlx in its own `_sqlx_migrations` table. Upstream ignores that
//! table (its schema dumper only lists it), and it is only created once the
//! first forward migration exists, so today an adopted database is not touched
//! at all.
//!
//! Rules for forward migrations: prefer additive changes (new tables, new
//! nullable or defaulted columns) that upstream tolerates — Dapper ignores
//! unknown columns, but upstream inserts list explicit columns, so a new
//! `NOT NULL` column needs a `DEFAULT`. Never rename or drop upstream columns
//! without warning the user that upstream can no longer open the database.
//!
//! # Backups
//!
//! Before the first forward migration is applied to an existing (adopted)
//! database, a consistent copy is written with `VACUUM INTO` to
//! `<config>/Backups/<stem>_pre_migration_m<version>_<timestamp>.db`. At most one
//! backup is written per pending migration, so restarting after a failed
//! migration does not pile up copies. Freshly created databases are not
//! backed up. The pre-upgrade copy of an upstream database is retaken on every
//! upgrade attempt (replacing an older one with the same name prefix), so it
//! always shows the database right before the upgrade.
//!
//! # Connections
//!
//! WAL journal mode (as upstream on Linux and Windows), foreign keys off
//! (System.Data.SQLite's default, upstream declares no foreign keys),
//! `synchronous=NORMAL`, `cache_size=-20000`, 5 s busy timeout.
//!
//! # Seeding left to application code
//!
//! Upstream fills these at **start-up**, not in migrations, so the baseline
//! leaves them empty and the owning services must do it: `QualityDefinitions`
//! (`QualityDefinitionService`), default `QualityProfiles` when none exist
//! (`QualityProfileService`), `ScheduledTasks` (`TaskManager`), default
//! `Metadata` consumers and other provider defaults (`ProviderFactory`),
//! `NamingConfig` (lazily, `NamingConfigService`), `Commands` cleanup
//! (`CommandQueueManager`) and `UpdateHistory` in `logs.db`.

mod backup;
mod database;
pub mod encoding;
mod error;
pub mod repositories;
mod schema;
mod upstream_migrations;

pub use backup::backup_once;
pub use database::{Database, SchemaOrigin};
pub use error::{DbError, DbResult};
pub use schema::{DbKind, UPSTREAM_MIGRATION_COUNT, UPSTREAM_SCHEMA_VERSION};
pub use upstream_migrations::UPSTREAM_MIN_SCHEMA_VERSION;
