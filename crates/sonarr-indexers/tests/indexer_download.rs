//! `Indexer::download`: fetching release files through each provider
//! (upstream `GetDownloadRequest` + the download clients' fetch), with
//! wiremock standing in for the indexers.

use std::time::Duration;

use serde_json::json;
use sonarr_indexers::common::DownloadRetry;
use sonarr_indexers::torrent_rss::{TorrentRssIndexer, TorrentRssIndexerSettings};
use sonarr_indexers::{
    create_indexer, default_settings, Indexer, IndexerDefinition, IndexerError, ReleaseDownload,
    SharedState,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TORRENT: &[u8] = b"d8:announce14:http://tracker4:infod6:lengthi1024e4:name8:show.mkv12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
const NZB: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><head/><file poster="p" date="1" subject="s"><groups><group>a.b</group></groups><segments><segment bytes="1" number="1">x@y</segment></segments></file></nzb>"#;

const TORRENT_INDEXERS: [&str; 8] = [
    "Torznab",
    "TorrentRssIndexer",
    "Nyaa",
    "IPTorrents",
    "Torrentleech",
    "BroadcastheNet",
    "HDBits",
    "FileList",
];
const USENET_INDEXERS: [&str; 2] = ["Newznab", "Fanzub"];

fn build(implementation: &str, settings: serde_json::Value) -> Box<dyn Indexer> {
    let client = reqwest::Client::new();
    let indexer = create_indexer(
        implementation,
        IndexerDefinition::new(7, implementation),
        &settings,
        client.clone(),
        &SharedState::new(client),
    )
    .unwrap();
    indexer.set_rate_limit(Duration::ZERO);
    if let Some(base) = indexer.http_base() {
        base.set_download_retry(DownloadRetry {
            delay: Duration::from_millis(1),
            max_retries: 2,
        });
    }
    indexer
}

fn provider(implementation: &str) -> Box<dyn Indexer> {
    build(
        implementation,
        default_settings(implementation).unwrap_or_else(|| json!({})),
    )
}

#[tokio::test]
async fn every_torrent_provider_downloads_and_validates_torrents() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/download/1.torrent"))
        .and(header("accept", "application/x-bittorrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/download/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>Please log in</html>"))
        .mount(&server)
        .await;

    for implementation in TORRENT_INDEXERS {
        let indexer = provider(implementation);
        let link = format!("{}/download/1.torrent?passkey=secret", server.uri());
        match indexer.download(&link).await {
            Ok(ReleaseDownload::File(bytes)) => assert_eq!(bytes, TORRENT, "{implementation}"),
            other => panic!("{implementation}: {other:?}"),
        }
        let err = indexer
            .download(&format!("{}/download/login", server.uri()))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, IndexerError::InvalidRelease(m) if m == "Invalid torrent file"),
            "{implementation}: {err:?}"
        );
    }
}

#[tokio::test]
async fn every_usenet_provider_downloads_and_validates_nzbs() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/getnzb/1.nzb"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(NZB))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/getnzb/error"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<?xml version="1.0"?><error code="429" description="Request limit reached"/>"#,
        ))
        .mount(&server)
        .await;

    for implementation in USENET_INDEXERS {
        let indexer = provider(implementation);
        let link = format!("{}/getnzb/1.nzb?apikey=secret", server.uri());
        match indexer.download(&link).await {
            Ok(ReleaseDownload::File(bytes)) => assert_eq!(bytes, NZB, "{implementation}"),
            other => panic!("{implementation}: {other:?}"),
        }
        // Usenet downloads send no torrent Accept header.
        let requests = server.received_requests().await.unwrap();
        let last: &Request = requests.last().unwrap();
        assert_ne!(
            last.headers.get("accept").map(|v| v.as_bytes()),
            Some(&b"application/x-bittorrent"[..]),
            "{implementation}"
        );

        let err = indexer
            .download(&format!("{}/getnzb/error", server.uri()))
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Invalid NZB: Contains indexer error: 429 - Request limit reached",
            "{implementation}"
        );
    }
}

#[tokio::test]
async fn redirects_are_followed_and_magnet_redirects_returned() {
    let server = MockServer::start().await;
    let magnet = "magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=show";
    Mock::given(path("/redirect"))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "/file.torrent"))
        .mount(&server)
        .await;
    Mock::given(path("/file.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .mount(&server)
        .await;
    Mock::given(path("/magnet"))
        .respond_with(ResponseTemplate::new(301).insert_header("Location", magnet))
        .mount(&server)
        .await;
    Mock::given(path("/nowhere"))
        .respond_with(ResponseTemplate::new(302))
        .mount(&server)
        .await;

    let indexer = provider("Torznab");
    assert_eq!(
        indexer
            .download(&format!("{}/redirect", server.uri()))
            .await
            .unwrap(),
        ReleaseDownload::File(TORRENT.to_vec())
    );
    assert_eq!(
        indexer
            .download(&format!("{}/magnet", server.uri()))
            .await
            .unwrap(),
        ReleaseDownload::Magnet(magnet.to_string())
    );
    let err = indexer
        .download(&format!("{}/nowhere", server.uri()))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Remote website tried to redirect without providing a location."
    );
}

#[tokio::test]
async fn http_errors_map_like_upstream() {
    let server = MockServer::start().await;
    Mock::given(path("/gone"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(path("/limited"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
        .mount(&server)
        .await;
    Mock::given(path("/flaky"))
        .respond_with(ResponseTemplate::new(503))
        .expect(3)
        .mount(&server)
        .await;
    Mock::given(path("/forbidden"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;

    let indexer = provider("Newznab");
    let get = |p: &str| format!("{}/{p}?apikey=supersecretkey", server.uri());

    let err = indexer.download(&get("gone")).await.unwrap_err();
    assert!(
        matches!(err, IndexerError::ReleaseUnavailable(_)),
        "{err:?}"
    );
    assert!(!err.to_string().contains("supersecretkey"), "{err}");

    let err = indexer.download(&get("limited")).await.unwrap_err();
    assert!(
        matches!(
            err,
            IndexerError::RequestLimitReached {
                retry_after: Some(d)
            } if d == Duration::from_secs(120)
        ),
        "{err:?}"
    );

    let err = indexer.download(&get("flaky")).await.unwrap_err();
    assert!(
        matches!(err, IndexerError::HttpStatus { status: 503, .. }),
        "{err:?}"
    );
    assert!(!err.to_string().contains("supersecretkey"), "{err}");

    let err = indexer.download(&get("forbidden")).await.unwrap_err();
    assert!(
        matches!(err, IndexerError::HttpStatus { status: 403, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn torrent_rss_sends_its_cookie_to_the_feed_host_only() {
    let feed = MockServer::start().await;
    let other = MockServer::start().await;
    Mock::given(path("/dl/1.torrent"))
        .and(header("cookie", "uid=1; pass=abc"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .mount(&feed)
        .await;
    Mock::given(path("/dl/1.torrent"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(TORRENT))
        .mount(&other)
        .await;
    // A redirect to another host must not take the cookie along.
    Mock::given(path("/dl/2.torrent"))
        .and(header("cookie", "uid=1; pass=abc"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/dl/1.torrent", other.uri())),
        )
        .mount(&feed)
        .await;

    let indexer = TorrentRssIndexer::with_default_factory(
        IndexerDefinition::new(3, "Feed"),
        TorrentRssIndexerSettings {
            base_url: format!("{}/rss", feed.uri()),
            cookie: Some("uid=1; pass=abc".into()),
            ..Default::default()
        },
        reqwest::Client::new(),
    );

    let request = indexer.download_request(&format!("{}/dl/1.torrent", feed.uri()));
    assert_eq!(
        request.cookies,
        vec![
            ("uid".to_string(), "1".to_string()),
            ("pass".to_string(), "abc".to_string())
        ]
    );
    assert!(indexer
        .download_request(&format!("{}/dl/1.torrent", other.uri()))
        .cookies
        .is_empty());

    assert!(matches!(
        indexer
            .download(&format!("{}/dl/1.torrent", feed.uri()))
            .await
            .unwrap(),
        ReleaseDownload::File(_)
    ));
    assert!(matches!(
        indexer
            .download(&format!("{}/dl/2.torrent", feed.uri()))
            .await
            .unwrap(),
        ReleaseDownload::File(_)
    ));
    let to_other = other.received_requests().await.unwrap();
    assert_eq!(to_other.len(), 1);
    assert!(to_other[0].headers.get("cookie").is_none());
}
