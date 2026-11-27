//! Notifications raised by the release pipeline: a real `Webhook`
//! connection served by wiremock receives the grab of an RSS sync; a
//! failing connection does not fail the grab; disabled events and
//! non-matching tags receive nothing.

mod svc_releases_support;

use std::collections::BTreeSet;

use serde_json::{json, Value};
use sonarr_core::app::{AppContext, ResourceAction};
use sonarr_core::services::activity::tracked::refresh_debounce_pending;
use sonarr_core::services::commands::CommandQueueManager;
use sonarr_core::services::maintenance::notifications::wait_for_background_notifications;
use sonarr_core::services::providers::{
    NotificationExtra, NotificationService, ProviderDefinition, ProviderStatusService,
};
use sonarr_core::services::releases::handlers::rss_sync;
use sonarr_core::services::releases::Progress;
use sonarr_db::repositories::profiles::{TagRepository, TagRow};
use svc_releases_support::*;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn every_event() -> NotificationExtra {
    NotificationExtra {
        on_grab: true,
        on_download: true,
        on_upgrade: true,
        on_import_complete: true,
        on_rename: true,
        on_series_add: true,
        on_series_delete: true,
        on_episode_file_delete: true,
        on_episode_file_delete_for_upgrade: true,
        on_manual_interaction_required: true,
        ..Default::default()
    }
}

async fn webhook(
    ctx: &AppContext,
    name: &str,
    url: String,
    tags: &[i32],
    extra: NotificationExtra,
) {
    NotificationService::new(ctx)
        .create(ProviderDefinition {
            name: name.into(),
            implementation: "Webhook".into(),
            config_contract: "WebhookSettings".into(),
            settings: json!({"url": url, "method": 1}),
            tags: tags.iter().copied().collect::<BTreeSet<i32>>(),
            extra,
            ..Default::default()
        })
        .await
        .unwrap();
}

async fn hook_server(status: u16) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(status))
        .mount(&server)
        .await;
    server
}

async fn calls(server: &MockServer, at: &str) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r: &Request| r.url.path() == at)
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn a_grab_sends_one_grab_webhook_and_broadcasts_the_grabbed_episode() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, true, true).await;
    h.add_sabnzbd(&sab).await;
    let hooks = hook_server(200).await;
    webhook(
        &h.ctx,
        "Hook",
        format!("{}/hook", hooks.uri()),
        &[],
        every_event(),
    )
    .await;
    let mut events = h.ctx.events().subscribe();

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert_eq!(processed.grabbed.len(), 1);
    wait_for_background_notifications(&h.ctx).await;

    let sent = calls(&hooks, "/hook").await;
    assert_eq!(sent.len(), 1, "exactly one webhook call: {sent:?}");
    let grab = &sent[0];
    assert_eq!(grab["eventType"], "Grab");
    assert_eq!(grab["series"]["title"], "Series Title");
    assert_eq!(grab["series"]["tvdbId"], 1234);
    assert_eq!(grab["episodes"].as_array().unwrap().len(), 1);
    assert_eq!(grab["episodes"][0]["episodeNumber"], 1);
    assert_eq!(grab["episodes"][0]["id"], h.episodes[0]);
    assert_eq!(
        grab["release"]["releaseTitle"],
        "Series.Title.S01E01.720p.HDTV.x264-GRP"
    );
    assert_eq!(grab["release"]["indexer"], "Mock Newznab");
    assert_eq!(grab["release"]["quality"], "HDTV-720p");
    assert_eq!(grab["release"]["releaseGroup"], "GRP");
    assert_eq!(grab["downloadClient"], "My SAB");
    assert_eq!(grab["downloadClientType"], "SABnzbd");
    assert_eq!(grab["downloadId"], "SABnzbd_nzo_abc123");

    // `episode` updated with `grabbed: true` for the grabbed episode.
    let mut grabbed = Vec::new();
    while let Ok(e) = events.try_recv() {
        if e.name == "episode" && e.action == ResourceAction::Updated {
            grabbed.push(e.resource.unwrap_or_default());
        }
    }
    assert!(
        grabbed
            .iter()
            .any(|r| r["id"] == h.episodes[0] && r["grabbed"] == true),
        "{grabbed:?}"
    );

    // The download refresh is debounced, not queued right away.
    assert!(refresh_debounce_pending(&h.ctx));
    assert!(!CommandQueueManager::for_context(&h.ctx)
        .all()
        .iter()
        .any(|c| c.name == "RefreshMonitoredDownloads"));
}

#[tokio::test]
async fn the_debounced_refresh_is_queued_once_after_five_seconds() {
    use sonarr_core::services::activity::tracked::queue_refresh_debounced;
    use sonarr_core::services::commands::CommandPriority;
    let h = harness().await;
    let queued = |ctx: &AppContext| {
        CommandQueueManager::for_context(ctx)
            .all()
            .into_iter()
            .filter(|c| c.name == "RefreshMonitoredDownloads")
            .collect::<Vec<_>>()
    };
    queue_refresh_debounced(&h.ctx);
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    queue_refresh_debounced(&h.ctx);
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert!(
        queued(&h.ctx).is_empty(),
        "the second call restarted the wait"
    );
    let mut found = Vec::new();
    for _ in 0..40 {
        found = queued(&h.ctx);
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(found.len(), 1, "two calls, one refresh");
    assert_eq!(found[0].priority, CommandPriority::High);
}

#[tokio::test]
async fn a_failing_connection_does_not_fail_the_grab() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, true, true).await;
    h.add_sabnzbd(&sab).await;
    let hooks = hook_server(500).await;
    webhook(
        &h.ctx,
        "Broken",
        format!("{}/hook", hooks.uri()),
        &[],
        every_event(),
    )
    .await;

    let processed = rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    assert_eq!(processed.grabbed.len(), 1, "the grab succeeds");
    assert_eq!(sab_adds(&sab).await.len(), 1);
    wait_for_background_notifications(&h.ctx).await;

    assert_eq!(calls(&hooks, "/hook").await.len(), 1);
    let id = NotificationService::new(&h.ctx).all().await.unwrap()[0].id;
    let status = ProviderStatusService::notifications(&h.ctx)
        .status(id)
        .await
        .unwrap();
    assert_eq!(status.escalation_level, 1, "the failure is recorded");
}

#[tokio::test]
async fn disabled_events_and_other_tags_receive_nothing() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, true, true).await;
    h.add_sabnzbd(&sab).await;
    let hooks = hook_server(200).await;
    webhook(
        &h.ctx,
        "On",
        format!("{}/on", hooks.uri()),
        &[],
        every_event(),
    )
    .await;
    webhook(
        &h.ctx,
        "No grab",
        format!("{}/off", hooks.uri()),
        &[],
        NotificationExtra {
            on_grab: false,
            ..every_event()
        },
    )
    .await;
    // A connection tagged with a tag the series does not have.
    let tags = TagRepository::new(h.ctx.main_db().pool());
    tags.insert(TagRow::new("other")).await.unwrap();
    let tag = tags.all().await.unwrap()[0].id;
    webhook(
        &h.ctx,
        "Tagged",
        format!("{}/tagged", hooks.uri()),
        &[tag],
        every_event(),
    )
    .await;

    rss_sync(&h.ctx, &Progress::none()).await.unwrap();
    wait_for_background_notifications(&h.ctx).await;

    assert_eq!(calls(&hooks, "/on").await.len(), 1);
    assert!(calls(&hooks, "/off").await.is_empty());
    assert!(calls(&hooks, "/tagged").await.is_empty());
}
