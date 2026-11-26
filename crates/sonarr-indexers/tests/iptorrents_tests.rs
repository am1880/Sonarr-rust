//! Port of upstream `IPTorrentsFixture`.

use chrono::{TimeZone, Utc};
use sonarr_indexers::iptorrents::{IPTorrents, IPTorrentsSettings};
use sonarr_indexers::IndexerDefinition;
use sonarr_indexers::{DownloadProtocol, Indexer, IndexerError};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

fn settings(url: &str) -> IPTorrentsSettings {
    IPTorrentsSettings {
        base_url: url.into(),
        ..Default::default()
    }
}

#[test]
fn should_validate_old_feed_format() {
    assert!(
        settings("https://iptorrents.com/torrents/rss?u=snip;tp=snip;3;80;93;37;download")
            .validate()
            .is_valid()
    );
}

#[test]
fn should_validate_new_feed_format() {
    assert!(
        settings("https://iptorrents.com/t.rss?u=USERID;tp=APIKEY;3;80;93;37;download")
            .validate()
            .is_valid()
    );
}

#[test]
fn should_not_validate_bad_format() {
    assert!(!settings("http://fake.com/").validate().is_valid());
}

#[test]
fn should_not_validate_no_download_format() {
    let result = settings("https://iptorrents.com/t.rss?u=USERID;tp=APIKEY;3;80;93;37").validate();
    assert!(!result.is_valid());
    assert!(result
        .errors()
        .any(|f| f.error_message == "Use Direct Download Url (;download)"));
}

#[tokio::test]
async fn should_parse_recent_feed_from_iptorrents() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(fixture("iptorrents/IPTorrents.xml")),
        )
        .mount(&server)
        .await;

    let indexer = IPTorrents::new(
        IndexerDefinition::new(1, "IPTorrents"),
        settings(&format!("{}/", server.uri())),
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    let releases = indexer.fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(r.title, "24 S03E12 720p WEBRip h264-DRAWER");
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "http://iptorrents.com/download.php/1234/24.S03E12.720p.WEBRip.h264-DRAWER.torrent?torrent_pass=abcd"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.indexer, "IPTorrents");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2014, 5, 12, 19, 6, 34).unwrap()
    );
    assert_eq!(r.size, 1471026299);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);

    assert!(!indexer.supports_search());
    indexer.test().await.unwrap();
}

#[tokio::test]
async fn should_map_http_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "30"))
        .mount(&server)
        .await;
    let indexer = IPTorrents::new(
        IndexerDefinition::new(1, "IPTorrents"),
        settings(&format!("{}/", server.uri())),
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    let result = indexer.fetch_recent().await;
    assert!(
        matches!(
            result,
            Err(IndexerError::RequestLimitReached { retry_after: Some(d) }) if d.as_secs() == 30
        ),
        "{result:?}"
    );

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let indexer = IPTorrents::new(
        IndexerDefinition::new(1, "IPTorrents"),
        settings(&format!("{}/", server.uri())),
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    assert!(matches!(
        indexer.fetch_recent().await,
        Err(IndexerError::HttpStatus { status: 403, .. })
    ));
    assert!(matches!(indexer.test().await, Err(IndexerError::Auth(_))));
}
