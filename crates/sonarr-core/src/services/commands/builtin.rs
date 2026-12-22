//! Handlers this area implements itself: `MessagingCleanup`
//! (`CleanupCommandMessagingService`), `CheckHealth` (announces a health
//! sync), `Housekeeping` (`HousekeepingService` with the SQL housekeepers)
//! and `Test` (`TestCommandExecutor`).

use std::time::Duration;

use chrono::TimeDelta;

use super::error::CommandError;
use super::handler::HandlerRegistry;
use super::model::CommandModel;
use super::queue::CommandQueueManager;
use super::types;
use crate::app::{AppContext, ResourceAction, ResourceEvent};

pub(crate) fn register(registry: &mut HandlerRegistry) {
    registry.register_fn("MessagingCleanup", |ctx, _command| async move {
        CommandQueueManager::for_context(&ctx)
            .clean_commands()
            .await?;
        Ok(())
    });
    registry.register_fn("CheckHealth", |ctx, _command| async move {
        check_health(&ctx);
        Ok(())
    });
    registry.register_fn("Housekeeping", |ctx, _command| async move {
        housekeeping(&ctx).await
    });
    registry.register_fn(
        "Test",
        |ctx, command| async move { test(&ctx, &command).await },
    );
}

/// Without health checks ported, `CheckHealth` only tells clients to reload
/// `/health` (upstream's `HealthCheckCompleteEvent` → `health` sync).
pub fn check_health(ctx: &AppContext) {
    ctx.events().publish(ResourceEvent {
        name: "health".into(),
        action: ResourceAction::Sync,
        resource: None,
    });
}

async fn test(ctx: &AppContext, command: &CommandModel) -> Result<(), CommandError> {
    let body: types::Test = command.body.typed()?;
    let message = format!("Starting Test command. duration {}", body.duration);
    tracing::info!("{message}");
    CommandQueueManager::for_context(ctx).set_message(command.id, message);
    let millis = u64::try_from(body.duration).unwrap_or(0);
    tokio::time::sleep(Duration::from_millis(millis)).await;
    tracing::info!("Completed Test command");
    Ok(())
}

/// Upstream v4 `EscalationBackOff.Periods`, minutes per escalation level.
const ESCALATION_PERIODS: [i64; 10] = [
    0,
    60,
    5 * 60,
    15 * 60,
    30 * 60,
    60 * 60,
    3 * 60 * 60,
    6 * 60 * 60,
    12 * 60 * 60,
    24 * 60 * 60,
];

/// A housekeeper: a name (upstream class) and its SQL statements.
struct SqlHousekeeper {
    name: &'static str,
    statements: &'static [&'static str],
}

const SQL_HOUSEKEEPERS: &[SqlHousekeeper] = &[
    SqlHousekeeper {
        name: "CleanupAbsolutePathMetadataFiles",
        statements: &[r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT "Id" FROM "MetadataFiles"
                WHERE "RelativePath" LIKE '_:\%'
                OR "RelativePath" LIKE '\%'
                OR "RelativePath" LIKE '/%'
            )"#],
    },
    SqlHousekeeper {
        name: "CleanupAdditionalNamingSpecs",
        statements: &[r#"DELETE FROM "NamingConfig"
            WHERE "Id" NOT IN (SELECT "Id" FROM "NamingConfig" LIMIT 1)"#],
    },
    SqlHousekeeper {
        name: "CleanupAdditionalUsers",
        statements: &[r#"DELETE FROM "Users"
            WHERE "Id" NOT IN (SELECT "Id" FROM "Users" LIMIT 1)"#],
    },
    SqlHousekeeper {
        name: "CleanupDuplicateMetadataFiles",
        statements: &[
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT MIN("Id") FROM "MetadataFiles"
                WHERE "Type" = 1
                GROUP BY "SeriesId", "Consumer"
                HAVING COUNT("SeriesId") > 1
            )"#,
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT MIN("Id") FROM "MetadataFiles"
                WHERE "Type" = 2
                GROUP BY "EpisodeFileId", "Consumer"
                HAVING COUNT("EpisodeFileId") > 1
            )"#,
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT MIN("Id") FROM "MetadataFiles"
                WHERE "Type" = 5
                GROUP BY "EpisodeFileId", "Consumer"
                HAVING COUNT("EpisodeFileId") > 1
            )"#,
        ],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedBlocklist",
        statements: &[r#"DELETE FROM "Blocklist"
            WHERE "Id" IN (
                SELECT "Blocklist"."Id" FROM "Blocklist"
                LEFT OUTER JOIN "Series" ON "Blocklist"."SeriesId" = "Series"."Id"
                WHERE "Series"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedDownloadClientStatus",
        statements: &[r#"DELETE FROM "DownloadClientStatus"
            WHERE "Id" IN (
                SELECT "DownloadClientStatus"."Id" FROM "DownloadClientStatus"
                LEFT OUTER JOIN "DownloadClients"
                ON "DownloadClientStatus"."ProviderId" = "DownloadClients"."Id"
                WHERE "DownloadClients"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedEpisodeFiles",
        statements: &[r#"DELETE FROM "EpisodeFiles"
            WHERE "Id" IN (
                SELECT "EpisodeFiles"."Id" FROM "EpisodeFiles"
                LEFT OUTER JOIN "Episodes" ON "EpisodeFiles"."Id" = "Episodes"."EpisodeFileId"
                WHERE "Episodes"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedEpisodes",
        statements: &[r#"DELETE FROM "Episodes"
            WHERE "Id" IN (
                SELECT "Episodes"."Id" FROM "Episodes"
                LEFT OUTER JOIN "Series" ON "Episodes"."SeriesId" = "Series"."Id"
                WHERE "Series"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedHistoryItems",
        statements: &[
            r#"DELETE FROM "History"
            WHERE "Id" IN (
                SELECT "History"."Id" FROM "History"
                LEFT OUTER JOIN "Series" ON "History"."SeriesId" = "Series"."Id"
                WHERE "Series"."Id" IS NULL)"#,
            r#"DELETE FROM "History"
            WHERE "Id" IN (
                SELECT "History"."Id" FROM "History"
                LEFT OUTER JOIN "Episodes" ON "History"."EpisodeId" = "Episodes"."Id"
                WHERE "Episodes"."Id" IS NULL)"#,
        ],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedImportListStatus",
        statements: &[r#"DELETE FROM "ImportListStatus"
            WHERE "Id" IN (
                SELECT "ImportListStatus"."Id" FROM "ImportListStatus"
                LEFT OUTER JOIN "ImportLists"
                ON "ImportListStatus"."ProviderId" = "ImportLists"."Id"
                WHERE "ImportLists"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedIndexerStatus",
        statements: &[r#"DELETE FROM "IndexerStatus"
            WHERE "Id" IN (
                SELECT "IndexerStatus"."Id" FROM "IndexerStatus"
                LEFT OUTER JOIN "Indexers" ON "IndexerStatus"."ProviderId" = "Indexers"."Id"
                WHERE "Indexers"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedMetadataFiles",
        statements: &[
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT "MetadataFiles"."Id" FROM "MetadataFiles"
                LEFT OUTER JOIN "Series" ON "MetadataFiles"."SeriesId" = "Series"."Id"
                WHERE "Series"."Id" IS NULL)"#,
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT "MetadataFiles"."Id" FROM "MetadataFiles"
                LEFT OUTER JOIN "EpisodeFiles"
                ON "MetadataFiles"."EpisodeFileId" = "EpisodeFiles"."Id"
                WHERE "MetadataFiles"."EpisodeFileId" > 0
                AND "EpisodeFiles"."Id" IS NULL)"#,
            r#"DELETE FROM "MetadataFiles"
            WHERE "Id" IN (
                SELECT "Id" FROM "MetadataFiles"
                WHERE "Type" IN (2, 5)
                AND "EpisodeFileId" = 0)"#,
        ],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedNotificationStatus",
        statements: &[r#"DELETE FROM "NotificationStatus"
            WHERE "Id" IN (
                SELECT "NotificationStatus"."Id" FROM "NotificationStatus"
                LEFT OUTER JOIN "Notifications"
                ON "NotificationStatus"."ProviderId" = "Notifications"."Id"
                WHERE "Notifications"."Id" IS NULL)"#],
    },
    SqlHousekeeper {
        name: "CleanupOrphanedPendingReleases",
        statements: &[r#"DELETE FROM "PendingReleases"
            WHERE "Id" IN (
                SELECT "PendingReleases"."Id" FROM "PendingReleases"
                LEFT OUTER JOIN "Series" ON "PendingReleases"."SeriesId" = "Series"."Id"
                WHERE "Series"."Id" IS NULL)"#],
    },
];

/// Upstream `HousekeepingService.Clean`: every housekeeper (a failing one is
/// logged and skipped), then `VACUUM` of the main database.
pub async fn housekeeping(ctx: &AppContext) -> Result<(), CommandError> {
    tracing::info!("Running housecleaning tasks");
    let pool = ctx.main_db().pool();

    for housekeeper in SQL_HOUSEKEEPERS {
        tracing::debug!("Starting {}", housekeeper.name);
        let mut failed = false;
        for statement in housekeeper.statements {
            if let Err(e) = sqlx::query(*statement).execute(pool).await {
                tracing::error!("Error running housekeeping task: {}: {e}", housekeeper.name);
                failed = true;
                break;
            }
        }
        if !failed {
            tracing::debug!("Completed {}", housekeeper.name);
        }
    }

    let steps: [(&str, Result<(), CommandError>); 6] = [
        (
            "CleanupCommandQueue",
            CommandQueueManager::for_context(ctx)
                .clean_commands()
                .await
                .map(|_| ()),
        ),
        (
            "CleanupDownloadClientUnavailablePendingReleases",
            cleanup_unavailable_pending_releases(ctx).await,
        ),
        ("CleanupUnusedTags", cleanup_unused_tags(ctx).await),
        (
            "FixFutureProviderStatusTimes",
            fix_future_status_times(ctx).await,
        ),
        (
            "FixFutureRunScheduledTasks",
            fix_future_run_scheduled_tasks(ctx).await,
        ),
        ("TrimLogDatabase", trim_log_database(ctx).await),
    ];
    for (name, result) in steps {
        if let Err(e) = result {
            tracing::error!("Error running housekeeping task: {name}: {e}");
        }
    }

    tracing::debug!("Compressing main database after housekeeping");
    sqlx::query("VACUUM").execute(pool).await?;
    Ok(())
}

fn now(ctx: &AppContext) -> chrono::DateTime<chrono::Utc> {
    CommandQueueManager::for_context(ctx).now()
}

/// `CleanupDownloadClientUnavailablePendingReleases`: pending releases older
/// than two weeks held back for `DownloadClientUnavailable` (1) or
/// `Fallback` (2).
async fn cleanup_unavailable_pending_releases(ctx: &AppContext) -> Result<(), CommandError> {
    sqlx::query(r#"DELETE FROM "PendingReleases" WHERE "Added" < ? AND "Reason" IN (1, 2)"#)
        .bind(sonarr_db::encoding::DbDateTime(
            now(ctx) - TimeDelta::days(14),
        ))
        .execute(ctx.main_db().pool())
        .await?;
    Ok(())
}

/// `CleanupUnusedTags`: tags not referenced by any tagged table or by an
/// auto-tagging `TagSpecification`.
async fn cleanup_unused_tags(ctx: &AppContext) -> Result<(), CommandError> {
    let pool = ctx.main_db().pool();
    let mut used: Vec<i64> = Vec::new();
    for table in [
        "Series",
        "Notifications",
        "DelayProfiles",
        "ReleaseProfiles",
        "ImportLists",
        "Indexers",
        "AutoTagging",
        "DownloadClients",
    ] {
        let sql = format!(
            r#"SELECT DISTINCT "Tags" FROM "{table}" WHERE NOT "Tags" = '[]' AND NOT "Tags" IS NULL"#
        );
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_all(pool)
            .await?;
        for text in rows {
            if let Ok(ids) = serde_json::from_str::<Vec<i64>>(&text) {
                used.extend(ids);
            }
        }
    }
    let specs: Vec<String> = sqlx::query_scalar(r#"SELECT "Specifications" FROM "AutoTagging""#)
        .fetch_all(pool)
        .await?;
    for text in specs {
        let Ok(serde_json::Value::Array(list)) = serde_json::from_str(&text) else {
            continue;
        };
        for spec in list {
            let is_tag = spec
                .get("type")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|t| t == "TagSpecification");
            if let Some(value) = spec
                .get("body")
                .and_then(|b| b.get("value"))
                .and_then(serde_json::Value::as_i64)
                .filter(|_| is_tag)
            {
                used.push(value);
            }
        }
    }
    used.sort_unstable();
    used.dedup();
    let list = used
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"DELETE FROM "Tags" WHERE NOT "Id" IN ({list})"#
    )))
    .execute(pool)
    .await?;
    Ok(())
}

/// `FixFuture{DownloadClient,ImportList,Indexer,Notification}StatusTimes`:
/// caps `DisabledTill` at now + the escalation back-off and failure times
/// at now.
async fn fix_future_status_times(ctx: &AppContext) -> Result<(), CommandError> {
    use sonarr_db::repositories::providers::{
        DownloadClientStatusRepository, ImportListStatusRepository, IndexerStatusRepository,
        NotificationStatusRepository,
    };

    let pool = ctx.main_db().pool();
    let now = now(ctx);

    macro_rules! fix {
        ($repo:ty) => {{
            let repo = <$repo>::new(pool);
            let mut updated = Vec::new();
            for mut status in repo.all().await? {
                let level = usize::try_from(status.escalation_level)
                    .unwrap_or(0)
                    .min(ESCALATION_PERIODS.len() - 1);
                let disabled_till = now + TimeDelta::minutes(ESCALATION_PERIODS[level]);
                let mut changed = false;
                if status.disabled_till.is_some_and(|d| d > disabled_till) {
                    status.disabled_till = Some(disabled_till);
                    changed = true;
                }
                if status.initial_failure.is_some_and(|d| d > now) {
                    status.initial_failure = Some(now);
                    changed = true;
                }
                if status.most_recent_failure.is_some_and(|d| d > now) {
                    status.most_recent_failure = Some(now);
                    changed = true;
                }
                if changed {
                    updated.push(status);
                }
            }
            repo.update_many(&updated).await?;
        }};
    }

    fix!(DownloadClientStatusRepository);
    fix!(ImportListStatusRepository);
    fix!(IndexerStatusRepository);
    fix!(NotificationStatusRepository);
    Ok(())
}

/// `FixFutureRunScheduledTasks` (skipped in debug builds, as upstream).
async fn fix_future_run_scheduled_tasks(ctx: &AppContext) -> Result<(), CommandError> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let now = sonarr_db::encoding::DbDateTime(now(ctx));
    sqlx::query(r#"UPDATE "ScheduledTasks" SET "LastExecution" = ? WHERE "LastExecution" > ?"#)
        .bind(now)
        .bind(now)
        .execute(ctx.main_db().pool())
        .await?;
    Ok(())
}

/// `TrimLogDatabase`: only when the log database is enabled.
async fn trim_log_database(ctx: &AppContext) -> Result<(), CommandError> {
    if let Some(log_db) = ctx.log_db() {
        sonarr_db::repositories::providers::LogRepository::new(log_db.pool())
            .trim()
            .await?;
    }
    Ok(())
}
