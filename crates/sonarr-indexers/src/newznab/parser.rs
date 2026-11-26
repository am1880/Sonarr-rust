//! Newznab RSS response parsing, ported from upstream `NewznabRssParser.cs`
//! (on top of `RssParser.cs`).

use chrono::{DateTime, Utc};

use super::rss::{
    get_enclosures, get_guid, get_items, get_preferred_enclosure, get_pub_date, get_title,
    item_title, load_xml_document, parse_date, parse_url, redact_url, trim_end_str,
    IndexerResponse, ItemError, NsAttributes, NZB_ENCLOSURE_MIME_TYPE,
    TORRENT_ENCLOSURE_MIME_TYPES, USENET_ENCLOSURE_MIME_TYPES,
};
use super::xml::{XDocument, XElement, NEWZNAB_NS};
use crate::{IndexerError, IndexerFlags, ReleaseInfo};

/// Upstream `NewznabRssParser.CheckError`: maps an `<error>` element to an
/// error. Codes 100-199 are API key problems.
pub(crate) fn check_error(doc: &XDocument, response: &IndexerResponse) -> Result<(), IndexerError> {
    let Some(error) = doc.descendants("error").into_iter().next() else {
        return Ok(());
    };

    let code: i32 = error
        .attr("code")
        .and_then(|c| c.trim().parse().ok())
        .unwrap_or(0);
    let message = error.attr("description").unwrap_or_default();

    if (100..=199).contains(&code) {
        return Err(IndexerError::Auth(message.to_string()));
    }

    if !response.request_url.contains("apikey=")
        && (message == "Missing parameter" || message.contains("apikey"))
    {
        return Err(IndexerError::Auth("Indexer requires an API key".into()));
    }

    if message == "Request limit reached" {
        return Err(IndexerError::RequestLimitReached { retry_after: None });
    }

    Err(IndexerError::Other(message.to_string()))
}

/// Parses a Newznab feed or search response into releases.
pub fn parse_newznab_response(
    response: &IndexerResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    // Upstream only applies the generic status/html checks to HTTP errors
    // without an XML body; such responses never reach the parser here
    // (they are mapped to errors when fetched), but keep the check for
    // callers parsing responses themselves.
    if response.has_http_error()
        && !response
            .content_type
            .as_deref()
            .is_some_and(|c| c.contains("xml"))
    {
        super::rss::base_pre_process(response)?;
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
        NZB_ENCLOSURE_MIME_TYPE,
        USENET_ENCLOSURE_MIME_TYPES,
        TORRENT_ENCLOSURE_MIME_TYPES,
        "Torznab",
    ) {
        return Ok(Vec::new());
    }

    Ok(releases)
}

/// Upstream `PostProcess` of both parsers: when no enclosure has a preferred
/// type, warn, and reject the page entirely if it has the other protocol's
/// enclosures.
pub(crate) fn post_process(
    items: &[&XElement],
    response: &IndexerResponse,
    expected: &str,
    preferred: &[&str],
    other_protocol: &[&str],
    other_indexer: &str,
) -> bool {
    let mut types: Vec<String> = Vec::new();
    for item in items {
        for enclosure in get_enclosures(item) {
            if let Some(t) = enclosure.r#type {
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

    let url = redact_url(&response.request_url);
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

fn process_item(item: &XElement, response: &IndexerResponse) -> Result<ReleaseInfo, ItemError> {
    let attrs = NsAttributes::new(item, NEWZNAB_NS);
    let comments = item.try_get_value("comments", "");

    let mut release = ReleaseInfo {
        guid: get_guid(item),
        title: get_title(item),
        publish_date: get_publish_date(item, &attrs)?,
        download_url: get_preferred_enclosure(item, USENET_ENCLOSURE_MIME_TYPES)
            .and_then(|e| e.url)
            .and_then(|u| parse_url(&u, &response.request_url))
            .unwrap_or_default(),
        info_url: parse_url(trim_end_str(&comments, "#comments"), &response.request_url),
        comment_url: parse_url(&comments, &response.request_url),
        languages: get_languages(item, &attrs),
        ..ReleaseInfo::default()
    };

    release.size = attrs.get_size().unwrap_or_else(|| enclosure_length(item));

    release.tvdb_id = attrs.get_int_or_zero("tvdbid");
    release.tv_rage_id = attrs.get_int_or_zero("rageid");
    release.imdb_id = attrs.get_imdb_id();
    release.indexer_flags = get_flags(&attrs);

    tracing::trace!("Parsed: {}", release.title);

    Ok(release)
}

fn enclosure_length(item: &XElement) -> i64 {
    get_preferred_enclosure(item, USENET_ENCLOSURE_MIME_TYPES)
        .map(|e| e.length)
        .unwrap_or(0)
}

fn get_publish_date(item: &XElement, attrs: &NsAttributes<'_>) -> Result<DateTime<Utc>, ItemError> {
    let usenet_date = attrs.get("usenetdate");
    if !usenet_date.trim().is_empty() {
        return parse_date(usenet_date).map_err(ItemError::Item);
    }
    get_pub_date(item)
}

/// Upstream `GetLanguages`: `language` attributes (comma separated), or
/// plain `<language>` elements for indexers that do not follow the spec.
/// Names are returned as reported; the caller maps them to languages
/// (upstream keeps only names known to `IsoLanguages.FindByName`).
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
        .iter()
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}

/// Upstream `NewznabRssParser.GetFlags`.
fn get_flags(attrs: &NsAttributes<'_>) -> IndexerFlags {
    let mut flags = IndexerFlags::NONE;
    if attrs.get("prematch") == "1" || attrs.get("haspretime") == "1" {
        flags |= IndexerFlags::SCENE;
    }
    if attrs.get("nuked") == "1" {
        flags |= IndexerFlags::NUKED;
    }
    if !attrs.get("subs").trim().is_empty() {
        flags |= IndexerFlags::SUBTITLES;
    }
    flags
}
