//! Torznab RSS response parsing, ported from upstream `TorznabRssParser.cs`
//! (on top of `TorrentRssParser.cs` and `RssParser.cs`).

use crate::newznab::post_process;
use crate::newznab::rss::{
    base_pre_process, get_enclosures, get_guid, get_items, get_preferred_enclosure, get_pub_date,
    get_title, is_well_formed_absolute_uri, item_title, load_xml_document, parse_url, redact_url,
    trim_end_str, IndexerResponse, ItemError, NsAttributes, TORRENT_ENCLOSURE_MIME_TYPE,
    TORRENT_ENCLOSURE_MIME_TYPES, USENET_ENCLOSURE_MIME_TYPES,
};
use crate::newznab::xml::{XDocument, XElement, TORZNAB_NS};
use crate::{IndexerError, IndexerFlags, ReleaseInfo};

/// Upstream `TorznabRssParser.PreProcess` error handling.
fn check_error(doc: &XDocument, response: &IndexerResponse) -> Result<(), IndexerError> {
    let Some(error) = doc.descendants("error").into_iter().next() else {
        return Ok(());
    };

    let code: i32 = error
        .attr("code")
        .and_then(|c| c.trim().parse().ok())
        .unwrap_or(0);
    let message = error.attr("description").unwrap_or_default();

    if (100..=199).contains(&code) {
        return Err(IndexerError::Auth("Invalid API key".into()));
    }

    if !response.request_url.contains("apikey=") && message == "Missing parameter" {
        return Err(IndexerError::Auth("Indexer requires an API key".into()));
    }

    if message == "Request limit reached" {
        return Err(IndexerError::RequestLimitReached { retry_after: None });
    }

    Err(IndexerError::Other(format!(
        "Torznab error detected: {message}"
    )))
}

/// Parses a Torznab feed or search response into releases.
pub fn parse_torznab_response(
    response: &IndexerResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    if response.has_http_error()
        && !response
            .content_type
            .as_deref()
            .is_some_and(|c| c.contains("xml"))
    {
        base_pre_process(response)?;
    }

    let doc = load_xml_document(response)?;
    check_error(&doc, response)?;

    let items = get_items(&doc);
    let mut releases = Vec::with_capacity(items.len());

    for item in &items {
        match process_item(item, response) {
            Ok(release) => releases.push(release),
            Err(ItemError::Unsupported(message)) => return Err(IndexerError::Parse(message)),
            Err(ItemError::Item(message)) => tracing::error!(
                "An error occurred while processing feed item '{}' from {}: {}",
                item_title(item),
                redact_url(&response.request_url),
                message
            ),
        }
    }

    if !post_process(
        &items,
        response,
        TORRENT_ENCLOSURE_MIME_TYPE,
        TORRENT_ENCLOSURE_MIME_TYPES,
        USENET_ENCLOSURE_MIME_TYPES,
        "Newznab",
    ) {
        return Ok(Vec::new());
    }

    Ok(releases)
}

fn non_empty(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn parse_int(value: &str, name: &str) -> Result<i32, ItemError> {
    value
        .trim()
        .parse()
        .map_err(|_| ItemError::Item(format!("Invalid {name} value '{value}'")))
}

fn process_item(item: &XElement, response: &IndexerResponse) -> Result<ReleaseInfo, ItemError> {
    let attrs = NsAttributes::new(item, TORZNAB_NS);
    let comments = item.try_get_value("comments", "");

    let mut release = ReleaseInfo {
        guid: get_guid(item),
        title: get_title(item),
        publish_date: get_pub_date(item)?,
        download_url: get_download_url(item, response).unwrap_or_default(),
        info_url: parse_url(trim_end_str(&comments, "#comments"), &response.request_url),
        comment_url: parse_url(&comments, &response.request_url),
        languages: get_languages(item, &attrs),
        ..ReleaseInfo::default()
    };

    release.size = attrs.get_size().unwrap_or_else(|| {
        get_preferred_enclosure(item, TORRENT_ENCLOSURE_MIME_TYPES)
            .map(|e| e.length)
            .unwrap_or(0)
    });

    // TorrentRssParser.ProcessItem
    release.info_hash = non_empty(attrs.get("infohash"));
    release.magnet_url = non_empty(attrs.get("magneturl"));
    release.seeders = get_seeders(&attrs)?;
    release.peers = get_peers(&attrs)?;

    // TorznabRssParser.ProcessItem
    release.tvdb_id = attrs.get_int_or_zero("tvdbid");
    release.tv_rage_id = attrs.get_int_or_zero("rageid");
    release.imdb_id = attrs.get_imdb_id();
    release.indexer_flags = get_flags(&attrs);

    tracing::trace!("Parsed: {}", release.title);

    Ok(release)
}

/// Upstream `TorznabRssParser.GetDownloadUrl`: the preferred (torrent)
/// enclosure, falling back to the first enclosure when that is not a well
/// formed absolute URL.
fn get_download_url(item: &XElement, response: &IndexerResponse) -> Option<String> {
    let url = get_preferred_enclosure(item, TORRENT_ENCLOSURE_MIME_TYPES)
        .and_then(|e| e.url)
        .and_then(|u| parse_url(&u, &response.request_url));

    match url {
        Some(u) if is_well_formed_absolute_uri(&u) => Some(u),
        _ => get_enclosures(item)
            .into_iter()
            .next()
            .and_then(|e| e.url)
            .and_then(|u| parse_url(&u, &response.request_url)),
    }
}

/// Upstream `GetLanguages`: `language` attributes or `<language>` elements.
/// Names are returned as reported; the caller maps them to languages.
fn get_languages(item: &XElement, attrs: &NsAttributes<'_>) -> Vec<String> {
    let mut values: Vec<String> = attrs
        .get_all("language")
        .into_iter()
        .map(str::to_string)
        .collect();
    if values.is_empty() {
        values = item.elements("language").map(XElement::value).collect();
    }
    values
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .collect()
}

fn get_seeders(attrs: &NsAttributes<'_>) -> Result<Option<i32>, ItemError> {
    let seeders = attrs.get("seeders");
    if seeders.trim().is_empty() {
        return Ok(None);
    }
    parse_int(seeders, "seeders").map(Some)
}

fn get_peers(attrs: &NsAttributes<'_>) -> Result<Option<i32>, ItemError> {
    let peers = attrs.get("peers");
    if !peers.trim().is_empty() {
        return parse_int(peers, "peers").map(Some);
    }

    let seeders = attrs.get("seeders");
    let leechers = attrs.get("leechers");
    if !seeders.trim().is_empty() && !leechers.trim().is_empty() {
        let total = parse_int(seeders, "seeders")?.saturating_add(parse_int(leechers, "leechers")?);
        return Ok(Some(total));
    }

    Ok(None)
}

fn float_attr(attrs: &NsAttributes<'_>, key: &str, default: f32) -> f32 {
    let value = attrs.get(key);
    if value.is_empty() {
        return default;
    }
    value.trim().parse().unwrap_or(default)
}

/// Upstream `TorznabRssParser.GetFlags`.
fn get_flags(attrs: &NsAttributes<'_>) -> IndexerFlags {
    let mut flags = IndexerFlags::NONE;

    let download_factor = float_attr(attrs, "downloadvolumefactor", 1.0);
    let upload_factor = float_attr(attrs, "uploadvolumefactor", 1.0);

    if download_factor == 0.5 {
        flags |= IndexerFlags::HALFLEECH;
    }
    if download_factor == 0.75 {
        flags |= IndexerFlags::FREELEECH25;
    }
    if download_factor == 0.25 {
        flags |= IndexerFlags::FREELEECH75;
    }
    if download_factor == 0.0 {
        flags |= IndexerFlags::FREELEECH;
    }
    if upload_factor == 2.0 {
        flags |= IndexerFlags::DOUBLE_UPLOAD;
    }

    let tags = attrs.get_all("tag");
    if tags.iter().any(|t| t.eq_ignore_ascii_case("internal")) {
        flags |= IndexerFlags::INTERNAL;
    }
    if tags.iter().any(|t| t.eq_ignore_ascii_case("scene")) {
        flags |= IndexerFlags::SCENE;
    }

    flags
}
