//! Port of upstream `TorznabFixture`.

#[path = "newznab_common/mod.rs"]
mod newznab_common;

use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use newznab_common::*;
use sonarr_indexers::common::is_valid;
use sonarr_indexers::newznab::NewznabCapabilitiesProvider;
use sonarr_indexers::torznab::{Torznab, TorznabSettings, JACKETT_ALL_WARNING};
use sonarr_indexers::IndexerDefinition;
use sonarr_indexers::{DownloadProtocol, Indexer, IndexerError, IndexerFlags};
use wiremock::MockServer;

const CAPS: &str = r#"<caps><categories><category id="1" name="Name1"/></categories></caps>"#;

fn subject_with(server: &MockServer, edit: impl FnOnce(&mut TorznabSettings)) -> Torznab {
    let mut settings = TorznabSettings::new(format!("{}/", server.uri()));
    settings.newznab.categories = vec![1];
    edit(&mut settings);
    let client = reqwest::Client::new();
    let caps = Arc::new(NewznabCapabilitiesProvider::new(client.clone()));
    let indexer = Torznab::new(IndexerDefinition::new(1, "Torznab"), settings, client, caps);
    indexer.set_rate_limit(Duration::ZERO);
    indexer
}

fn subject(server: &MockServer) -> Torznab {
    subject_with(server, |_| {})
}

async fn server_with(caps: &str, feed: &str) -> MockServer {
    let server = MockServer::start().await;
    mount_caps(&server, caps).await;
    mount_feed(&server, "tvsearch", feed).await;
    server
}

#[tokio::test]
async fn should_parse_recent_feed_from_torznab_hdaccess_net() {
    let server = server_with(CAPS, &fixture("torznab/torznab_hdaccess_net.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "Better Call Saul S01E05 Alpine Shepherd 1080p NF WEBRip DD5.1 x264"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "https://hdaccess.net/download.php?torrent=11515&passkey=123456"
    );
    assert_eq!(
        r.info_url.as_deref(),
        Some("https://hdaccess.net/details.php?id=11515&hit=1")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("https://hdaccess.net/details.php?id=11515&hit=1#comments")
    );
    assert_eq!(r.indexer, "Torznab");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2015, 3, 14, 21, 10, 42).unwrap()
    );
    assert_eq!(r.size, 2538463390);
    assert_eq!(r.tvdb_id, 273181);
    assert_eq!(r.tv_rage_id, 37780);
    assert_eq!(r.imdb_id.as_deref(), Some("tt3032476"));
    assert_eq!(
        r.info_hash.as_deref(),
        Some("63e07ff523710ca268567dad344ce1e0e6b7e8a3")
    );
    assert_eq!(r.seeders, Some(7));
    assert_eq!(r.peers, Some(7));
}

#[tokio::test]
async fn should_parse_recent_feed_from_torznab_tpb() {
    let server = server_with(CAPS, &fixture("torznab/torznab_tpb.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    let magnet = "magnet:?xt=urn:btih:9fb267cff5ae5603f07a347676ec3bf3e35f75e1&dn=Game+of+Thrones+S05E02+HDTV+x264-Xclusive+%5Beztv%5D&tr=udp:%2F%2Fopen.demonii.com:1337&tr=udp:%2F%2Ftracker.coppersurfer.tk:6969&tr=udp:%2F%2Ftracker.leechers-paradise.org:6969&tr=udp:%2F%2Fexodus.desync.com:6969";
    assert_eq!(r.title, "Series Title S05E02 HDTV x264-Xclusive [eztv]");
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(r.magnet_url.as_deref(), Some(magnet));
    assert_eq!(r.download_url, magnet);
    assert_eq!(
        r.info_url.as_deref(),
        Some("https://thepiratebay.se/torrent/11811366/Series_Title_S05E02_HDTV_x264-Xclusive_%5Beztv%5D")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("https://thepiratebay.se/torrent/11811366/Series_Title_S05E02_HDTV_x264-Xclusive_%5Beztv%5D")
    );
    assert_eq!(r.indexer, "Torznab");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2015, 4, 12, 3, 34, 0).unwrap()
    );
    assert_eq!(r.size, 388895872);
    assert_eq!(
        r.info_hash.as_deref(),
        Some("9fb267cff5ae5603f07a347676ec3bf3e35f75e1")
    );
    assert_eq!(r.seeders, Some(34128));
    assert_eq!(r.peers, Some(36724));
}

#[tokio::test]
async fn should_parse_recent_feed_from_torznab_animetosho() {
    let server = server_with(CAPS, &fixture("torznab/torznab_animetosho.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();

    assert_eq!(releases.len(), 2);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "[finFAGs]_Frame_Arms_Girl_07_(1280x720_TV_AAC)_[1262B6F7].mkv"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "http://storage.localhost/torrents/123451.torrent"
    );
    assert_eq!(
        r.info_url.as_deref(),
        Some("https://localhost/view/finfags-_frame_arms_girl_07_-1280x720_tv_aac-_-1262b6f7-mkv.123451")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("https://localhost/view/finfags-_frame_arms_girl_07_-1280x720_tv_aac-_-1262b6f7-mkv.123451")
    );
    assert_eq!(r.indexer, "Torznab");
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2017, 5, 17, 20, 36, 6).unwrap()
    );
    assert_eq!(r.size, 316477946);
    assert_eq!(r.tvdb_id, 0);
    assert_eq!(r.tv_rage_id, 0);
    assert_eq!(
        r.info_hash.as_deref(),
        Some("2d69a861bef5a9f2cdf791b7328e37b7953205e1")
    );
    assert_eq!(r.seeders, None);
    assert_eq!(r.peers, None);
}

async fn page_size_for(caps: &str) -> i32 {
    let server = MockServer::start().await;
    mount_caps(&server, caps).await;
    subject(&server).page_size().await
}

#[tokio::test]
async fn should_use_best_pagesize_reported_by_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="30" default="25"/></caps>"#).await,
        30
    );
}

#[tokio::test]
async fn should_not_use_pagesize_over_100_even_if_reported_in_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="250" default="25"/></caps>"#).await,
        100
    );
}

#[tokio::test]
async fn should_use_pagesize_over_100_if_reported_in_caps() {
    assert_eq!(
        page_size_for(r#"<caps><limits max="250" default="200"/></caps>"#).await,
        200
    );
}

#[test]
fn url_and_api_not_jackett_all() {
    let mut settings = TorznabSettings::new("http://localhost:9117/");
    settings.newznab.api_path = "/api".into();
    assert!(is_valid(settings.validate()));
}

#[tokio::test]
async fn jackett_all_url_should_not_validate() {
    for path in ["/torznab/all/api", "/api/v2.0/indexers/all/results/torznab"] {
        let server = server_with(CAPS, &fixture("torznab/torznab_tpb.xml")).await;
        let subject = subject_with(&server, |s| {
            s.newznab.base_url = format!("{}{path}", server.uri())
        });

        let warnings = subject.test().await.unwrap();
        assert_eq!(warnings.len(), 1, "{path}");
        assert!(warnings[0].is_warning);
        assert_eq!(warnings[0].error_message, JACKETT_ALL_WARNING);
        subject.test().await.unwrap();
    }
}

#[tokio::test]
async fn jackett_all_api_should_not_validate() {
    for path in ["/torznab/all/api", "/api/v2.0/indexers/all/results/torznab"] {
        let server = server_with(CAPS, &fixture("torznab/torznab_tpb.xml")).await;
        let subject = subject_with(&server, |s| s.newznab.api_path = path.to_string());

        let warnings = subject.test().await.unwrap();
        assert_eq!(warnings.len(), 1, "{path}");
        assert!(warnings[0].is_warning);
        subject.test().await.unwrap();
    }
}

// --- Additional coverage ---------------------------------------------------

fn flag_item(guid: &str, attrs: &str) -> String {
    format!(
        r#"<item><title>t</title><guid>{guid}</guid><pubDate>Sat, 31 Aug 2024 12:28:40 +0300</pubDate>
        <enclosure url="http://x/{guid}.torrent" length="5" type="application/x-bittorrent"/>{attrs}</item>"#
    )
}

#[tokio::test]
async fn parses_torznab_flags_and_peer_sums() {
    let a = |n: &str, v: &str| format!(r#"<torznab:attr name="{n}" value="{v}"/>"#);
    let items = [
        flag_item("free", &a("downloadvolumefactor", "0")),
        flag_item("half", &a("downloadvolumefactor", "0.5")),
        flag_item("f25", &a("downloadvolumefactor", "0.75")),
        flag_item("f75", &a("downloadvolumefactor", "0.25")),
        flag_item("double", &a("uploadvolumefactor", "2")),
        flag_item(
            "tags",
            &format!("{}{}", a("tag", "Internal"), a("tag", "scene")),
        ),
        flag_item(
            "sum",
            &format!(
                "{}{}{}",
                a("seeders", "3"),
                a("leechers", "4"),
                a("language", "French")
            ),
        ),
        flag_item("plain", ""),
    ]
    .concat();
    let feed = format!(
        r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>{items}</channel></rss>"#
    );
    let server = server_with(CAPS, &feed).await;
    let releases = subject(&server).fetch_recent().await.unwrap();
    let get = |g: &str| releases.iter().find(|r| r.guid == g).unwrap();

    assert_eq!(get("free").indexer_flags, IndexerFlags::FREELEECH);
    assert_eq!(get("half").indexer_flags, IndexerFlags::HALFLEECH);
    assert_eq!(get("f25").indexer_flags, IndexerFlags::FREELEECH25);
    assert_eq!(get("f75").indexer_flags, IndexerFlags::FREELEECH75);
    assert_eq!(get("double").indexer_flags, IndexerFlags::DOUBLE_UPLOAD);
    assert_eq!(
        get("tags").indexer_flags,
        IndexerFlags::INTERNAL | IndexerFlags::SCENE
    );
    assert_eq!(get("plain").indexer_flags, IndexerFlags::NONE);
    assert_eq!(get("plain").size, 5);
    let sum = get("sum");
    assert_eq!(sum.seeders, Some(3));
    assert_eq!(sum.peers, Some(7));
    assert_eq!(sum.languages, vec!["French"]);
}

#[tokio::test]
async fn usenet_feed_on_torznab_is_rejected() {
    let server = server_with(CAPS, &fixture("newznab/newznab_nzb_su.xml")).await;
    let releases = subject(&server).fetch_recent().await.unwrap();
    assert!(releases.is_empty());
}

#[tokio::test]
async fn torznab_api_key_error() {
    let server = server_with(CAPS, &fixture("newznab/unauthorized.xml")).await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Auth(ref m) if m == "Invalid API key"),
        "{err:?}"
    );

    let server = server_with(CAPS, r#"<error code="900" description="Oops"/>"#).await;
    let err = subject(&server).fetch_recent().await.unwrap_err();
    assert!(
        matches!(err, IndexerError::Other(ref m) if m == "Torznab error detected: Oops"),
        "{err:?}"
    );
}
