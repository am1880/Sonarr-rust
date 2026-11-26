//! Port of upstream `TorrentRssParserFactoryFixture`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sonarr_indexers::common::RssParserKind;
use sonarr_indexers::torrent_rss::{
    DetectTorrentRssSettings, TorrentRssIndexerParserSettings, TorrentRssIndexerSettings,
    TorrentRssParserFactory,
};
use sonarr_indexers::IndexerError;

#[derive(Default)]
struct MockDetector {
    result: Mutex<Option<TorrentRssIndexerParserSettings>>,
    calls: AtomicUsize,
}

impl MockDetector {
    fn given(&self, result: Option<TorrentRssIndexerParserSettings>) {
        if let Ok(mut r) = self.result.lock() {
            *r = result;
        }
    }

    fn given_successful(&self) {
        self.given(Some(TorrentRssIndexerParserSettings {
            use_enclosure_length: true,
            parse_size_in_description: false,
            ..Default::default()
        }));
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl DetectTorrentRssSettings for MockDetector {
    async fn detect(
        &self,
        _settings: &TorrentRssIndexerSettings,
    ) -> Result<Option<TorrentRssIndexerParserSettings>, IndexerError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.result.lock().ok().and_then(|r| r.clone()))
    }
}

fn setup() -> (Arc<MockDetector>, TorrentRssParserFactory) {
    let detector = Arc::new(MockDetector::default());
    let factory = TorrentRssParserFactory::new(detector.clone());
    (detector, factory)
}

fn settings1() -> TorrentRssIndexerSettings {
    TorrentRssIndexerSettings {
        base_url: "http://my.indexer.com/".into(),
        ..Default::default()
    }
}

fn settings2() -> TorrentRssIndexerSettings {
    TorrentRssIndexerSettings {
        base_url: "http://my.other.indexer.com/".into(),
        ..Default::default()
    }
}

fn settings3() -> TorrentRssIndexerSettings {
    TorrentRssIndexerSettings {
        base_url: "http://my.indexer.com/".into(),
        allow_zero_size: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn should_return_ezrssparser() {
    let (detector, factory) = setup();
    detector.given(Some(TorrentRssIndexerParserSettings {
        use_eztv_format: true,
        ..Default::default()
    }));

    let parser = factory.get_parser(&settings1()).await.unwrap();
    assert_eq!(parser.kind, RssParserKind::Ezrss);
}

#[tokio::test]
async fn should_return_generic_torrentrssparser() {
    let (detector, factory) = setup();
    detector.given(Some(TorrentRssIndexerParserSettings {
        parse_seeders_in_description: true,
        parse_size_in_description: true,
        size_element_name: Some("Hello".into()),
        ..Default::default()
    }));

    let parser = factory.get_parser(&settings1()).await.unwrap();
    assert_eq!(parser.kind, RssParserKind::Torrent);
    assert!(parser.parse_seeders_in_description);
    assert!(parser.parse_size_in_description);
    assert_eq!(parser.size_element_name.as_deref(), Some("Hello"));
}

#[tokio::test]
async fn should_throw_on_failure() {
    let (detector, factory) = setup();
    detector.given(None);

    assert!(matches!(
        factory.get_parser(&settings1()).await,
        Err(IndexerError::UnsupportedFeed(_))
    ));
}

#[tokio::test]
async fn should_cache_settings_for_same_baseurl() {
    let (detector, factory) = setup();
    detector.given_successful();

    let p1 = factory.get_parser(&settings1()).await.unwrap();
    let p2 = factory.get_parser(&settings1()).await.unwrap();

    assert_eq!(p1, p2);
    assert_eq!(detector.calls(), 1);
}

#[tokio::test]
async fn should_not_cache_failure() {
    let (detector, factory) = setup();
    detector.given(None);
    assert!(factory.get_parser(&settings1()).await.is_err());

    detector.given_successful();
    assert!(factory.get_parser(&settings1()).await.is_ok());

    assert_eq!(detector.calls(), 2);
}

#[tokio::test]
async fn should_not_cache_settings_for_different_baseurl() {
    let (detector, factory) = setup();
    detector.given_successful();

    factory.get_parser(&settings1()).await.unwrap();
    factory.get_parser(&settings2()).await.unwrap();

    assert_eq!(detector.calls(), 2);
}

#[tokio::test]
async fn should_not_cache_settings_for_different_settings() {
    let (detector, factory) = setup();
    detector.given_successful();

    factory.get_parser(&settings1()).await.unwrap();
    factory.get_parser(&settings3()).await.unwrap();

    assert_eq!(detector.calls(), 2);
}
