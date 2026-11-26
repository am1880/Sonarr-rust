//! Port of upstream `TorrentleechFixture`.

use chrono::{TimeZone, Utc};
use sonarr_indexers::torrentleech::{Torrentleech, TorrentleechSettings};
use sonarr_indexers::{DownloadProtocol, Indexer};
use sonarr_indexers::{IndexerDefinition, RequestGenerator};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

#[tokio::test]
async fn should_parse_recent_feed_from_torrentleech() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/abcd"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(fixture("torrentleech/Torrentleech.xml")),
        )
        .mount(&server)
        .await;

    let settings = TorrentleechSettings {
        base_url: format!("{}/", server.uri()),
        api_key: "abcd".into(),
        ..Default::default()
    };
    let indexer = Torrentleech::new(
        IndexerDefinition::new(1, "Torrentleech"),
        settings,
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    let releases = indexer.fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(r.title, "Classic Car Rescue S02E04 720p HDTV x264-C4TV");
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "http://www.torrentleech.org/rss/download/513575/1234/Classic.Car.Rescue.S02E04.720p.HDTV.x264-C4TV.torrent"
    );
    assert_eq!(
        r.info_url.as_deref(),
        Some("http://www.torrentleech.org/torrent/513575")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("http://www.torrentleech.org/torrent/513575#comments")
    );
    assert_eq!(r.indexer, "Torrentleech");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2014, 5, 12, 19, 15, 28).unwrap()
    );
    assert_eq!(r.size, 0);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, Some(7 + 1));
    assert_eq!(r.seeders, Some(1));

    indexer.test().await.unwrap();
}

#[test]
fn should_build_feed_url_and_validate() {
    let settings = TorrentleechSettings {
        api_key: "key".into(),
        ..Default::default()
    };
    assert!(settings.validate().is_valid());
    let indexer = Torrentleech::new(
        IndexerDefinition::default(),
        settings,
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    assert_eq!(
        indexer
            .request_generator()
            .recent_requests()
            .first_request()
            .map(|r| r.url.clone()),
        Some("http://rss.torrentleech.org/key".to_string())
    );
    assert!(!TorrentleechSettings::default().validate().is_valid());
    assert!(!format!("{:?}", indexer.settings()).contains("key\""));
}
