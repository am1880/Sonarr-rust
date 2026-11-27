//! Search commands against a wiremock Newznab indexer: the queries the
//! criteria produce (single episode, season, daily, scene-mapping titles),
//! tag-filtered indexers, and the bulk missing-episode search.

mod svc_releases_support;

use std::collections::HashMap;

use chrono::NaiveDate;
use sonarr_core::app::AppContext;
use sonarr_core::ids::{EpisodeId, SeriesId};
use sonarr_core::services::commands::types::{
    CommandType, EpisodeSearch, MissingEpisodeSearch, SeasonSearch, SeriesSearch,
};
use sonarr_core::services::commands::{
    CommandBody, CommandPriority, CommandQueueManager, CommandTrigger, HandlerRegistry,
};
use sonarr_core::services::providers::IndexerService;
use sonarr_core::services::releases::register_handlers;
use sonarr_db::repositories::media::{EpisodeRepository, SceneMappingRepository, SceneMappingRow};
use svc_releases_support::*;
use wiremock::MockServer;

/// Runs a command through the registered handler; returns its final
/// progress message.
async fn run<T: CommandType>(
    ctx: &AppContext,
    body: &T,
    trigger: CommandTrigger,
) -> Option<String> {
    let mut registry = HandlerRegistry::new();
    register_handlers(&mut registry);
    let queue = CommandQueueManager::for_context(ctx);
    let command = queue
        .push(
            CommandBody::from_typed(body).unwrap(),
            CommandPriority::Normal,
            trigger,
        )
        .await
        .unwrap();
    registry
        .get(&command.name)
        .unwrap()
        .execute(ctx, &command)
        .await
        .unwrap();
    queue.find(command.id).and_then(|c| c.message)
}

async fn searches(server: &MockServer) -> Vec<HashMap<String, String>> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.url.query_pairs().into_owned().collect::<HashMap<_, _>>())
        .filter(|q| q.get("t").is_some_and(|t| t == "tvsearch"))
        .collect()
}

#[tokio::test]
async fn season_search_sends_one_season_query() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;
    h.add_sabnzbd(&sab).await;

    let message = run(
        &h.ctx,
        &SeasonSearch {
            series_id: SeriesId::new(h.series_id),
            season_number: 1,
        },
        CommandTrigger::Manual,
    )
    .await;

    let queries = searches(&indexer).await;
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!(queries[0].get("season").map(String::as_str), Some("1"));
    assert!(!queries[0].contains_key("ep"));
    assert_eq!(
        queries[0].get("q").map(String::as_str),
        Some("Series Title")
    );
    // Only the monitored episode's release is grabbed (monitored-only).
    assert_eq!(sab_adds(&sab).await.len(), 1);
    assert_eq!(
        message.as_deref(),
        Some("Season search completed. 1 reports downloaded.")
    );
}

#[tokio::test]
async fn scene_mapping_titles_are_searched_too() {
    let h = harness().await;
    SceneMappingRepository::new(h.ctx.main_db().pool())
        .insert(&SceneMappingRow {
            tvdb_id: 1234,
            search_term: "Series Alias".into(),
            parse_term: "seriesalias".into(),
            title: Some("Series Alias".into()),
            mapping_type: Some("ServicesProvider".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let indexer = indexer_server(&[]).await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;

    run(
        &h.ctx,
        &EpisodeSearch {
            episode_ids: Some(vec![EpisodeId::new(h.episodes[0])]),
        },
        CommandTrigger::Manual,
    )
    .await;

    let titles: Vec<String> = searches(&indexer)
        .await
        .into_iter()
        .filter_map(|q| q.get("q").cloned())
        .collect();
    assert!(titles.contains(&"Series Alias".to_string()), "{titles:?}");
    assert!(titles.contains(&"Series Title".to_string()), "{titles:?}");
}

#[tokio::test]
async fn daily_series_search_by_air_date() {
    let h = harness_with(1, 1).await;
    let indexer = indexer_server(&[]).await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;
    let row = EpisodeRepository::new(h.ctx.main_db().pool())
        .get(h.episodes[0])
        .await
        .unwrap();
    let date = NaiveDate::parse_from_str(row.air_date.as_deref().unwrap(), "%Y-%m-%d").unwrap();

    run(
        &h.ctx,
        &EpisodeSearch {
            episode_ids: Some(vec![EpisodeId::new(h.episodes[0])]),
        },
        CommandTrigger::Manual,
    )
    .await;

    let queries = searches(&indexer).await;
    assert!(!queries.is_empty());
    assert_eq!(
        queries[0].get("season").cloned(),
        Some(date.format("%Y").to_string())
    );
    assert_eq!(
        queries[0].get("ep").cloned(),
        Some(date.format("%m/%d").to_string())
    );
}

#[tokio::test]
async fn tagged_indexers_only_search_series_with_a_matching_tag() {
    let h = harness().await;
    let indexer = indexer_server(&[]).await;
    let id = h.add_newznab("Tagged", &indexer, false, true).await;
    let service = IndexerService::new(&h.ctx);
    let mut def = service.get(id).await.unwrap();
    def.tags.insert(42);
    service.update(&def).await.unwrap();
    h.no_rate_limits().await;

    run(
        &h.ctx,
        &EpisodeSearch {
            episode_ids: Some(vec![EpisodeId::new(h.episodes[0])]),
        },
        CommandTrigger::Manual,
    )
    .await;
    assert!(searches(&indexer).await.is_empty());
}

#[tokio::test]
async fn missing_episode_search_searches_monitored_missing_episodes() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;
    h.add_sabnzbd(&sab).await;

    let message = run(
        &h.ctx,
        &MissingEpisodeSearch {
            series_id: None,
            monitored: true,
        },
        CommandTrigger::Manual,
    )
    .await;

    // Only S01E01 is monitored: a single-episode search.
    let queries = searches(&indexer).await;
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!(queries[0].get("ep").map(String::as_str), Some("1"));
    assert_eq!(sab_adds(&sab).await.len(), 1);
    assert_eq!(
        message.as_deref(),
        Some("Completed search for 1 episodes. 1 reports downloaded.")
    );
}

#[tokio::test]
async fn series_search_searches_monitored_seasons() {
    let h = harness().await;
    let indexer = indexer_server(&wanted_items()).await;
    let sab = sab_server().await;
    h.add_newznab("Mock Newznab", &indexer, false, true).await;
    h.add_sabnzbd(&sab).await;

    let message = run(
        &h.ctx,
        &SeriesSearch {
            series_id: SeriesId::new(h.series_id),
        },
        CommandTrigger::Manual,
    )
    .await;
    let queries = searches(&indexer).await;
    assert_eq!(queries.len(), 1);
    assert!(!queries[0].contains_key("ep"));
    assert_eq!(sab_adds(&sab).await.len(), 1);
    assert_eq!(
        message.as_deref(),
        Some("Series search completed. 1 reports downloaded.")
    );
}
