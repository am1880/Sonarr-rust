//! Notifications raised by the library and series areas: renames, a new
//! series once its first refresh and scan completed (once), and series
//! deletes, to a real `Webhook` connection served by wiremock.

mod svc_library_support;

use std::collections::BTreeSet;

use chrono::Utc;
use serde_json::{json, Value};
use sonarr_core::app::AppContext;
use sonarr_core::models::{AddSeriesOptions, EpisodeFile, MonitorType, Season, Series};
use sonarr_core::services::commands::CommandStatus;
use sonarr_core::services::episodes::EpisodeFileService;
use sonarr_core::services::maintenance::notifications::wait_for_background_notifications;
use sonarr_core::services::providers::{
    NotificationExtra, NotificationService, ProviderDefinition,
};
use sonarr_core::services::series::{DbSeriesStore, RootFolderService, SeriesService};
use sonarr_core::services::settings::NamingConfigService;
use sonarr_core::tv::ports::SeriesStore;
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow};
use svc_library_support::*;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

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

async fn hooks(ctx: &AppContext) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    NotificationService::new(ctx)
        .create(ProviderDefinition {
            name: "Hook".into(),
            implementation: "Webhook".into(),
            config_contract: "WebhookSettings".into(),
            settings: json!({"url": format!("{}/hook", server.uri()), "method": 1}),
            tags: BTreeSet::new(),
            extra: every_event(),
            ..Default::default()
        })
        .await
        .unwrap();
    server
}

async fn sent(ctx: &AppContext, server: &MockServer) -> Vec<Value> {
    wait_for_background_notifications(ctx).await;
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

/// A series with one episode file under an old name.
async fn series_with_a_file(e: &Env) -> Series {
    RootFolderService::new(&e.ctx).add(&e.root()).await.unwrap();
    let profile = insert_profile(&e.ctx).await;
    let naming = NamingConfigService::new(&e.ctx);
    let mut config = naming.get().await.unwrap();
    config.rename_episodes = true;
    naming.save(&config).await.unwrap();

    let path = format!("{}/Family Guy", e.root());
    std::fs::create_dir_all(format!("{path}/old")).unwrap();
    let series = DbSeriesStore::new(e.ctx.main_db().pool())
        .insert(Series {
            tvdb_id: 75978,
            title: "Family Guy".into(),
            clean_title: "familyguy".into(),
            sort_title: "family guy".into(),
            title_slug: "family-guy".into(),
            path: path.clone(),
            quality_profile_id: profile,
            season_folder: true,
            monitored: true,
            added: Utc::now(),
            seasons: vec![Season {
                season_number: 1,
                monitored: true,
                ..Default::default()
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    std::fs::write(format!("{path}/old/fg.101.mkv"), b"video").unwrap();
    let file = EpisodeFileService::new(&e.ctx)
        .add(&EpisodeFile {
            series_id: series.id,
            season_number: 1,
            relative_path: "old/fg.101.mkv".into(),
            size: 5,
            date_added: Utc::now(),
            ..Default::default()
        })
        .await
        .unwrap();
    EpisodeRepository::new(e.ctx.main_db().pool())
        .insert(&EpisodeRow {
            series_id: series.id.get(),
            season_number: 1,
            episode_number: 1,
            title: Some("Title 1x1".into()),
            episode_file_id: file.id.get(),
            monitored: true,
            ..Default::default()
        })
        .await
        .unwrap();
    series
}

#[tokio::test]
async fn renaming_a_series_sends_one_rename() {
    let e = env().await;
    let server = hooks(&e.ctx).await;
    let series = series_with_a_file(&e).await;

    let done = e
        .run("RenameSeries", json!({"seriesIds": [series.id.get()]}))
        .await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );

    let calls = sent(&e.ctx, &server).await;
    assert_eq!(calls.len(), 1, "{calls:#?}");
    let m = &calls[0];
    assert_eq!(m["eventType"], "Rename");
    assert_eq!(m["series"]["title"], "Family Guy");
    let renamed = m["renamedEpisodeFiles"].as_array().unwrap();
    assert_eq!(renamed.len(), 1);
    assert_eq!(renamed[0]["previousRelativePath"], "old/fg.101.mkv");
    assert_eq!(
        renamed[0]["previousPath"],
        format!("{}/old/fg.101.mkv", series.path)
    );
    let now = EpisodeFileService::new(&e.ctx)
        .by_series(series.id)
        .await
        .unwrap();
    assert_eq!(renamed[0]["relativePath"], now[0].relative_path.as_str());

    // Nothing left to rename: no further message.
    e.run("RenameSeries", json!({"seriesIds": [series.id.get()]}))
        .await;
    assert_eq!(sent(&e.ctx, &server).await.len(), 1);
    e.stop().await;
}

#[tokio::test]
async fn a_new_series_is_announced_once_after_its_first_scan() {
    let e = env().await;
    let server = hooks(&e.ctx).await;
    mount_show(&e.server).await;
    mount_images(&e.server).await;
    RootFolderService::new(&e.ctx).add(&e.root()).await.unwrap();
    let profile = insert_profile(&e.ctx).await;
    let added = SeriesService::new(&e.ctx)
        .add(Series {
            tvdb_id: 75978,
            title: "Family Guy".into(),
            quality_profile_id: profile,
            root_folder_path: Some(e.root()),
            monitored: true,
            season_folder: true,
            add_options: Some(AddSeriesOptions {
                monitor: MonitorType::All,
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        sent(&e.ctx, &server).await.is_empty(),
        "nothing before the refresh and scan"
    );
    e.idle().await;
    e.until("add options cleared", || {
        e.rescans.lock().unwrap().len() == 1
    })
    .await;
    e.idle().await;
    for _ in 0..100 {
        let s = SeriesService::new(&e.ctx).get(added.id).await.unwrap();
        if s.add_options.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    let calls = sent(&e.ctx, &server).await;
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0]["eventType"], "SeriesAdd");
    assert_eq!(calls[0]["series"]["tvdbId"], 75978);
    assert_eq!(calls[0]["series"]["id"], added.id.get());

    // A later refresh and scan of the same series is not an add.
    e.run("RefreshSeries", json!({"seriesIds": [added.id.get()]}))
        .await;
    e.idle().await;
    assert_eq!(sent(&e.ctx, &server).await.len(), 1);
    e.stop().await;
}

#[tokio::test]
async fn deleting_a_series_sends_one_series_delete() {
    let e = env().await;
    let server = hooks(&e.ctx).await;
    let series = series_with_a_file(&e).await;

    let deleted = SeriesService::new(&e.ctx)
        .delete(&[series.id], false, false)
        .await
        .unwrap();
    assert_eq!(deleted.len(), 1);

    let calls = sent(&e.ctx, &server).await;
    assert_eq!(calls.len(), 1, "{calls:#?}");
    assert_eq!(calls[0]["eventType"], "SeriesDelete");
    assert_eq!(calls[0]["series"]["title"], "Family Guy");
    assert_eq!(calls[0]["deletedFiles"], false);
    e.stop().await;
}
