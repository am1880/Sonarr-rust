//! Command queue, de-duplication, exclusivity, scheduler and executor.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeDelta, TimeZone, Utc};
use serde_json::json;
use sonarr_core::app::{AppContext, ResourceAction};
use sonarr_core::services::commands::{
    catalog, command_resource_json, commands_equal, types, Clock, CommandBody, CommandError,
    CommandModel, CommandPriority, CommandQueueManager, CommandResult, CommandRuntime,
    CommandStatus, CommandTrigger, HandlerRegistry, ManualClock, TaskManager,
};
use sonarr_db::repositories::providers::{CommandRepository, ScheduledTaskRepository};
use sonarr_db::{Database, DbKind};

async fn context() -> (AppContext, Arc<ManualClock>) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, "/tmp/sonarr-test", reqwest::Client::new());
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2024, 5, 1, 12, 0, 0).unwrap(),
    ));
    CommandQueueManager::install(&ctx, clock.clone());
    (ctx, clock)
}

fn body(name: &str, json: serde_json::Value) -> CommandBody {
    CommandBody::from_json(&json, Some(name)).unwrap()
}

#[test]
fn catalog_has_every_v4_command_with_upstream_type_names() {
    assert_eq!(catalog::COMMANDS.len(), 35);
    assert_eq!(
        catalog::find("rsssync").unwrap().type_name(),
        "NzbDrone.Core.Indexers.RssSyncCommand"
    );
    assert_eq!(
        catalog::find("NzbDrone.Core.Tv.Commands.RefreshSeriesCommand")
            .unwrap()
            .name,
        "RefreshSeries"
    );
    assert!(catalog::find("ClearExpiredCache").is_none());
    assert!(matches!(
        CommandBody::new("Nope"),
        Err(CommandError::UnknownCommand(_))
    ));
}

#[test]
fn body_serialises_like_upstream() {
    let b = body(
        "RefreshSeries",
        json!({"name": "refreshSeries", "seriesId": 7}),
    );
    assert_eq!(
        b.to_json(),
        json!({
            "seriesIds": [7],
            "isNewSeries": false,
            "sendUpdatesToClient": true,
            "updateScheduledTask": false,
            "completionMessage": "Completed",
            "requiresDiskAccess": false,
            "isExclusive": false,
            "isLongRunning": true,
            "name": "RefreshSeries",
            "trigger": "unspecified",
            "suppressMessages": false
        })
    );
    let typed: types::RefreshSeries = b.typed().unwrap();
    assert_eq!(typed.series_ids.len(), 1);

    // Defaults from the constructor and case-insensitive property names.
    let m = body("MissingEpisodeSearch", json!({"SERIESID": 3}));
    assert_eq!(m.fields["monitored"], json!(true));
    assert_eq!(m.fields["seriesId"], json!(3));

    // Backup's computed type follows the trigger.
    let mut backup = CommandBody::new("Backup").unwrap();
    assert_eq!(backup.to_json()["type"], json!("manual"));
    assert!(!backup.update_scheduled_task());
    backup.trigger = CommandTrigger::Scheduled;
    assert_eq!(backup.to_json()["type"], json!("scheduled"));
    assert!(backup.update_scheduled_task());

    // Unknown stored names load and are skipped.
    let unknown = CommandBody::from_stored("Gone", &json!({"name": "Gone", "x": 1}));
    assert!(unknown.is_unknown());
    assert_eq!(unknown.completion_message(), Some("Skipped"));
    assert!(!unknown.send_updates_to_client());
}

#[test]
fn equality_follows_command_equality_comparer() {
    let a = body("EpisodeSearch", json!({"episodeIds": [1, 2]}));
    let b = body("EpisodeSearch", json!({"episodeIds": [2, 1]}));
    let c = body("EpisodeSearch", json!({"episodeIds": [3]}));
    assert!(commands_equal(&a, &b));
    assert!(!commands_equal(&a, &c));
    assert!(!commands_equal(&a, &body("RssSync", json!({}))));

    let s1 = body("SeasonSearch", json!({"seriesId": 1, "seasonNumber": 1}));
    let s2 = body("SeasonSearch", json!({"seriesId": 1, "seasonNumber": 2}));
    assert!(!commands_equal(&s1, &s2));

    // Bulk moves compare items by series id only.
    let m1 = body(
        "BulkMoveSeries",
        json!({"series": [{"seriesId": 1, "sourcePath": "/a"}], "destinationRootFolder": "/tv"}),
    );
    let m2 = body(
        "BulkMoveSeries",
        json!({"series": [{"seriesId": 1, "sourcePath": "/b"}], "destinationRootFolder": "/tv"}),
    );
    assert!(commands_equal(&m1, &m2));

    // Upstream quirk: the first property null on both sides ends as equal.
    let r1 = body("RenameFiles", json!({"seriesId": 1}));
    let r2 = body("RenameFiles", json!({"seriesId": 1}));
    assert!(commands_equal(&r1, &r2));
    let d1 = body("DownloadedEpisodesScan", json!({"importMode": "move"}));
    let d2 = body("DownloadedEpisodesScan", json!({"importMode": "copy"}));
    assert!(
        commands_equal(&d1, &d2),
        "null path == null path ends the comparison"
    );
}

#[tokio::test]
async fn push_deduplicates_queued_commands_and_persists() {
    let (ctx, _clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    let mut events = ctx.events().subscribe();

    let first = queue
        .push(
            body("RssSync", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let second = queue
        .push(
            body("RssSync", json!({})),
            CommandPriority::High,
            CommandTrigger::Scheduled,
        )
        .await
        .unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(queue.all().len(), 1);

    let event = events.try_recv().unwrap();
    assert_eq!(event.name, "command");
    assert_eq!(event.action, ResourceAction::Updated);
    assert_eq!(event.resource.unwrap()["status"], json!("queued"));

    let rows = CommandRepository::new(ctx.main_db().pool())
        .all()
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "RssSync");
    assert_eq!(rows[0].trigger, 1);
    assert_eq!(rows[0].body["trigger"], json!("manual"));
    let back = CommandModel::from_row(&rows[0]);
    assert_eq!(back.body, first.body);

    // Different properties are not duplicates.
    let many = queue
        .push_many(vec![
            body("SeriesSearch", json!({"seriesId": 1})),
            body("SeriesSearch", json!({"seriesId": 2})),
            body("RssSync", json!({})),
        ])
        .await
        .unwrap();
    assert_eq!(many.len(), 2);
    assert_eq!(queue.all().len(), 3);
}

#[tokio::test]
async fn take_next_orders_by_priority_and_honours_exclusivity() {
    let (ctx, clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    let push = |name: &str, json: serde_json::Value, priority| {
        let queue = queue.clone();
        let b = body(name, json);
        async move {
            queue
                .push(b, priority, CommandTrigger::Manual)
                .await
                .unwrap()
        }
    };

    let low = push("CheckHealth", json!({}), CommandPriority::Low).await;
    clock.advance(TimeDelta::seconds(1));
    let normal = push("ClearLog", json!({}), CommandPriority::Normal).await;
    clock.advance(TimeDelta::seconds(1));
    let high = push(
        "RefreshMonitoredDownloads",
        json!({}),
        CommandPriority::High,
    )
    .await;

    assert_eq!(queue.try_take_next().unwrap().id, high.id);
    assert_eq!(queue.try_take_next().unwrap().id, normal.id);
    assert_eq!(queue.try_take_next().unwrap().id, low.id);
    assert!(queue.try_take_next().is_none());

    // An exclusive command waits for started ones, then blocks the rest.
    let (ctx, _clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    let running = queue
        .push(
            body("ClearLog", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    assert_eq!(queue.try_take_next().unwrap().id, running.id);
    let update = queue
        .push(
            body("ApplicationUpdate", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    assert!(
        queue.try_take_next().is_none(),
        "exclusive waits for running commands"
    );
    queue.complete(running.id, None).await.unwrap();
    assert_eq!(queue.try_take_next().unwrap().id, update.id);
    queue
        .push(
            body("CheckHealth", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    assert!(
        queue.try_take_next().is_none(),
        "nothing runs beside an exclusive command"
    );

    // A disk command running holds back other disk commands only.
    let (ctx, _clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    queue
        .push(
            body("RenameSeries", json!({"seriesIds": [1]})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    queue
        .push(
            body("RenameSeries", json!({"seriesIds": [2]})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let health = queue
        .push(
            body("CheckHealth", json!({})),
            CommandPriority::Low,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    assert_eq!(queue.try_take_next().unwrap().name, "RenameSeries");
    assert_eq!(queue.try_take_next().unwrap().id, health.id);
    assert!(queue.try_take_next().is_none());
}

#[tokio::test]
async fn complete_fail_cancel_and_clean() {
    let (ctx, clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    let a = queue
        .push(
            body("ClearLog", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let b = queue
        .push(
            body("ClearBlocklist", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let c = queue
        .push(
            body("ResetApiKey", json!({})),
            CommandPriority::Low,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();

    assert!(queue.cancel(c.id).is_ok());
    assert!(matches!(
        queue.cancel(c.id),
        Err(CommandError::CannotCancel)
    ));

    queue.try_take_next().unwrap();
    queue.start(a.id).await.unwrap();
    assert!(matches!(
        queue.cancel(a.id),
        Err(CommandError::CannotCancel)
    ));
    clock.advance(TimeDelta::seconds(3));
    let done = queue.complete(a.id, None).await.unwrap().unwrap();
    assert_eq!(done.status, CommandStatus::Completed);
    assert_eq!(done.result, CommandResult::Successful);
    assert_eq!(done.duration, Some(TimeDelta::seconds(3)));
    let json = command_resource_json(&done);
    assert_eq!(json["duration"], json!("00:00:03"));
    assert_eq!(json["commandName"], json!("Clear Log"));
    assert_eq!(json["stateChangeTime"], json["started"]);

    queue.try_take_next().unwrap();
    let failed = queue
        .fail(b.id, "Boom", "boom details")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, CommandStatus::Failed);
    assert_eq!(failed.message.as_deref(), Some("Boom"));

    let row = CommandRepository::new(ctx.main_db().pool())
        .get(b.id.get())
        .await
        .unwrap();
    assert_eq!(row.status, 3);
    assert_eq!(row.exception.as_deref(), Some("boom details"));

    // Finished commands stay listed for five minutes.
    clock.advance(TimeDelta::minutes(4));
    queue.clean_commands().await.unwrap();
    assert_eq!(queue.all().len(), 2);
    clock.advance(TimeDelta::minutes(2));
    queue.clean_commands().await.unwrap();
    assert!(queue.all().is_empty());
    // ...and can still be read from the database.
    assert!(queue.get(a.id).await.unwrap().is_some());
}

#[tokio::test]
async fn startup_orphans_started_and_requeues_queued() {
    let (ctx, _clock) = context().await;
    let queue = CommandQueueManager::for_context(&ctx);
    let a = queue
        .push(
            body("ClearLog", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let b = queue
        .push(
            body("RssSync", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    queue.try_take_next().unwrap();
    queue.start(a.id).await.unwrap();

    // A fresh process over the same database.
    let ctx2 = AppContext::new(ctx.main_db().clone(), None, "/tmp", reqwest::Client::new());
    CommandRuntime::on_startup(&ctx2).await.unwrap();
    let queue2 = CommandQueueManager::for_context(&ctx2);
    let all = queue2.all();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, b.id);
    let row = CommandRepository::new(ctx.main_db().pool())
        .get(a.id.get())
        .await
        .unwrap();
    assert_eq!(row.status, 6, "orphaned");
}

#[tokio::test]
async fn tasks_are_seeded_and_ticked_with_upstream_names() {
    let (ctx, clock) = context().await;
    sqlx::query(r#"INSERT INTO "Config" ("Key", "Value") VALUES ('rsssyncinterval', '5')"#)
        .execute(ctx.main_db().pool())
        .await
        .unwrap();
    let repo = ScheduledTaskRepository::new(ctx.main_db().pool());
    let mut stale = sonarr_db::repositories::providers::ScheduledTaskRow {
        type_name: "NzbDrone.Core.Old.GoneCommand".into(),
        interval: 5,
        ..Default::default()
    };
    repo.insert(&mut stale).await.unwrap();

    let tasks = TaskManager::new(&ctx);
    tasks.seed().await.unwrap();
    let all = tasks.all().await.unwrap();
    assert_eq!(all.len(), 11);
    let rss = all
        .iter()
        .find(|t| t.type_name == "NzbDrone.Core.Indexers.RssSyncCommand")
        .unwrap();
    assert_eq!(rss.interval, 10, "intervals under 10 are raised to 10");
    assert_eq!(rss.task_name(), "RssSync");
    let backup = all.iter().find(|t| t.task_name() == "Backup").unwrap();
    assert_eq!(backup.interval, 7 * 24 * 60);
    assert!(all.iter().all(|t| t.last_execution == clock.now()));

    // Nothing is due yet.
    assert!(tasks.tick().await.unwrap().is_empty());

    clock.advance(TimeDelta::minutes(2));
    let queued = tasks.tick().await.unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].name, "RefreshMonitoredDownloads");
    assert_eq!(queued[0].priority, CommandPriority::High);
    assert_eq!(queued[0].trigger, CommandTrigger::Scheduled);

    clock.advance(TimeDelta::minutes(9));
    let names: Vec<String> = tasks
        .tick()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert!(names.contains(&"MessagingCleanup".to_string()));
    assert!(names.contains(&"ImportListSync".to_string()));
    assert!(names.contains(&"RssSync".to_string()));
    let queue = CommandQueueManager::for_context(&ctx);
    assert_eq!(
        queue
            .all()
            .iter()
            .filter(|c| c.name == "RefreshMonitoredDownloads")
            .count(),
        1,
        "the still-queued command is not queued again"
    );

    // Seeding again keeps last execution times.
    clock.advance(TimeDelta::minutes(1));
    tasks.seed().await.unwrap();
    assert_eq!(
        tasks.all().await.unwrap()[0].last_execution,
        all[0].last_execution
    );
}

#[tokio::test]
async fn runtime_executes_commands_and_updates_tasks() {
    let (ctx, clock) = context().await;
    CommandRuntime::on_startup(&ctx).await.unwrap();
    let calls = Arc::new(AtomicUsize::new(0));

    let mut registry = HandlerRegistry::with_builtin();
    let counter = calls.clone();
    registry.register_fn("RssSync", move |_ctx, _command| {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });
    registry.register_fn("ClearLog", |_ctx, _command| async move {
        Err(CommandError::failed("No logs"))
    });

    let mut events = ctx.events().subscribe();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let runtime = CommandRuntime::start_with(
        &ctx,
        registry,
        async move {
            let _ = rx.await;
        },
        None,
    );

    let queue = CommandQueueManager::for_context(&ctx);
    clock.advance(TimeDelta::minutes(20));
    let rss = queue
        .push_named(
            "RssSync",
            None,
            None,
            CommandPriority::Low,
            CommandTrigger::Scheduled,
        )
        .await
        .unwrap();
    let clear = queue
        .push(
            body("ClearLog", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let missing = queue
        .push(
            body("SeriesSearch", json!({"seriesId": 4})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();
    let health = queue
        .push(
            body("CheckHealth", json!({})),
            CommandPriority::Normal,
            CommandTrigger::Manual,
        )
        .await
        .unwrap();

    let wait = async {
        loop {
            let done = [rss.id, clear.id, missing.id, health.id].iter().all(|id| {
                queue.find(*id).is_some_and(|c| {
                    matches!(c.status, CommandStatus::Completed | CommandStatus::Failed)
                })
            });
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(queue.find(rss.id).unwrap().status, CommandStatus::Completed);
    let clear = queue.find(clear.id).unwrap();
    assert_eq!(clear.status, CommandStatus::Failed);
    assert_eq!(clear.message.as_deref(), Some("No logs"));
    let missing = queue.find(missing.id).unwrap();
    assert_eq!(missing.status, CommandStatus::Failed);
    assert_eq!(
        missing.message.as_deref(),
        Some("SeriesSearch is not implemented yet")
    );
    assert_eq!(
        queue.find(health.id).unwrap().status,
        CommandStatus::Completed
    );

    // The scheduled RSS run updated its task.
    let task = TaskManager::new(&ctx)
        .all()
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.task_name() == "RssSync")
        .unwrap();
    assert_eq!(task.last_execution, clock.now());
    assert_eq!(task.last_start_time, clock.now());

    let mut names = Vec::new();
    while let Ok(event) = events.try_recv() {
        names.push((event.name, event.action));
    }
    assert!(names.contains(&("health".to_string(), ResourceAction::Sync)));
    assert!(names.contains(&("system/task".to_string(), ResourceAction::Sync)));
    assert!(names.contains(&("command".to_string(), ResourceAction::Updated)));

    let _ = tx.send(());
    tokio::time::timeout(Duration::from_secs(5), runtime.join())
        .await
        .unwrap();
}

#[tokio::test]
async fn housekeeping_and_messaging_cleanup_run() {
    let (ctx, _clock) = context().await;
    sqlx::query(r#"INSERT INTO "Tags" ("Label") VALUES ('unused')"#)
        .execute(ctx.main_db().pool())
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "Episodes" ("SeriesId", "SeasonNumber", "EpisodeNumber", "UnverifiedSceneNumbering", "Runtime") VALUES (99, 1, 1, 0, 0)"#,
    )
    .execute(ctx.main_db().pool())
    .await
    .unwrap();

    sonarr_core::services::commands::builtin::housekeeping(&ctx)
        .await
        .unwrap();
    let tags: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Tags""#)
        .fetch_one(ctx.main_db().pool())
        .await
        .unwrap();
    assert_eq!(tags, 0);
    let episodes: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Episodes""#)
        .fetch_one(ctx.main_db().pool())
        .await
        .unwrap();
    assert_eq!(episodes, 0, "episodes of a missing series are removed");
}
