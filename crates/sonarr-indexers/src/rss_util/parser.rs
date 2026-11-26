//! Generic RSS item parsing: upstream `RssParser`, `TorrentRssParser` and
//! `EzrssTorrentRssParser` as one configurable struct.

use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;

use super::http::IndexerResponse;
use super::xml::{load_feed_document, XmlDocument, XmlElement};
use super::{combine_url, html_decode, parse_date, parse_size, RssError};
use crate::ReleaseInfo;

pub const NZB_ENCLOSURE_MIME_TYPE: &str = "application/x-nzb";
pub const TORRENT_ENCLOSURE_MIME_TYPE: &str = "application/x-bittorrent";
pub const MAGNET_ENCLOSURE_MIME_TYPE: &str = "application/x-bittorrent;x-scheme-handler/magnet";

/// Which upstream parser class the configuration corresponds to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RssParserKind {
    /// `RssParser`: plain releases.
    #[default]
    Usenet,
    /// `TorrentRssParser`: also fills seeders/peers/info hash/magnet.
    Torrent,
    /// `EzrssTorrentRssParser`: a torrent parser that rejects EZRSS's
    /// "No items exist" placeholder feed.
    Ezrss,
}

/// An RSS `<enclosure>` (upstream `RssEnclosure`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RssEnclosure {
    pub url: Option<String>,
    pub mime_type: Option<String>,
    pub length: i64,
}

/// A configurable RSS feed parser. Construct with [`RssParser::new`],
/// [`RssParser::torrent`] or [`RssParser::ezrss`] and adjust the options.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RssParser {
    pub kind: RssParserKind,
    /// Use the `guid` element as info URL.
    pub use_guid_info_url: bool,
    /// Use the enclosure as download URL.
    pub use_enclosure_url: bool,
    /// Use the enclosure length as size.
    pub use_enclosure_length: bool,
    /// Parse "Size: 1.3 GB" style text in the description as size.
    pub parse_size_in_description: bool,
    /// Enclosure MIME types to prefer, in order. When set, enclosures of
    /// other types are ignored.
    pub preferred_enclosure_mime_types: Option<Vec<String>>,

    // --- torrent options (ignored for `Usenet`) ---
    /// Peers = leechers + seeders.
    pub calculate_peers_as_sum: bool,
    /// Element (any namespace, by local name) holding the info hash.
    pub info_hash_element_name: Option<String>,
    /// Parse seeders/leechers/peers counts out of the description.
    pub parse_seeders_in_description: bool,
    pub peers_element_name: Option<String>,
    pub seeds_element_name: Option<String>,
    /// Element holding the size, used when no other size was found.
    pub size_element_name: Option<String>,
    pub magnet_element_name: Option<String>,
}

static SEEDERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:Seeder)s?:\s+(?<a>\d+)|(?<b>\d+)\s+(?:seeder)s?")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static LEECHERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:Leecher)s?:\s+(?<a>\d+)|(?<b>\d+)\s+(?:leecher)s?")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});
static PEERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:Peer)s?:\s+(?<a>\d+)|(?<b>\d+)\s+(?:peer)s?")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Per-item failure: `Unsupported` aborts the whole feed (upstream
/// `UnsupportedFeedException`), anything else only skips the item.
enum ItemError {
    Unsupported(String),
    Other(String),
}

impl From<RssError> for ItemError {
    fn from(e: RssError) -> Self {
        match e {
            RssError::UnsupportedFeed(m) => ItemError::Unsupported(m),
            other => ItemError::Other(other.to_string()),
        }
    }
}

type ItemResult<T> = Result<T, ItemError>;

fn not_blank(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|v| !v.trim().is_empty())
}

/// `Enumerable.SingleOrDefault`.
fn single_or_default<'a>(
    items: Vec<&'a XmlElement>,
    what: &str,
) -> ItemResult<Option<&'a XmlElement>> {
    match items.len() {
        0 => Ok(None),
        1 => Ok(items.into_iter().next()),
        _ => Err(ItemError::Other(format!(
            "Sequence contains more than one '{what}' element"
        ))),
    }
}

fn parse_count(caps: &regex::Captures<'_>) -> ItemResult<i32> {
    let value = caps
        .name("a")
        .or_else(|| caps.name("b"))
        .map(|m| m.as_str())
        .unwrap_or_default();
    value
        .parse::<i32>()
        .map_err(|e| ItemError::Other(format!("invalid count '{value}': {e}")))
}

fn parse_int_element(e: &XmlElement) -> ItemResult<i32> {
    let value = e.value();
    value
        .trim()
        .parse::<i32>()
        .map_err(|err| ItemError::Other(format!("invalid integer '{value}': {err}")))
}

/// A random GUID string (upstream uses `Guid.NewGuid()` for items without a
/// `guid`).
fn new_guid() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut h1 = state.build_hasher();
    h1.write_u64(n);
    let a = h1.finish();
    let mut h2 = state.build_hasher();
    h2.write_u64(a ^ n.rotate_left(17));
    let b = h2.finish();
    let bytes = ((a as u128) << 64) | b as u128;
    let bytes = (bytes & !(0xF_u128 << 76)) | (0x4_u128 << 76);
    let bytes = (bytes & !(0x3_u128 << 62)) | (0x2_u128 << 62);
    let hex = format!("{bytes:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut bits: u64 = 0;
    let mut nbits = 0;
    let mut out = Vec::new();
    for c in s.chars() {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u64 - 'A' as u64,
            c @ '2'..='7' => c as u64 - '2' as u64 + 26,
            _ => return None,
        };
        bits = (bits << 5) | v;
        nbits += 5;
        if nbits >= 8 {
            nbits -= 8;
            out.push((bits >> nbits) as u8);
            bits &= (1 << nbits) - 1;
        }
    }
    Some(out)
}

/// Extracts the (v1, else v2) info hash from a magnet link as uppercase hex
/// (upstream `MagnetLink.Parse(url).InfoHashes.V1OrV2.ToHex()`).
pub(crate) fn magnet_info_hash(magnet: &str) -> Option<String> {
    let query = magnet.strip_prefix("magnet:")?.trim_start_matches('?');
    let mut v1 = None;
    let mut v2 = None;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if !key.starts_with("xt") {
            continue;
        }
        if let Some(hash) = value.strip_prefix("urn:btih:") {
            if hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
                v1 = Some(hash.to_ascii_uppercase());
            } else if hash.len() == 32 {
                let bytes = base32_decode(hash)?;
                v1 = Some(bytes.iter().map(|b| format!("{b:02X}")).collect());
            } else {
                return None;
            }
        } else if let Some(hash) = value.strip_prefix("urn:btmh:1220") {
            if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
                v2 = Some(hash.to_ascii_uppercase());
            }
        }
    }
    v1.or(v2)
}

fn torrent_mime_types() -> Vec<String> {
    vec![
        TORRENT_ENCLOSURE_MIME_TYPE.to_string(),
        MAGNET_ENCLOSURE_MIME_TYPE.to_string(),
    ]
}

impl RssParser {
    /// Upstream `new RssParser()`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Upstream `new TorrentRssParser()`: prefers torrent / magnet
    /// enclosures.
    pub fn torrent() -> Self {
        Self {
            kind: RssParserKind::Torrent,
            preferred_enclosure_mime_types: Some(torrent_mime_types()),
            ..Self::default()
        }
    }

    /// Upstream `new EzrssTorrentRssParser()`.
    pub fn ezrss() -> Self {
        Self {
            kind: RssParserKind::Ezrss,
            preferred_enclosure_mime_types: Some(torrent_mime_types()),
            use_guid_info_url: true,
            use_enclosure_length: false,
            use_enclosure_url: true,
            seeds_element_name: Some("seeds".into()),
            info_hash_element_name: Some("infoHash".into()),
            size_element_name: Some("contentLength".into()),
            magnet_element_name: Some("magnetURI".into()),
            ..Self::default()
        }
    }

    fn is_torrent(&self) -> bool {
        self.kind != RssParserKind::Usenet
    }

    /// Parses a feed response into releases (upstream `ParseResponse`).
    /// Items that fail to parse are skipped, except for unsupported-feed
    /// problems (such as a missing `pubDate`), which fail the whole feed.
    pub fn parse_response(&self, response: &IndexerResponse) -> Result<Vec<ReleaseInfo>, RssError> {
        pre_process(response)?;

        let document = load_feed_document(&response.content)?;
        let items = document.rss_items();

        if self.kind == RssParserKind::Ezrss
            && items.len() == 1
            && self.title(items[0]) == "No items exist - Try again later"
        {
            return Err(RssError::Indexer("No results were found".into()));
        }

        let mut releases = Vec::with_capacity(items.len());
        for item in items {
            match self.process_item(item, &response.request.url) {
                Ok(release) => {
                    tracing::trace!("Parsed: {}", release.title);
                    releases.push(release);
                }
                Err(ItemError::Unsupported(m)) => return Err(RssError::UnsupportedFeed(m)),
                Err(ItemError::Other(m)) => {
                    tracing::error!(
                        "An error occurred while processing feed item '{}': {}",
                        item.title(),
                        m
                    );
                }
            }
        }
        Ok(releases)
    }

    /// The RSS items of a response, without the status / content checks
    /// (upstream `TorrentRssParser.GetItems`).
    pub fn load_document(response: &IndexerResponse) -> Result<XmlDocument, RssError> {
        load_feed_document(&response.content)
    }

    fn process_item(&self, item: &XmlElement, base_url: &str) -> ItemResult<ReleaseInfo> {
        let title = self.title(item);
        let mut release = ReleaseInfo {
            guid: item
                .element("guid")
                .map(XmlElement::value)
                .unwrap_or_else(new_guid),
            title: title.clone(),
            publish_date: self.publish_date(item)?,
            download_url: self.download_url(item, base_url)?.unwrap_or_default(),
            info_url: if self.use_guid_info_url {
                parse_url(base_url, item.element("guid").map(XmlElement::value))
            } else {
                None
            },
            comment_url: parse_url(base_url, item.element("comments").map(XmlElement::value)),
            ..ReleaseInfo::default()
        };

        release.size = self
            .size(item)
            .map_err(|_| ItemError::Other(format!("Unable to parse size from: {title}")))?;

        if self.is_torrent() {
            release.info_hash = self.info_hash(item, base_url)?;
            release.magnet_url = self.magnet_url(item, base_url)?;
            release.seeders = self.seeders(item)?;
            let peers = self.peers(item)?;
            release.peers = if self.calculate_peers_as_sum {
                match (peers, release.seeders) {
                    (Some(p), Some(s)) => Some(p + s),
                    _ => None,
                }
            } else {
                peers
            };
        }

        Ok(release)
    }

    fn title(&self, item: &XmlElement) -> String {
        html_decode(&item.try_get_value("title", "Unknown"))
    }

    fn publish_date(&self, item: &XmlElement) -> ItemResult<DateTime<Utc>> {
        let date = item.try_get_value("pubDate", "");
        if date.trim().is_empty() {
            return Err(ItemError::Unsupported(
                "Each item in the RSS feed must have a pubDate element with a valid publish date."
                    .into(),
            ));
        }
        parse_date(&date).map_err(|e| ItemError::Other(e.to_string()))
    }

    fn download_url(&self, item: &XmlElement, base_url: &str) -> ItemResult<Option<String>> {
        if self.use_enclosure_url {
            let enclosure = self.enclosure(item, true)?;
            return Ok(enclosure.and_then(|e| parse_url(base_url, e.url)));
        }
        Ok(parse_url(
            base_url,
            item.element("link").map(XmlElement::value),
        ))
    }

    /// All enclosures of an item.
    pub fn enclosures(item: &XmlElement) -> Vec<RssEnclosure> {
        item.elements("enclosure")
            .map(|e| RssEnclosure {
                url: e.attribute("url").map(str::to_string),
                mime_type: e.attribute("type").map(str::to_string),
                length: e
                    .attribute("length")
                    .and_then(|l| l.parse::<i64>().ok())
                    .unwrap_or(0),
            })
            .collect()
    }

    fn enclosure(
        &self,
        item: &XmlElement,
        enforce_mime_type: bool,
    ) -> ItemResult<Option<RssEnclosure>> {
        let enclosures = Self::enclosures(item);
        if enclosures.is_empty() {
            return Ok(None);
        }

        if let Some(preferred) = &self.preferred_enclosure_mime_types {
            for mime in preferred {
                if let Some(e) = enclosures
                    .iter()
                    .find(|e| e.mime_type.as_deref() == Some(mime.as_str()))
                {
                    return Ok(Some(e.clone()));
                }
            }
            if enforce_mime_type {
                return Ok(None);
            }
        }

        match enclosures.len() {
            1 => Ok(enclosures.into_iter().next()),
            _ => Err(ItemError::Other(
                "Sequence contains more than one enclosure".into(),
            )),
        }
    }

    fn size(&self, item: &XmlElement) -> ItemResult<i64> {
        let mut size = if self.use_enclosure_length {
            self.enclosure(item, true)?.map_or(0, |e| e.length)
        } else if self.parse_size_in_description && item.element("description").is_some() {
            let description = item.element("description").map(XmlElement::value);
            parse_size(&description.unwrap_or_default(), true)?
        } else {
            0
        };

        if self.is_torrent() && size == 0 {
            if let Some(name) = not_blank(&self.size_element_name) {
                if let Some(e) = single_or_default(item.find_descendants(name), name)? {
                    size = parse_size(&e.value(), true)?;
                }
            }
        }

        Ok(size)
    }

    fn info_hash(&self, item: &XmlElement, base_url: &str) -> ItemResult<Option<String>> {
        if let Some(name) = not_blank(&self.info_hash_element_name) {
            let e = item
                .find_descendants(name)
                .into_iter()
                .next()
                .ok_or_else(|| ItemError::Other(format!("Missing '{name}' element")))?;
            return Ok(Some(e.value()));
        }

        Ok(self
            .magnet_url(item, base_url)?
            .and_then(|m| magnet_info_hash(&m)))
    }

    fn magnet_url(&self, item: &XmlElement, base_url: &str) -> ItemResult<Option<String>> {
        if let Some(name) = not_blank(&self.magnet_element_name) {
            let e = item
                .find_descendants(name)
                .into_iter()
                .next()
                .ok_or_else(|| ItemError::Other(format!("Missing '{name}' element")))?;
            let url = e.value();
            if !url.trim().is_empty() && url.starts_with("magnet:") {
                return Ok(Some(url));
            }
        } else if let Some(url) = self.download_url(item, base_url)? {
            if !url.trim().is_empty() && url.starts_with("magnet:") {
                return Ok(Some(url));
            }
        }
        Ok(None)
    }

    fn description(item: &XmlElement) -> Option<String> {
        item.element("description").map(XmlElement::value)
    }

    fn seeders(&self, item: &XmlElement) -> ItemResult<Option<i32>> {
        if self.parse_seeders_in_description {
            if let Some(description) = Self::description(item) {
                if let Some(c) = SEEDERS.captures(&description) {
                    return parse_count(&c).map(Some);
                }
                if let (Some(p), Some(l)) = (
                    PEERS.captures(&description),
                    LEECHERS.captures(&description),
                ) {
                    return Ok(Some(parse_count(&p)? - parse_count(&l)?));
                }
            }
        }

        let name = self.seeds_element_name.as_deref().unwrap_or_default();
        if name.is_empty() {
            return Ok(None);
        }
        match single_or_default(item.find_descendants(name), name)? {
            Some(e) => parse_int_element(e).map(Some),
            None => Ok(None),
        }
    }

    fn peers(&self, item: &XmlElement) -> ItemResult<Option<i32>> {
        if self.parse_seeders_in_description {
            if let Some(description) = Self::description(item) {
                if let Some(p) = PEERS.captures(&description) {
                    return parse_count(&p).map(Some);
                }
                if let (Some(s), Some(l)) = (
                    SEEDERS.captures(&description),
                    LEECHERS.captures(&description),
                ) {
                    return Ok(Some(parse_count(&s)? + parse_count(&l)?));
                }
            }
        }

        if let Some(name) = not_blank(&self.peers_element_name) {
            let e = single_or_default(item.find_descendants(name), name)?
                .ok_or_else(|| ItemError::Other(format!("Missing '{name}' element")))?;
            return parse_int_element(e).map(Some);
        }

        Ok(None)
    }
}

/// Upstream `PreProcess`: rejects non-200 (non-5xx) responses and HTML
/// pages served instead of a feed.
pub(crate) fn pre_process(response: &IndexerResponse) -> Result<(), RssError> {
    if response.status != 200 && response.status < 500 {
        return Err(RssError::Indexer(format!(
            "Indexer API call resulted in an unexpected StatusCode [{}]",
            response.status
        )));
    }

    let html = response
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.contains("text/html"));
    if html && !response.request.accept.contains("text/html") {
        return Err(RssError::Indexer(
            "Indexer responded with html content. Site is likely blocked or unavailable.".into(),
        ));
    }

    Ok(())
}

/// Resolves a feed URL against the request URL; `None` when blank or
/// unparseable (upstream `ParseUrl`).
fn parse_url(base_url: &str, value: Option<String>) -> Option<String> {
    let value = value?;
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    match combine_url(base_url, value) {
        Ok(url) => Some(url),
        Err(_) => {
            tracing::debug!("Failed to parse url in feed item, ignoring.");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_magnet_hashes() {
        assert_eq!(
            magnet_info_hash("magnet:?xt=urn:btih:96cd620beda3efd7c4d7746ef94549d03a2eb13b&dn=x")
                .as_deref(),
            Some("96CD620BEDA3EFD7C4D7746EF94549D03A2EB13B")
        );
        assert_eq!(
            magnet_info_hash("magnet:?xt=urn:btih:ED6E7P5IQJZCOSWGOH4FPTAVCRHJVKB6").as_deref(),
            Some("20FC4FBFA88272274AC671F857CC15144E9AA83E")
        );
        assert_eq!(magnet_info_hash("magnet:?dn=x"), None);
        assert_eq!(magnet_info_hash("http://x"), None);
    }

    #[test]
    fn guids_are_unique() {
        let a = new_guid();
        let b = new_guid();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
    }
}
