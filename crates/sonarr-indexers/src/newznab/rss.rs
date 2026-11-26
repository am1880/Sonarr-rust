//! Generic RSS parsing pieces used by the Newznab and Torznab parsers,
//! ported from upstream `Indexers/RssParser.cs`, `TorrentRssParser.cs` and
//! `XElementExtensions.cs`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use regex::Regex;

use super::xml::{html_decode, parse_document, XDocument, XElement};
use crate::IndexerError;

pub(crate) const NZB_ENCLOSURE_MIME_TYPE: &str = "application/x-nzb";
pub(crate) const TORRENT_ENCLOSURE_MIME_TYPE: &str = "application/x-bittorrent";
pub(crate) const MAGNET_ENCLOSURE_MIME_TYPE: &str =
    "application/x-bittorrent;x-scheme-handler/magnet";
pub(crate) const USENET_ENCLOSURE_MIME_TYPES: &[&str] = &[NZB_ENCLOSURE_MIME_TYPE];
pub(crate) const TORRENT_ENCLOSURE_MIME_TYPES: &[&str] =
    &[TORRENT_ENCLOSURE_MIME_TYPE, MAGNET_ENCLOSURE_MIME_TYPE];

/// A fetched indexer response (upstream `IndexerResponse`).
#[derive(Debug, Clone)]
pub struct IndexerResponse {
    /// The requested URL (may contain the API key: never log it unredacted).
    pub request_url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub content: String,
}

impl IndexerResponse {
    /// A `200 OK` XML response, handy for tests and offline parsing.
    pub fn ok(request_url: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            request_url: request_url.into(),
            status: 200,
            content_type: None,
            content: content.into(),
        }
    }

    pub(crate) fn has_http_error(&self) -> bool {
        self.status >= 400
    }

    pub(crate) fn has_http_server_error(&self) -> bool {
        self.status >= 500
    }
}

/// An RSS `<enclosure>` (upstream `RssEnclosure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RssEnclosure {
    pub url: Option<String>,
    pub r#type: Option<String>,
    pub length: i64,
}

/// Errors raised while processing a single feed item.
pub(crate) enum ItemError {
    /// The feed as a whole is unusable (upstream `UnsupportedFeedException`);
    /// aborts the parse.
    Unsupported(String),
    /// Only this item is broken; it is logged and skipped.
    Item(String),
}

static API_KEY_IN_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\b(?:apikey|api_key|passkey)=)[^&;\x22'<>\s]+")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Redacts API keys from a URL (or a response body) for logging.
pub(crate) fn redact_url(url: &str) -> String {
    API_KEY_IN_URL
        .replace_all(url, "${1}(removed)")
        .into_owned()
}

/// Loads the response body as XML (upstream `LoadXmlDocument`).
pub(crate) fn load_xml_document(response: &IndexerResponse) -> Result<XDocument, IndexerError> {
    parse_document(&response.content).map_err(|e| {
        let sample: String = response.content.chars().take(512).collect();
        tracing::debug!(
            "Truncated response content (originally {} characters): {}",
            response.content.len(),
            redact_url(&sample)
        );
        IndexerError::Parse(e.0)
    })
}

/// Upstream `RssParser.PreProcess`: rejects unexpected status codes and
/// HTML responses.
pub(crate) fn base_pre_process(response: &IndexerResponse) -> Result<(), IndexerError> {
    if response.status != 200 && !response.has_http_server_error() {
        return Err(IndexerError::HttpStatus {
            status: response.status,
            message: format!(
                "Indexer API call resulted in an unexpected StatusCode [{}]",
                response.status
            ),
        });
    }

    if response
        .content_type
        .as_deref()
        .is_some_and(|c| c.contains("text/html"))
    {
        // Indexer requests always accept RSS/XML only.
        return Err(IndexerError::Other(
            "Indexer responded with html content. Site is likely blocked or unavailable.".into(),
        ));
    }

    Ok(())
}

/// The `<item>` elements of `rss/channel`.
pub(crate) fn get_items(document: &XDocument) -> Vec<&XElement> {
    document
        .root
        .as_ref()
        .and_then(|root| root.element("channel"))
        .map(|channel| channel.elements("item").collect())
        .unwrap_or_default()
}

/// The item's title (upstream `Title()` extension), for log messages.
pub(crate) fn item_title(item: &XElement) -> String {
    item.try_get_value("title", "Unknown")
}

/// Upstream `GetGuid`: the `guid` element or a random GUID.
pub(crate) fn get_guid(item: &XElement) -> String {
    match item.element("guid") {
        Some(guid) => guid.value(),
        None => new_guid(),
    }
}

/// Upstream `GetTitle`: the `title` element, HTML decoded.
pub(crate) fn get_title(item: &XElement) -> String {
    html_decode(&item.try_get_value("title", "Unknown"))
}

/// Upstream `RssParser.GetPublishDate`: the `pubDate` element.
pub(crate) fn get_pub_date(item: &XElement) -> Result<DateTime<Utc>, ItemError> {
    let date = item.try_get_value("pubDate", "");
    if date.trim().is_empty() {
        return Err(ItemError::Unsupported(
            "Each item in the RSS feed must have a pubDate element with a valid publish date."
                .into(),
        ));
    }
    parse_date(&date).map_err(ItemError::Item)
}

/// All `<enclosure>` elements of an item.
pub(crate) fn get_enclosures(item: &XElement) -> Vec<RssEnclosure> {
    item.elements("enclosure")
        .map(|e| RssEnclosure {
            url: e.attr("url").map(str::to_string),
            r#type: e.attr("type").map(str::to_string),
            length: e
                .attr("length")
                .and_then(|l| l.trim().parse::<i64>().ok())
                .unwrap_or(0),
        })
        .collect()
}

/// Upstream `GetEnclosure` with `enforceMimeType = true` and a preferred
/// MIME type list.
pub(crate) fn get_preferred_enclosure(item: &XElement, preferred: &[&str]) -> Option<RssEnclosure> {
    let enclosures = get_enclosures(item);
    preferred.iter().find_map(|wanted| {
        enclosures
            .iter()
            .find(|e| e.r#type.as_deref() == Some(*wanted))
            .cloned()
    })
}

/// Upstream `TrimEnd(string)`: removes one trailing occurrence of `suffix`.
pub(crate) fn trim_end_str<'a>(value: &'a str, suffix: &str) -> &'a str {
    value.strip_suffix(suffix).unwrap_or(value)
}

static HAS_SCHEME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z][A-Za-z0-9+.\-]*:")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Upstream `ParseUrl`: resolves `value` against the request URL. Absolute
/// URLs (including `magnet:` links) are returned unchanged.
pub(crate) fn parse_url(value: &str, request_url: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    if HAS_SCHEME.is_match(value) {
        return Some(value.to_string());
    }

    match url::Url::parse(request_url).and_then(|base| base.join(value)) {
        Ok(url) => Some(url.to_string()),
        Err(e) => {
            tracing::debug!("Failed to parse Url {}, ignoring: {}", redact_url(value), e);
            None
        }
    }
}

/// Approximates .NET's `Uri.IsWellFormedUriString(url, UriKind.Absolute)`.
pub(crate) fn is_well_formed_absolute_uri(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(' ')
        && HAS_SCHEME.is_match(value)
        && url::Url::parse(value).is_ok()
}

static REMOVE_TIME_ZONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s[A-Z]{2,4}$").unwrap_or_else(|_| unreachable!("static regex is valid"))
});

/// Parses an RSS/Newznab date the way upstream's
/// `XElementExtensions.ParseDate` does: invariant culture, assuming UTC when
/// no offset is given and ignoring unknown trailing time zone names.
pub(crate) fn parse_date(value: &str) -> Result<DateTime<Utc>, String> {
    let value = value.trim();
    if let Some(date) = try_parse_date(value) {
        return Ok(date);
    }

    let stripped = REMOVE_TIME_ZONE.replace(value, "");
    if let Some(date) = try_parse_date(stripped.trim()) {
        return Ok(date);
    }

    tracing::warn!("Unable to parse {}", value);
    Err(format!("Unable to parse date '{value}'"))
}

fn try_parse_date(value: &str) -> Option<DateTime<Utc>> {
    if value.is_empty() {
        return None;
    }

    // .NET understands GMT/UTC/Z but no other zone abbreviations.
    let normalized = if let Some(prefix) = value
        .strip_suffix(" GMT")
        .or_else(|| value.strip_suffix(" UTC"))
        .or_else(|| value.strip_suffix(" UT"))
    {
        format!("{prefix} +0000")
    } else if REMOVE_TIME_ZONE.is_match(value) {
        return None;
    } else {
        value.to_string()
    };
    let value = normalized.as_str();

    if let Ok(d) = DateTime::parse_from_rfc2822(value) {
        return Some(d.with_timezone(&Utc));
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(value) {
        return Some(d.with_timezone(&Utc));
    }

    const OFFSET_FORMATS: &[&str] = &[
        "%a, %d %b %Y %H:%M:%S %z",
        "%a, %d %b %Y %H:%M %z",
        "%d %b %Y %H:%M:%S %z",
        "%Y-%m-%d %H:%M:%S %z",
        "%Y-%m-%d %H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
    ];
    for fmt in OFFSET_FORMATS {
        if let Ok(d) = DateTime::parse_from_str(value, fmt) {
            return Some(d.with_timezone(&Utc));
        }
    }

    const NAIVE_FORMATS: &[&str] = &[
        "%a, %d %b %Y %H:%M:%S",
        "%d %b %Y %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%SZ",
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M:%S",
        "%m/%d/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M:%S",
    ];
    for fmt in NAIVE_FORMATS {
        if let Ok(d) = NaiveDateTime::parse_from_str(value, fmt) {
            return Some(Utc.from_utc_datetime(&d));
        }
    }

    for fmt in ["%Y-%m-%d", "%Y/%m/%d", "%d %b %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(value, fmt) {
            return d.and_hms_opt(0, 0, 0).map(|d| Utc.from_utc_datetime(&d));
        }
    }

    None
}

/// A random GUID-formatted string (upstream `Guid.NewGuid()`), used when an
/// item has no `guid` element.
pub(crate) fn new_guid() -> String {
    use std::hash::{BuildHasher, Hasher};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let part = |salt: u64| {
        let mut h = state.build_hasher();
        h.write_u64(salt);
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default(),
        );
        h.finish()
    };
    let a = part(1);
    let b = part(2);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0x0fff) as u16,
        ((b >> 48) as u16 & 0x3fff) | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

/// A parsed `name`/`value` attribute list of an item for one namespace
/// (`newznab:attr` / `torznab:attr`).
pub(crate) struct NsAttributes<'a> {
    attrs: Vec<(&'a str, &'a str)>,
}

impl<'a> NsAttributes<'a> {
    pub fn new(item: &'a XElement, ns: &'a str) -> Self {
        let attrs = item
            .elements_ns(Some(ns), "attr")
            .filter_map(|e| Some((e.attr("name")?, e.attr("value")?)))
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

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    #[test]
    fn parses_rss_dates() {
        assert_eq!(
            parse_date("Mon, 27 Feb 2012 11:09:39 -0500").unwrap(),
            utc(2012, 2, 27, 16, 9, 39)
        );
        assert_eq!(
            parse_date("Sat, 31 Aug 2024 12:28:40 +0300").unwrap(),
            utc(2024, 8, 31, 9, 28, 40)
        );
        assert_eq!(
            parse_date("Mon, 27 Feb 2012 11:09:39 GMT").unwrap(),
            utc(2012, 2, 27, 11, 9, 39)
        );
        // Unknown zone abbreviations are dropped and the time taken as UTC.
        assert_eq!(
            parse_date("Mon, 27 Feb 2012 11:09:39 EST").unwrap(),
            utc(2012, 2, 27, 11, 9, 39)
        );
        assert_eq!(
            parse_date("2012-02-27 11:09:39").unwrap(),
            utc(2012, 2, 27, 11, 9, 39)
        );
        assert_eq!(
            parse_date("2012-02-27T11:09:39+01:00").unwrap(),
            utc(2012, 2, 27, 10, 9, 39)
        );
        assert!(parse_date("garbage").is_err());
    }

    #[test]
    fn resolves_urls() {
        let base = "http://indexer.local/api?t=tvsearch&apikey=secret";
        assert_eq!(
            parse_url("details/1", base).as_deref(),
            Some("http://indexer.local/details/1")
        );
        assert_eq!(
            parse_url("/getnzb/1.nzb", base).as_deref(),
            Some("http://indexer.local/getnzb/1.nzb")
        );
        assert_eq!(
            parse_url("magnet:?xt=urn:btih:abc&dn=x", base).as_deref(),
            Some("magnet:?xt=urn:btih:abc&dn=x")
        );
        assert_eq!(parse_url("  ", base), None);
    }

    #[test]
    fn redacts_api_keys() {
        assert_eq!(
            redact_url("http://x/api?t=caps&apikey=secret&o=1"),
            "http://x/api?t=caps&apikey=(removed)&o=1"
        );
        assert_eq!(
            redact_url("<link>http://x/get?id=1&amp;apikey=secret&amp;x=1</link>"),
            "<link>http://x/get?id=1&amp;apikey=(removed)&amp;x=1</link>"
        );
    }

    #[test]
    fn guids_are_unique() {
        assert_ne!(new_guid(), new_guid());
        assert_eq!(new_guid().len(), 36);
    }
}
