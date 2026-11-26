//! The shared `HttpIndexerBase` behaviour through real providers: the
//! per-indexer rate limit, its sharing through the registry's
//! `SharedState`, and the RSS-sync position on the `Indexer` trait.

use std::time::{Duration, Instant};

use serde_json::json;
use sonarr_indexers::nyaa::{Nyaa, NyaaSettings};
use sonarr_indexers::{create_indexer, Indexer, IndexerDefinition, SharedState};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const FEED: &str = r#"<?xml version="1.0"?><rss xmlns:nyaa="https://nyaa.si/xmlns/nyaa"><channel>
<item><title>Show - 01</title><guid>a</guid><link>http://x/a.torrent</link>
<pubDate>Mon, 01 Jan 2024 10:00:00 +0000</pubDate>
<nyaa:seeders>3</nyaa:seeders><nyaa:leechers>1</nyaa:leechers>
<nyaa:infoHash>aaaa</nyaa:infoHash><nyaa:size>1.2 GiB</nyaa:size></item>
<item><title>Show - 02</title><guid>b</guid><link>http://x/b.torrent</link>
<pubDate>Mon, 01 Jan 2024 11:00:00 +0000</pubDate>
<nyaa:seeders>3</nyaa:seeders><nyaa:leechers>1</nyaa:leechers>
<nyaa:infoHash>bbbb</nyaa:infoHash><nyaa:size>1.2 GiB</nyaa:size></item>
</channel></rss>"#;

async fn feed_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(FEED))
        .mount(&server)
        .await;
    server
}

fn nyaa(server: &MockServer, id: i32) -> Nyaa {
    Nyaa::new(
        IndexerDefinition::new(id, "Nyaa"),
        NyaaSettings {
            base_url: server.uri(),
            ..Default::default()
        },
        reqwest::Client::new(),
    )
}

#[tokio::test]
async fn requests_to_one_indexer_are_rate_limited() {
    let server = feed_server().await;
    let indexer = nyaa(&server, 1);
    indexer.set_rate_limit(Duration::from_millis(400));

    let start = Instant::now();
    indexer.fetch_recent().await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(400));
    indexer.fetch_recent().await.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(400));
}

#[tokio::test]
async fn zero_rate_limit_disables_waiting() {
    let server = feed_server().await;
    let indexer = nyaa(&server, 1);
    indexer.set_rate_limit(Duration::ZERO);
    let start = Instant::now();
    for _ in 0..3 {
        indexer.fetch_recent().await.unwrap();
    }
    assert!(start.elapsed() < Duration::from_millis(1500));
}

#[tokio::test]
async fn shared_state_rate_limits_across_instances_of_the_same_indexer() {
    let server = feed_server().await;
    let shared = SharedState::new(reqwest::Client::new());
    let settings = json!({ "baseUrl": server.uri() });
    let make = |id: i32| {
        let indexer = create_indexer(
            "Nyaa",
            IndexerDefinition::new(id, "Nyaa"),
            &settings,
            reqwest::Client::new(),
            &shared,
        )
        .unwrap();
        indexer.set_rate_limit(Duration::from_millis(400));
        indexer
    };

    let start = Instant::now();
    make(5).fetch_recent().await.unwrap();
    // A different indexer is not held back...
    make(6).fetch_recent().await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(400));
    // ...but a fresh instance of indexer 5 is.
    make(5).fetch_recent().await.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(400));
}

#[tokio::test]
async fn rss_sync_position_is_exposed_on_the_trait() {
    let server = feed_server().await;
    let indexer: Box<dyn Indexer> = Box::new(nyaa(&server, 3));
    indexer.set_rate_limit(Duration::ZERO);
    assert!(indexer.last_rss_sync_release().is_none());

    let releases = indexer.fetch_recent().await.unwrap();
    assert_eq!(releases.len(), 2);
    assert!(releases
        .iter()
        .all(|r| r.indexer_id == 3 && r.indexer == "Nyaa"));
    // The newest release by publish date is remembered.
    assert_eq!(indexer.last_rss_sync_release().unwrap().guid, "b");

    // Searches do not move the position.
    indexer.set_last_rss_sync_release(None);
    let criteria =
        sonarr_indexers::SearchCriteria::Special(sonarr_indexers::SpecialEpisodeSearchCriteria {
            base: Default::default(),
            episode_query_titles: vec!["Show".into()],
        });
    assert_eq!(indexer.search(&criteria).await.unwrap().len(), 2);
    assert!(indexer.last_rss_sync_release().is_none());
}
