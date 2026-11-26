//! `RefreshSeries` end to end: add a series, run the command runtime, and
//! check episodes, seasons, covers, broadcasts and follow-up commands.

mod svc_library_support;

use sonarr_core::app::ResourceAction;
use sonarr_core::models::{AddSeriesOptions, MonitorType, Series};
use sonarr_core::services::commands::{
    catalog, CommandBody, CommandPriority, CommandStatus, CommandTrigger, TaskManager,
};
use sonarr_core::services::series::{RootFolderService, SeriesService};
use std::collections::BTreeSet;

use sonarr_core::services::settings::{
    AutoTag, AutoTagSpecification, AutoTaggingService, AutoTaggingSpecificationKind, ConfigService,
    TagService,
};
use sonarr_db::repositories::media::EpisodeRepository;
use svc_library_support::*;

async fn add_family_guy(e: &Env, options: AddSeriesOptions) -> Series {
    mount_show(&e.server).await;
    mount_images(&e.server).await;
    RootFolderService::new(&e.ctx).add(&e.root()).await.unwrap();
    let profile = insert_profile(&e.ctx).await;
    SeriesService::new(&e.ctx)
        .add(Series {
            tvdb_id: 75978,
            title: "Family Guy".into(),
            quality_profile_id: profile,
            root_folder_path: Some(e.root()),
            monitored: true,
            season_folder: true,
            add_options: Some(options),
            ..Default::default()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn adding_a_series_refreshes_it_downloads_covers_and_runs_post_add_actions() {
    let e = env().await;
    let added = add_family_guy(
        &e,
        AddSeriesOptions {
            monitor: MonitorType::FirstSeason,
            search_for_missing_episodes: true,
            ..Default::default()
        },
    )
    .await;
    e.idle().await;

    // The new-series refresh ran through the queue and completed.
    let refresh = e
        .queue()
        .all()
        .into_iter()
        .find(|c| c.name == "RefreshSeries")
        .expect("refresh queued");
    assert_eq!(refresh.status, CommandStatus::Completed);
    assert_eq!(refresh.message.as_deref(), Some("Completed"));

    // Episodes and seasons from SkyHook.
    let rows = EpisodeRepository::new(e.ctx.main_db().pool())
        .get_episodes(added.id.get())
        .await
        .unwrap();
    assert_eq!(rows.len(), 5);
    let series = SeriesService::new(&e.ctx).get(added.id).await.unwrap();
    assert!(series.last_info_sync.is_some());
    assert!(series.seasons.len() > 1);
    assert!(!series.overview.clone().unwrap_or_default().is_empty());

    // Covers and their resized copies.
    let folder = e
        .app_data
        .path()
        .join("MediaCover")
        .join(added.id.to_string());
    for name in [
        "poster.jpg",
        "poster-500.jpg",
        "poster-250.jpg",
        "banner.jpg",
        "banner-70.jpg",
        "banner-35.jpg",
        "fanart.jpg",
        "fanart-360.jpg",
        "fanart-180.jpg",
        "clearlogo.png",
    ] {
        let bytes = std::fs::read(folder.join(name)).unwrap_or_else(|_| panic!("{name}"));
        assert_eq!(bytes, IMAGE, "{name}");
    }
    let downloads = image_downloads(&e.server).await;
    assert_eq!(downloads, 4);

    // A rescan was queued (new series always rescan) and, once it finished,
    // the post-add actions ran: monitoring, the search, add options cleared.
    assert_eq!(e.rescans.lock().unwrap().len(), 1);
    assert_eq!(
        e.rescans.lock().unwrap()[0]["seriesId"],
        serde_json::json!(added.id.get())
    );
    e.until("add options cleared", || {
        e.command_names()
            .contains(&"MissingEpisodeSearch".to_string())
    })
    .await;
    e.idle().await;
    let series = SeriesService::new(&e.ctx).get(added.id).await.unwrap();
    assert!(series.add_options.is_none());
    let first_season = series
        .seasons
        .iter()
        .filter(|s| s.season_number > 0)
        .map(|s| s.season_number)
        .min()
        .unwrap();
    for season in &series.seasons {
        assert_eq!(
            season.monitored,
            season.season_number == first_season,
            "season {}",
            season.season_number
        );
    }
    let search = e
        .queue()
        .all()
        .into_iter()
        .find(|c| c.name == "MissingEpisodeSearch")
        .unwrap();
    assert_eq!(
        search.body.fields["seriesId"],
        serde_json::json!(added.id.get())
    );
    assert_eq!(search.body.fields["monitored"], serde_json::json!(true));

    // Live updates: progress message and series broadcasts.
    let events = e.events();
    assert!(events.iter().any(|ev| ev.name == "command"
        && ev.resource.as_ref().and_then(|r| r["message"].as_str())
            == Some("Updating Family Guy")));
    assert!(events.iter().any(|ev| ev.name == "series"
        && ev.action == ResourceAction::Updated
        && ev.resource.as_ref().map(|r| r["id"].clone())
            == Some(serde_json::json!(added.id.get()))));

    // Refreshing again changes nothing and downloads no cover.
    let before: Vec<i32> = rows.iter().map(|r| r.id).collect();
    let again = e
        .run(
            "RefreshSeries",
            serde_json::json!({"seriesIds": [added.id.get()]}),
        )
        .await;
    assert_eq!(again.status, CommandStatus::Completed);
    e.idle().await;
    let after: Vec<i32> = EpisodeRepository::new(e.ctx.main_db().pool())
        .get_episodes(added.id.get())
        .await
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(before, after);
    assert_eq!(image_downloads(&e.server).await, downloads);
    // Not a new series, rescan after refresh is "always": one more rescan,
    // and no new search.
    assert_eq!(e.rescans.lock().unwrap().len(), 2);
    assert_eq!(
        e.command_names()
            .iter()
            .filter(|n| *n == "MissingEpisodeSearch")
            .count(),
        1
    );
    e.stop().await;
}

#[tokio::test]
async fn never_rescan_skips_the_scan_and_scheduled_refresh_uses_the_handler() {
    let e = env().await;
    // An auto-tagging rule matching the series' genre.
    let tag = TagService::new(&e.ctx).add("cartoon").await.unwrap();
    AutoTaggingService::new(&e.ctx)
        .insert(&AutoTag {
            name: "Animated".into(),
            tags: BTreeSet::from([tag.id]),
            specifications: vec![AutoTagSpecification {
                name: "genre".into(),
                negate: false,
                required: false,
                kind: AutoTaggingSpecificationKind::Genre {
                    value: vec!["animation".into()],
                },
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let added = add_family_guy(
        &e,
        AddSeriesOptions {
            monitor: MonitorType::All,
            search_for_missing_episodes: true,
            search_for_cutoff_unmet_episodes: true,
            ..Default::default()
        },
    )
    .await;
    e.idle().await;
    assert!(e.command_names().contains(&"SeriesSearch".to_string()));
    assert_eq!(e.rescans.lock().unwrap().len(), 1);
    let tagged = SeriesService::new(&e.ctx).get(added.id).await.unwrap();
    assert!(tagged.tags.contains(&tag.id), "{:?}", tagged.tags);

    ConfigService::new(&e.ctx)
        .set_value("rescanafterrefresh", "Never")
        .await
        .unwrap();

    // The scheduled task's command name resolves to this handler.
    TaskManager::new(&e.ctx).seed().await.unwrap();
    let task = TaskManager::new(&e.ctx)
        .all()
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.task_name() == "RefreshSeries")
        .expect("RefreshSeries task");
    assert_eq!(
        catalog::find(&task.type_name).map(|s| s.name),
        Some("RefreshSeries")
    );
    let model = e
        .queue()
        .push_named(
            &task.type_name,
            None,
            None,
            CommandPriority::Low,
            CommandTrigger::Scheduled,
        )
        .await
        .unwrap();
    let done = e.wait_for(model.id).await;
    assert_eq!(
        done.status,
        CommandStatus::Completed,
        "{:?}",
        done.exception
    );
    e.idle().await;
    // Skipped (the series refreshed moments ago) and never rescanned.
    assert_eq!(e.rescans.lock().unwrap().len(), 1);
    let series = SeriesService::new(&e.ctx).get(added.id).await.unwrap();
    assert!(series.add_options.is_none());

    // A refresh of an unknown series fails the command.
    let body = CommandBody::from_json(
        &serde_json::json!({"seriesIds": [999]}),
        Some("RefreshSeries"),
    )
    .unwrap();
    let model = e
        .queue()
        .push(body, CommandPriority::Normal, CommandTrigger::Manual)
        .await
        .unwrap();
    assert_eq!(e.wait_for(model.id).await.status, CommandStatus::Failed);
    e.stop().await;
}
