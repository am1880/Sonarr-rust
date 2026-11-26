//! Generic RSS item parsing: upstream `RssParser`, `TorrentRssParser` and
//! `EzrssTorrentRssParser` as one configurable struct, plus the item helpers
//! (`GetGuid`, `GetEnclosure`, `PostProcess`, `newznab:attr` lookups, ...)
//! the Newznab and Torznab parsers build on.

use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;

use super::redact::redact;
use super::request::IndexerResponse;
use super::xml::{load_feed_document, XmlDocument, XmlElement};
use super::{combine_url, html_decode, parse_date, parse_size};
use crate::{IndexerError, ReleaseInfo};

/// Namespace of `newznab:attr` elements.
pub const NEWZNAB_NS: &str = "http://www.newznab.com/DTD/2010/feeds/attributes/";
/// Namespace of `torznab:attr` elements.
pub const TORZNAB_NS: &str = "http://torznab.com/schemas/2015/feed";

pub const NZB_ENCLOSURE_MIME_TYPE: &str = "application/x-nzb";
pub const TORRENT_ENCLOSURE_MIME_TYPE: &str = "application/x-bittorrent";
pub const MAGNET_ENCLOSURE_MIME_TYPE: &str = "application/x-bittorrent;x-scheme-handler/magnet";
/// Upstream `RssParser.PreferredEnclosureMimeTypes` of the Usenet parsers.
pub const USENET_ENCLOSURE_MIME_TYPES: &[&str] = &[NZB_ENCLOSURE_MIME_TYPE];
/// Upstream `TorrentRssParser.PreferredEnclosureMimeTypes`.
pub const TORRENT_ENCLOSURE_MIME_TYPES: &[&str] =
    &[TORRENT_ENCLOSURE_MIME_TYPE, MAGNET_ENCLOSURE_MIME_TYPE];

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
pub(crate) enum ItemError {
    Unsupported(String),
    Other(String),
}

impl From<IndexerError> for ItemError {
    fn from(e: IndexerError) -> Self {
        match e {
            IndexerError::UnsupportedFeed(m) => ItemError::Unsupported(m),
            other => ItemError::Other(other.to_string()),
        }
    }
}

pub(crate) type ItemResult<T> = Result<T, ItemError>;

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
pub(crate) fn new_guid() -> String {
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
    pub fn parse_response(
        &self,
        response: &IndexerResponse,
    ) -> Result<Vec<ReleaseInfo>, IndexerError> {
        pre_process(response)?;

        let document = load_xml_document(response)?;
        let items = document.rss_items();

        if self.kind == RssParserKind::Ezrss
            && items.len() == 1
            && get_title(items[0]) == "No items exist - Try again later"
        {
            return Err(IndexerError::Other("No results were found".into()));
        }

        parse_items(&items, response, |item| {
            self.process_item(item, &response.request.url)
        })
    }

    /// The RSS document of a response, without the status / content checks
    /// (upstream `TorrentRssParser.GetItems`).
    pub fn load_document(response: &IndexerResponse) -> Result<XmlDocument, IndexerError> {
        load_feed_document(&response.content)
    }

    fn process_item(&self, item: &XmlElement, base_url: &str) -> ItemResult<ReleaseInfo> {
        let title = get_title(item);
        let mut release = ReleaseInfo {
            guid: get_guid(item),
            title: title.clone(),
            publish_date: get_pub_date(item)?,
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
        get_enclosures(item)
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

// ---------------------------------------------------------------------------
// Item helpers shared with the Newznab / Torznab parsers
// ---------------------------------------------------------------------------

/// Upstream `RssParser.PreProcess`: rejects non-200 (non-5xx) responses and
/// HTML pages served instead of a feed.
pub(crate) fn pre_process(response: &IndexerResponse) -> Result<(), IndexerError> {
    if response.status != 200 && !response.has_http_server_error() {
        return Err(IndexerError::Other(format!(
            "Indexer API call resulted in an unexpected StatusCode [{}]",
            response.status
        )));
    }

    let html = response
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.contains("text/html"));
    if html && !response.request.accept().contains("text/html") {
        return Err(IndexerError::Other(
            "Indexer responded with html content. Site is likely blocked or unavailable.".into(),
        ));
    }

    Ok(())
}

/// Upstream `RssParser.LoadXmlDocument`: cleans and parses the body,
/// logging a (redacted, truncated) excerpt when it is not XML.
pub(crate) fn load_xml_document(response: &IndexerResponse) -> Result<XmlDocument, IndexerError> {
    load_feed_document(&response.content).inspect_err(|_| {
        let sample: String = response.content.chars().take(512).collect();
        tracing::debug!(
            "Truncated response content (originally {} characters): {}",
            response.content.len(),
            redact(&sample)
        );
    })
}

/// Upstream `ParseResponse`'s item loop: items that fail are logged and
/// skipped, an unsupported-feed problem fails the whole response.
pub(crate) fn parse_items(
    items: &[&XmlElement],
    response: &IndexerResponse,
    mut process: impl FnMut(&XmlElement) -> ItemResult<ReleaseInfo>,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    let mut releases = Vec::with_capacity(items.len());
    for item in items {
        match process(item) {
            Ok(release) => {
                tracing::trace!("Parsed: {}", release.title);
                releases.push(release);
            }
            Err(ItemError::Unsupported(m)) => return Err(IndexerError::UnsupportedFeed(m)),
            Err(ItemError::Other(m)) => tracing::error!(
                "An error occurred while processing feed item '{}' from {}: {}",
                item.title(),
                response.request.redacted_url(),
                m
            ),
        }
    }
    Ok(releases)
}

/// Upstream `GetGuid`: the `guid` element or a random GUID.
pub(crate) fn get_guid(item: &XmlElement) -> String {
    item.element("guid")
        .map(XmlElement::value)
        .unwrap_or_else(new_guid)
}

/// Upstream `GetTitle`: the `title` element (`"Unknown"`), HTML decoded.
pub(crate) fn get_title(item: &XmlElement) -> String {
    html_decode(&item.title())
}

/// Upstream `RssParser.GetPublishDate`: the `pubDate` element, required.
pub(crate) fn get_pub_date(item: &XmlElement) -> ItemResult<DateTime<Utc>> {
    let date = item.try_get_value("pubDate", "");
    if date.trim().is_empty() {
        return Err(ItemError::Unsupported(
            "Each item in the RSS feed must have a pubDate element with a valid publish date."
                .into(),
        ));
    }
    parse_date(&date).map_err(|e| ItemError::Other(e.to_string()))
}

/// All `<enclosure>` elements of an item (upstream `GetEnclosures`).
pub(crate) fn get_enclosures(item: &XmlElement) -> Vec<RssEnclosure> {
    item.elements("enclosure")
        .map(|e| RssEnclosure {
            url: e.attribute("url").map(str::to_string),
            mime_type: e.attribute("type").map(str::to_string),
            length: e
                .attribute("length")
                .and_then(|l| l.trim().parse::<i64>().ok())
                .unwrap_or(0),
        })
        .collect()
}

/// Upstream `GetEnclosure` with `enforceMimeType = true`: the first
/// enclosure of the first preferred MIME type present.
pub(crate) fn preferred_enclosure(item: &XmlElement, preferred: &[&str]) -> Option<RssEnclosure> {
    let enclosures = get_enclosures(item);
    preferred.iter().find_map(|wanted| {
        enclosures
            .iter()
            .find(|e| e.mime_type.as_deref() == Some(*wanted))
            .cloned()
    })
}

/// Upstream `ParseUrl`: resolves a feed URL against the request URL
/// (upstream `HttpUri + HttpUri`); `None` when blank or unparseable.
/// Absolute URLs, `magnet:` links included, are returned unchanged.
pub(crate) fn parse_url(base_url: &str, value: Option<String>) -> Option<String> {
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

/// Upstream `TrimEnd(string)`: removes one trailing occurrence of `suffix`.
pub(crate) fn trim_end_str<'a>(value: &'a str, suffix: &str) -> &'a str {
    value.strip_suffix(suffix).unwrap_or(value)
}

/// Upstream `PostProcess` of the Newznab / Torznab parsers: when no
/// enclosure has a preferred type, warn, and reject the page (return
/// `false`) if it carries the other protocol's enclosures.
pub(crate) fn post_process(
    items: &[&XmlElement],
    response: &IndexerResponse,
    expected: &str,
    preferred: &[&str],
    other_protocol: &[&str],
    other_indexer: &str,
) -> bool {
    let mut types: Vec<String> = Vec::new();
    for item in items {
        for enclosure in get_enclosures(item) {
            if let Some(t) = enclosure.mime_type {
                if !types.contains(&t) {
                    types.push(t);
                }
            }
        }
    }

    let Some(first) = types.first() else {
        return true;
    };
    if types.iter().any(|t| preferred.contains(&t.as_str())) {
        return true;
    }

    let url = response.request.redacted_url();
    if types.iter().any(|t| other_protocol.contains(&t.as_str())) {
        tracing::warn!(
            "{} does not contain {}, found {}, did you intend to add a {} indexer?",
            url,
            expected,
            first,
            other_indexer
        );
        return false;
    }

    tracing::warn!("{} does not contain {}, found {}.", url, expected, first);
    true
}

/// The `name`/`value` attributes of an item in one namespace
/// (`newznab:attr` / `torznab:attr`).
pub(crate) struct NsAttributes<'a> {
    attrs: Vec<(&'a str, &'a str)>,
}

impl<'a> NsAttributes<'a> {
    pub fn new(item: &'a XmlElement, ns: &'a str) -> Self {
        let attrs = item
            .elements_ns(Some(ns), "attr")
            .filter_map(|e| Some((e.attribute("name")?, e.attribute("value")?)))
            .collect();
        Self { attrs }
    }

    /// First value of `key` (case-insensitive), or `""` (upstream
    /// `TryGet{Newznab,Torznab}Attribute`).
    pub fn get(&self, key: &str) -> &'a str {
        self.attrs
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
            .unwrap_or("")
    }

    /// All values of `key` (case-insensitive).
    pub fn get_all(&self, key: &str) -> Vec<&'a str> {
        self.attrs
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
            .collect()
    }

    /// Upstream `GetTvdbId` / `GetTvRageId`: an integer attribute or 0.
    pub fn get_int_or_zero(&self, key: &str) -> i32 {
        self.get(key).trim().parse().unwrap_or(0)
    }

    /// Upstream `GetImdbId`: `tt` + zero padded number when positive.
    pub fn get_imdb_id(&self) -> Option<String> {
        match self.get("imdb").trim().parse::<i32>() {
            Ok(id) if id > 0 => Some(format!("tt{id:07}")),
            _ => None,
        }
    }

    /// Upstream `GetSize`: the `size` attribute.
    pub fn get_size(&self) -> Option<i64> {
        let size = self.get("size").trim();
        if size.is_empty() {
            None
        } else {
            size.parse().ok()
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
    fn resolves_urls() {
        let base = "http://indexer.local/api?t=tvsearch&apikey=secret";
        let p = |v: &str| parse_url(base, Some(v.to_string()));
        assert_eq!(
            p("details/1").as_deref(),
            Some("http://indexer.local/details/1")
        );
        assert_eq!(
            p("/getnzb/1.nzb").as_deref(),
            Some("http://indexer.local/getnzb/1.nzb")
        );
        assert_eq!(
            p("magnet:?xt=urn:btih:abc&dn=x").as_deref(),
            Some("magnet:?xt=urn:btih:abc&dn=x")
        );
        assert_eq!(p("  "), None);
        assert_eq!(parse_url(base, None), None);
    }

    #[test]
    fn guids_are_unique() {
        let a = new_guid();
        let b = new_guid();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
    }
}
