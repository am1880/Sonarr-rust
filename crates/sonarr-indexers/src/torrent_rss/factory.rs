//! Cached parser selection (upstream `TorrentRssParserFactory`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{DetectTorrentRssSettings, TorrentRssIndexerParserSettings, TorrentRssIndexerSettings};
use crate::common::RssParser;
use crate::IndexerError;

/// Detection results are cached for 7 days, as upstream.
const CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Builds the parser for a torrent RSS feed, detecting its format on first
/// use and caching the result per settings (failures are not cached).
pub struct TorrentRssParserFactory {
    detector: Arc<dyn DetectTorrentRssSettings>,
    cache: Mutex<HashMap<String, (Instant, TorrentRssIndexerParserSettings)>>,
}

impl TorrentRssParserFactory {
    pub fn new(detector: Arc<dyn DetectTorrentRssSettings>) -> Self {
        Self {
            detector,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// A factory detecting feed formats with [`TorrentRssSettingsDetector`]
    /// over `client`.
    pub fn with_client(client: reqwest::Client) -> Self {
        Self::new(Arc::new(super::TorrentRssSettingsDetector::new(client)))
    }

    fn cached(&self, key: &str) -> Option<TorrentRssIndexerParserSettings> {
        let cache = self.cache.lock().ok()?;
        cache
            .get(key)
            .filter(|(at, _)| at.elapsed() < CACHE_TTL)
            .map(|(_, s)| s.clone())
    }

    /// The (cached or freshly detected) parser settings.
    pub async fn parser_settings(
        &self,
        settings: &TorrentRssIndexerSettings,
    ) -> Result<TorrentRssIndexerParserSettings, IndexerError> {
        let key = serde_json::to_string(settings).unwrap_or_else(|_| settings.base_url.clone());

        if let Some(s) = self.cached(&key) {
            return Ok(s);
        }

        let detected = self.detector.detect(settings).await?.ok_or_else(|| {
            IndexerError::UnsupportedFeed("Could not parse feed from the configured URL".into())
        })?;

        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(key, (Instant::now(), detected.clone()));
        }
        Ok(detected)
    }

    /// Upstream `GetParser`.
    pub async fn get_parser(
        &self,
        settings: &TorrentRssIndexerSettings,
    ) -> Result<RssParser, IndexerError> {
        Ok(Self::parser_for(&self.parser_settings(settings).await?))
    }

    /// The parser for detected settings.
    pub fn parser_for(settings: &TorrentRssIndexerParserSettings) -> RssParser {
        if settings.use_eztv_format {
            return RssParser::ezrss();
        }
        RssParser {
            use_guid_info_url: false,
            parse_seeders_in_description: settings.parse_seeders_in_description,
            use_enclosure_url: settings.use_enclosure_url,
            use_enclosure_length: settings.use_enclosure_length,
            parse_size_in_description: settings.parse_size_in_description,
            size_element_name: settings.size_element_name.clone(),
            ..RssParser::torrent()
        }
    }
}
