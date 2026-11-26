//! Port of upstream `TorrentRssSettingsDetectorFixture`.

use sonarr_indexers::common::{IndexerRequest, IndexerResponse};
use sonarr_indexers::torrent_rss::{
    DetectTorrentRssSettings, TorrentRssIndexerParserSettings, TorrentRssIndexerSettings,
    TorrentRssSettingsDetector,
};
use sonarr_indexers::IndexerError;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const INDEXER_URL: &str = "http://my.indexer.tv/recent";

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

fn settings(allow_zero_size: bool) -> TorrentRssIndexerSettings {
    TorrentRssIndexerSettings {
        base_url: INDEXER_URL.into(),
        allow_zero_size,
        ..Default::default()
    }
}

fn detect(
    file: &str,
    allow_zero_size: bool,
) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError> {
    let response = IndexerResponse::ok(IndexerRequest::rss(INDEXER_URL), fixture(file));
    TorrentRssSettingsDetector::detect_from_response(&response, &settings(allow_zero_size))
}

fn expected(
    eztv: bool,
    enclosure_url: bool,
    enclosure_length: bool,
    size_in_description: bool,
    seeders_in_description: bool,
    size_element: Option<&str>,
) -> TorrentRssIndexerParserSettings {
    TorrentRssIndexerParserSettings {
        use_eztv_format: eztv,
        use_enclosure_url: enclosure_url,
        use_enclosure_length: enclosure_length,
        parse_size_in_description: size_in_description,
        parse_seeders_in_description: seeders_in_description,
        size_element_name: size_element.map(str::to_string),
    }
}

#[test]
fn should_detect_rss_settings_for_ezrss() {
    assert_eq!(
        detect("torrent_rss/Ezrss.xml", false).unwrap(),
        Some(expected(true, false, false, false, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_speed_cd() {
    assert_eq!(
        detect("torrent_rss/speed.cd.xml", false).unwrap(),
        Some(expected(false, false, false, true, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_immortal_seed() {
    assert_eq!(
        detect("torrent_rss/ImmortalSeed.xml", false).unwrap(),
        Some(expected(false, false, false, true, true, None))
    );
}

#[test]
fn should_detect_rss_settings_for_show_rss_info() {
    assert_eq!(
        detect("torrent_rss/ShowRSS.info.xml", true).unwrap(),
        Some(expected(false, true, false, false, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_transmit_the_net() {
    assert_eq!(
        detect("torrent_rss/TransmitTheNet.xml", false).unwrap(),
        Some(expected(false, true, false, true, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_bit_hdtv() {
    assert_eq!(
        detect("torrent_rss/BitHdtv.xml", false).unwrap(),
        Some(expected(false, false, false, false, false, Some("size")))
    );
}

#[test]
fn should_detect_rss_settings_for_doki() {
    assert_eq!(
        detect("torrent_rss/Doki.xml", true).unwrap(),
        Some(expected(false, true, false, false, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_extra_torrents() {
    assert_eq!(
        detect("torrent_rss/ExtraTorrents.xml", true).unwrap(),
        Some(expected(false, true, true, false, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_lime_torrents() {
    assert_eq!(
        detect("torrent_rss/LimeTorrents.xml", true).unwrap(),
        Some(expected(false, true, true, false, false, None))
    );
}

#[test]
fn should_detect_rss_settings_for_alpha_ratio() {
    assert_eq!(
        detect("torrent_rss/AlphaRatio.xml", true).unwrap(),
        Some(expected(false, false, false, true, false, None))
    );
}

#[test]
#[ignore = "upstream ignores this case too: cannot reliably reject unparseable titles"]
fn should_reject_rss_settings_for_awesome_hd() {
    assert_eq!(detect("torrent_rss/AwesomeHD.xml", true).unwrap(), None);
}

#[test]
fn should_detect_rss_settings_for_anime_tosho_without_size() {
    assert_eq!(
        detect("torrent_rss/AnimeTosho_NoSize.xml", true).unwrap(),
        Some(expected(false, true, false, true, false, None))
    );
}

#[test]
fn should_detect_recent_feed() {
    for file in [
        "iptorrents/IPTorrents.xml",
        "nyaa/Nyaa.xml",
        "torrent_rss/torznab/torznab_hdaccess_net.xml",
        "torrent_rss/torznab/torznab_tpb.xml",
        "torrent_rss/torznab/torznab_animetosho.xml",
    ] {
        let result = detect(file, false);
        assert!(matches!(result, Ok(Some(_))), "{file}: {result:?}");
    }
}

#[test]
fn should_reject_recent_feed_with_invalid_downloadurl() {
    let err = detect(
        "torrent_rss/invalid/ImmortalSeed_InvalidDownloadUrl.xml",
        false,
    )
    .unwrap_err();
    assert!(
        matches!(&err, IndexerError::UnsupportedFeed(m) if m.contains("download url")),
        "{err:?}"
    );
}

#[test]
fn should_reject_recent_feed_without_pub_date() {
    let err = detect("torrent_rss/invalid/TorrentDay_NoPubDate.xml", false).unwrap_err();
    assert!(
        matches!(&err, IndexerError::UnsupportedFeed(m) if m.contains("RSS feed must have a pubDate")),
        "{err:?}"
    );
}

#[test]
fn should_detect_feed_without_size() {
    for file in [
        "torrentleech/Torrentleech.xml",
        "torrent_rss/invalid/Eztv_InvalidSize.xml",
        "torrent_rss/invalid/ImmortalSeed_InvalidSize.xml",
        "torrent_rss/Doki.xml",
    ] {
        let settings = detect(file, true)
            .unwrap_or_else(|e| panic!("{file}: {e:?}"))
            .unwrap_or_else(|| panic!("{file}: not detected"));
        assert!(!settings.use_enclosure_length, "{file}");
        assert!(!settings.parse_size_in_description, "{file}");
        assert_eq!(settings.size_element_name, None, "{file}");
    }
}

#[test]
fn should_reject_feed_without_size() {
    for file in [
        "torrent_rss/invalid/Eztv_InvalidSize.xml",
        "torrent_rss/invalid/ImmortalSeed_InvalidSize.xml",
    ] {
        let err = detect(file, false).unwrap_err();
        assert!(
            matches!(&err, IndexerError::UnsupportedFeed(m) if m.contains("content size")),
            "{file}: {err:?}"
        );
    }
}

#[tokio::test]
async fn should_detect_over_http() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("torrent_rss/Ezrss.xml")))
        .expect(1)
        .mount(&server)
        .await;

    let detector = TorrentRssSettingsDetector::new(reqwest::Client::new());
    let settings = TorrentRssIndexerSettings {
        base_url: format!("{}/feed/", server.uri()),
        ..Default::default()
    };
    let result = detector.detect(&settings).await.unwrap();
    assert_eq!(
        result,
        Some(expected(true, false, false, false, false, None))
    );
}

#[tokio::test]
async fn should_return_none_when_feed_unreachable() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let detector = TorrentRssSettingsDetector::new(reqwest::Client::new());
    let settings = TorrentRssIndexerSettings {
        base_url: server.uri(),
        ..Default::default()
    };
    assert_eq!(detector.detect(&settings).await.unwrap(), None);
}
