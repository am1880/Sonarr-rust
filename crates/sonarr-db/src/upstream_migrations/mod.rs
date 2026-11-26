//! Upgrading upstream databases from stable Sonarr v4's schema to the
//! baseline (upstream develop's).
//!
//! Upstream records every applied FluentMigrator migration in `VersionInfo`
//! and, on start-up, applies every migration that is missing from it, in
//! version order — including numbers below the current maximum. Stable v4
//! (branch `main`, latest release) stops at 217 and lacks 207 and 208, which
//! only exist on develop; develop continues to 241. So a v4 database needs
//! 207, 208 and 218..=241, and a database a develop build left at an
//! intermediate version needs whichever of those it lacks. [`plan`] works that
//! out and [`run`] applies the steps in one transaction, appending to
//! `VersionInfo` exactly as FluentMigrator does.

mod history;
mod json;
mod schema_ops;
mod steps;

use std::collections::BTreeSet;

use chrono::Utc;
use sqlx::{SqliteConnection, SqlitePool};

use crate::error::{DbError, DbResult};
use crate::schema::DbKind;

pub(crate) use history::UPSTREAM_MIGRATIONS;

/// Oldest upstream schema version we can upgrade: the last migration of
/// upstream's latest stable release (Sonarr v4, `217_add_mal_and_anilist_ids`).
pub const UPSTREAM_MIN_SCHEMA_VERSION: i64 = 217;

/// The upstream migrations this crate can apply (all of them change
/// `sonarr.db` only; `logs.db` just records them).
pub(crate) const PORTED: &[i64] = &[
    207, 208, 218, 219, 220, 221, 223, 224, 225, 226, 227, 230, 231, 232, 233, 234, 236, 237, 240,
    241,
];

/// What opening a database at an older upstream version requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Nothing is missing.
    UpToDate,
    /// Apply these versions, in this order.
    Upgrade(Vec<i64>),
    /// These upstream migrations are missing and we cannot apply them.
    Incomplete(Vec<i64>),
}

/// Compare a database's `VersionInfo` with upstream's migration list.
pub(crate) fn plan(applied: &BTreeSet<i64>) -> Plan {
    let missing: Vec<i64> = UPSTREAM_MIGRATIONS
        .iter()
        .map(|(v, _)| *v)
        .filter(|v| !applied.contains(v))
        .collect();
    if missing.is_empty() {
        return Plan::UpToDate;
    }
    let unported: Vec<i64> = missing
        .iter()
        .copied()
        .filter(|v| !PORTED.contains(v))
        .collect();
    if unported.is_empty() {
        Plan::Upgrade(missing)
    } else {
        Plan::Incomplete(unported)
    }
}

fn description(version: i64) -> &'static str {
    UPSTREAM_MIGRATIONS
        .iter()
        .find(|(v, _)| *v == version)
        .map_or("unknown", |(_, d)| *d)
}

async fn apply(conn: &mut SqliteConnection, kind: DbKind, version: i64) -> DbResult<()> {
    if kind == DbKind::Log {
        // None of the ported migrations has a LogDbUpgrade part.
        return Ok(());
    }
    match version {
        207 => steps::add_size_to_quality_profiles(conn).await,
        208 => steps::metadata_translations(conn).await,
        218 => steps::telegram_link_preview(conn).await,
        219 => steps::nzb_su_url_to_nzb_life(conn).await,
        220 => steps::enable_season_pack_seeding_goal(conn).await,
        221 => steps::add_exclusion_tags_to_release_profiles(conn).await,
        223 => steps::add_source_to_blocklist(conn).await,
        224 => steps::release_profile_indexer_ids(conn).await,
        225 => steps::mediainfo_multiple_streams(conn).await,
        226 => steps::add_air_date_filtering_to_release_profiles(conn).await,
        227 => steps::original_country(conn).await,
        230 => steps::add_mapping_id_to_scene_mappings(conn).await,
        231 => steps::add_tag_existing_to_importlists(conn).await,
        232 => steps::add_season_pack_air_date_to_release_profiles(conn).await,
        233 => steps::quality_profile_quality_ranks(conn).await,
        234 => steps::add_pending_path_to_series(conn).await,
        236 => steps::import_list_tag_existing_type(conn).await,
        237 => steps::pending_releases_season_numbers(conn).await,
        240 => steps::series_title_slug_not_unique(conn).await,
        241 => steps::add_oidc_logouts(conn).await,
        other => Err(DbError::InvalidValue {
            column: "VersionInfo.Version",
            message: format!("upstream migration {other} is not ported"),
        }),
    }
}

/// Apply `versions` (from [`Plan::Upgrade`]) in one transaction: either every
/// step and its `VersionInfo` row is committed, or nothing is.
pub(crate) async fn run(
    pool: &SqlitePool,
    kind: DbKind,
    from: i64,
    versions: &[i64],
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    for &version in versions {
        let name = description(version);
        tracing::info!(
            db = kind.file_name(),
            version,
            migration = name,
            "applying upstream migration"
        );
        let step = async {
            apply(&mut tx, kind, version).await?;
            // FluentMigrator's VersionInfo row; its SQLite generator formats
            // AppliedOn (DateTime.UtcNow) as yyyy-MM-ddTHH:mm:ss.
            sqlx::query(
                r#"INSERT INTO "VersionInfo" ("Version", "AppliedOn", "Description") VALUES (?, ?, ?)"#,
            )
            .bind(version)
            .bind(Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string())
            .bind(name)
            .execute(&mut *tx)
            .await?;
            Ok::<(), DbError>(())
        };
        if let Err(source) = step.await {
            // Dropping `tx` rolls everything back.
            return Err(DbError::UpstreamUpgradeFailed {
                database: kind.file_name(),
                from,
                version,
                migration: name,
                source: Box::new(source),
            });
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(upto: i64, except: &[i64]) -> BTreeSet<i64> {
        UPSTREAM_MIGRATIONS
            .iter()
            .map(|(v, _)| *v)
            .filter(|v| *v <= upto && !except.contains(v))
            .collect()
    }

    #[test]
    fn v4_database_needs_every_ported_step() {
        assert_eq!(
            plan(&applied(217, &[207, 208])),
            Plan::Upgrade(PORTED.to_vec())
        );
    }

    #[test]
    fn develop_databases() {
        assert_eq!(plan(&applied(241, &[])), Plan::UpToDate);
        assert_eq!(
            plan(&applied(236, &[])),
            Plan::Upgrade(vec![237, 240, 241])
        );
    }

    #[test]
    fn missing_unported_history_is_reported() {
        assert_eq!(
            plan(&applied(217, &[150, 207])),
            Plan::Incomplete(vec![150])
        );
    }

    #[test]
    fn history_matches_baseline() {
        assert_eq!(UPSTREAM_MIGRATIONS.len(), crate::UPSTREAM_MIGRATION_COUNT);
        assert_eq!(
            UPSTREAM_MIGRATIONS.last().map(|(v, _)| *v),
            Some(crate::UPSTREAM_SCHEMA_VERSION)
        );
        for v in PORTED {
            assert_ne!(description(*v), "unknown", "{v}");
        }
    }
}
