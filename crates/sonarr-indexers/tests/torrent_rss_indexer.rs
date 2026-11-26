//! Port of upstream `TorrentRssIndexerFixture` (wiremock in place of the
//! mocked HTTP client).

use chrono::{DateTime, TimeZone, Utc};
use sonarr_indexers::torrent_rss::{TorrentRssIndexer, TorrentRssIndexerSettings};
use sonarr_indexers::{DownloadProtocol, Indexer, IndexerDefinition, IndexerError, ReleaseInfo};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const INDEXER_NAME: &str = "TorrentRssIndexer";

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

async fn given_recent_feed(file: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/recent"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture(file)))
        .mount(&server)
        .await;
    server
}

fn indexer(server: &MockServer, allow_zero_size: bool) -> TorrentRssIndexer {
    let settings = TorrentRssIndexerSettings {
        base_url: format!("{}/recent", server.uri()),
        allow_zero_size,
        ..Default::default()
    };
    let client = reqwest::Client::new();
    let detector = std::sync::Arc::new(
        sonarr_indexers::torrent_rss::TorrentRssSettingsDetector::new(client.clone()),
    );
    let factory = std::sync::Arc::new(sonarr_indexers::torrent_rss::TorrentRssParserFactory::new(
        detector,
    ));
    let indexer = TorrentRssIndexer::new(
        IndexerDefinition::new(1, INDEXER_NAME),
        settings,
        client,
        factory,
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    indexer
}

async fn fetch(file: &str, allow_zero_size: bool) -> Vec<ReleaseInfo> {
    let server = given_recent_feed(file).await;
    indexer(&server, allow_zero_size)
        .fetch_recent()
        .await
        .unwrap_or_else(|e| panic!("{file}: {e:?}"))
}

fn date(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

#[tokio::test]
async fn should_parse_recent_feed_from_immortal_seed() {
    let releases = fetch("torrent_rss/ImmortalSeed.xml", false).await;
    assert_eq!(releases.len(), 50);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "Conan.2015.02.05.Jeff.Bridges.720p.HDTV.X264-CROOKS"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "https://immortalseed.me/download.php?type=rss&secret_key=12345678910&id=374534"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.indexer, INDEXER_NAME);
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2015, 2, 6, 13, 32, 26).unwrap()
    );
    assert_eq!(r.size, 984078090);
    assert!(r.info_hash.as_deref().unwrap_or_default().is_empty());
    assert!(r.magnet_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.peers, Some(8));
    assert_eq!(r.seeders, Some(6));
}

#[tokio::test]
async fn should_parse_recent_feed_from_ezrss() {
    let releases = fetch("torrent_rss/Ezrss.xml", false).await;
    assert_eq!(releases.len(), 3);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "S4C I Grombil Cyfandir Pell American Interior [PDTV - MVGROUP]"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(r.download_url, "http://re.zoink.it/20a4ed4eFC");
    assert_eq!(
        r.info_url.as_deref(),
        Some("http://eztv.it/ep/58439/s4c-i-grombil-cyfandir-pell-american-interior-pdtv-x264-mvgroup/")
    );
    assert_eq!(
        r.comment_url.as_deref(),
        Some("http://eztv.it/forum/discuss/58439/")
    );
    assert_eq!(r.indexer, INDEXER_NAME);
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2014, 9, 15, 18, 39, 0).unwrap()
    );
    assert_eq!(r.size, 796606175);
    assert_eq!(
        r.info_hash.as_deref(),
        Some("20FC4FBFA88272274AC671F857CC15144E9AA83E")
    );
    assert_eq!(
        r.magnet_url.as_deref(),
        Some("magnet:?xt=urn:btih:ED6E7P5IQJZCOSWGOH4FPTAVCRHJVKB6&dn=S4C.I.Grombil.Cyfandir.Pell.American.Interior.PDTV.x264-MVGroup")
    );
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_recent_feed_from_show_rss_info() {
    let releases = fetch("torrent_rss/ShowRSS.info.xml", true).await;
    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    let magnet = "magnet:?xt=urn:btih:96CD620BEDA3EFD7C4D7746EF94549D03A2EB13B&dn=The+Voice+S08E25+WEBRip+x264+WNN&tr=udp://tracker.coppersurfer.tk:6969/announce&tr=udp://tracker.leechers-paradise.org:6969&tr=udp://open.demonii.com:1337";
    assert_eq!(r.title, "The Voice 8x25");
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(r.download_url, magnet);
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.indexer, INDEXER_NAME);
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2015, 5, 15, 8, 30, 1).unwrap()
    );
    assert_eq!(r.size, 0);
    assert_eq!(
        r.info_hash.as_deref(),
        Some("96CD620BEDA3EFD7C4D7746EF94549D03A2EB13B")
    );
    assert_eq!(r.magnet_url.as_deref(), Some(magnet));
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_recent_feed_from_doki() {
    let releases = fetch("torrent_rss/Doki.xml", true).await;
    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "[Doki] PriPara   50 (848x480 h264 AAC) [6F0B49FD] mkv"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "http://tracker.anime-index.org/download.php?id=82d8ad84403e01a7786130905ca169a3429e657f&f=%5BDoki%5D+PriPara+-+50+%28848x480+h264+AAC%29+%5B6F0B49FD%5D.mkv.torrent"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(
        r.publish_date,
        Utc.with_ymd_and_hms(2015, 7, 2, 8, 18, 29).unwrap()
    );
    assert_eq!(r.size, 0);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_recent_feed_from_extra_torrents() {
    let releases = fetch("torrent_rss/ExtraTorrents.xml", false).await;
    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "One.Piece.E334.D ED.720p.HDTV.x264-W4F-={SPARROW}=-"
    );
    assert_eq!(
        r.download_url,
        "http://ac.me/download/4722030/One.Piece.E334.D+ED.720p.HDTV.x264-W4F-%3D%7BSPARROW%7D%3D-.torrent"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.publish_date, date("2016-02-21T09:51:54Z"));
    assert_eq!(r.size, 562386947);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_recent_feed_from_lime_torrents() {
    let releases = fetch("torrent_rss/LimeTorrents.xml", false).await;
    assert_eq!(releases.len(), 5);
    let r = &releases[0];
    assert_eq!(r.title, "The Expanse 2x04 (720p-HDTV-x264-SVA)[VTV]");
    assert_eq!(
        r.download_url,
        "http://itorrents.org/torrent/51C578C9823DD58F6EEA287C368ED935843D63AB.torrent?title=The-Expanse-2x04-(720p-HDTV-x264-SVA)[VTV]"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(
        r.comment_url.as_deref(),
        Some("http://www.limetorrents.cc/The-Expanse-2x04-(720p-HDTV-x264-SVA)[VTV]-torrent-8643587.html")
    );
    assert_eq!(r.publish_date, date("2017-02-16T05:24:26+03:00"));
    assert_eq!(r.size, 880496711);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_recent_feed_from_anime_tosho_without_size() {
    let releases = fetch("torrent_rss/AnimeTosho_NoSize.xml", false).await;
    assert_eq!(releases.len(), 2);
    let r = &releases[0];
    assert_eq!(r.title, "[FFF] Ore Monogatari!! - Vol.01 [BD][720p-AAC]");
    assert_eq!(
        r.download_url,
        "http://storage.animetosho.org/torrents/85a570f25067f69b3c83b901ce6c00c491345288/%5BFFF%5D%20Ore%20Monogatari%21%21%20-%20Vol.01%20%5BBD%5D%5B720p-AAC%5D.torrent"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(
        r.comment_url.as_deref(),
        Some("https://animetosho.org/view/fff-ore-monogatari-vol-01-bd-720p-aac.1009077")
    );
    assert_eq!(r.publish_date, date("2016-08-02T13:48:04Z"));
    assert_eq!(
        r.size,
        (1.366_f64 * 1024.0 * 1024.0 * 1024.0).round() as i64
    );
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_parse_multi_enclosure_from_anime_tosho() {
    let releases = fetch("torrent_rss/AnimeTosho_NoSize.xml", false).await;
    assert_eq!(releases.len(), 2);
    let r = &releases[1];
    assert_eq!(r.title, "DAYS - 05 (1280x720 HEVC2 AAC).mkv");
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "http://storage.animetosho.org/torrents/4b58360143d59a55cbd922397a3eaa378165f3ff/DAYS%20-%2005%20%281280x720%20HEVC2%20AAC%29.torrent"
    );
}

#[tokio::test]
async fn should_parse_recent_feed_from_alpha_ratio() {
    let releases = fetch("torrent_rss/AlphaRatio.xml", false).await;
    assert_eq!(releases.len(), 2);
    let r = &releases[1];
    assert_eq!(
        r.title,
        "TvHD 465860 465831 WWE.RAW.2016.11.28.720p.HDTV.x264-KYR"
    );
    assert_eq!(r.download_protocol, DownloadProtocol::Torrent);
    assert_eq!(
        r.download_url,
        "https://alpharatio.cc/torrents.php?action=download&authkey=private_auth_key&torrent_pass=private_torrent_pass&id=465831"
    );
}

#[tokio::test]
async fn should_parse_recent_feed_from_evolution_world_without_size() {
    let releases = fetch("torrent_rss/EvolutionWorld.xml", true).await;
    assert_eq!(releases.len(), 2);
    let r = &releases[0];
    assert_eq!(
        r.title,
        "[TVShow --> TVShow Bluray 720p] Fargo S01 Complete Season 1 720p BRRip DD5.1 x264-PSYPHER [SEEDERS (3)/LEECHERS (0)]"
    );
    assert_eq!(
        r.download_url,
        "http://ew.pw/download.php?id=dea071a7a62a0d662538d46402fb112f30b8c9fa&f=Fargo%20S01%20Complete%20Season%201%20720p%20BRRip%20DD5.1%20x264-PSYPHER.torrent&auth=secret"
    );
    assert!(r.info_url.as_deref().unwrap_or_default().is_empty());
    assert!(r.comment_url.as_deref().unwrap_or_default().is_empty());
    assert_eq!(r.publish_date, date("2017-08-13T22:21:43Z"));
    assert_eq!(r.size, 0);
    assert_eq!(r.info_hash, None);
    assert_eq!(r.magnet_url, None);
    assert_eq!(r.peers, None);
    assert_eq!(r.seeders, None);
}

#[tokio::test]
async fn should_record_indexer_failure_if_unsupported_feed() {
    let server = given_recent_feed("torrent_rss/invalid/TorrentDay_NoPubDate.xml").await;
    let result = indexer(&server, false).fetch_recent().await;
    assert!(
        matches!(&result, Err(IndexerError::UnsupportedFeed(m)) if m.contains("pubDate")),
        "{result:?}"
    );
}

#[tokio::test]
async fn should_send_cookies_and_test_successfully() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/recent"))
        .and(header("cookie", "uid=1; pass=secret"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("torrent_rss/Ezrss.xml")))
        .mount(&server)
        .await;

    let settings = TorrentRssIndexerSettings {
        base_url: format!("{}/recent/", server.uri()),
        cookie: Some("uid=1; pass=secret".into()),
        ..Default::default()
    };
    let indexer = TorrentRssIndexer::with_default_factory(
        IndexerDefinition::new(1, INDEXER_NAME),
        settings,
        reqwest::Client::new(),
    );
    indexer.set_rate_limit(std::time::Duration::ZERO);
    indexer.test().await.unwrap();
    assert!(!indexer.supports_search());
    assert_eq!(indexer.fetch_recent().await.unwrap().len(), 3);
}

#[tokio::test]
async fn should_fail_test_for_unparseable_feed() {
    let server = given_recent_feed("torrent_rss/invalid/TorrentDay_NoPubDate.xml").await;
    let result = indexer(&server, false).test().await;
    assert!(
        matches!(&result, Err(IndexerError::UnsupportedFeed(m)) if m.starts_with("Indexer feed is not supported")),
        "{result:?}"
    );
}

#[test]
fn should_validate_settings() {
    let valid = TorrentRssIndexerSettings {
        base_url: "https://example.org/rss".into(),
        ..Default::default()
    };
    assert!(valid.validate().is_valid());
    assert!(!TorrentRssIndexerSettings::default().validate().is_valid());
}

#[test]
fn should_round_trip_upstream_settings_json() {
    let json = r#"{"baseUrl":"https://x/rss","cookie":null,"allowZeroSize":true,"minimumSeeders":3,
        "seedCriteria":{"seedRatio":null,"seedTime":60,"seasonPackSeedGoal":0},
        "rejectBlocklistedTorrentHashesWhileGrabbing":false,"multiLanguages":[],"failDownloads":[0,1]}"#;
    let s: TorrentRssIndexerSettings = serde_json::from_str(json).unwrap();
    assert!(s.allow_zero_size);
    assert_eq!(s.minimum_seeders, 3);
    assert_eq!(s.seed_criteria.seed_time, Some(60));
    assert_eq!(s.fail_downloads, vec![0, 1]);
    let out = serde_json::to_value(&s).unwrap();
    assert_eq!(out["baseUrl"], "https://x/rss");
    assert_eq!(
        out["rejectTorrentFilesWithBlockedExtensionsWhileGrabbing"],
        false
    );
}
