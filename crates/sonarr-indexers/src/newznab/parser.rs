//! Newznab RSS response parsing, ported from upstream `NewznabRssParser.cs`
//! (on top of `RssParser.cs`, see [`crate::common::rss`]).

use chrono::{DateTime, Utc};

use crate::common::rss::{
    get_guid, get_pub_date, get_title, load_xml_document, parse_items, parse_url, post_process,
    pre_process, preferred_enclosure, trim_end_str, ItemError, ItemResult, NsAttributes,
    NEWZNAB_NS, NZB_ENCLOSURE_MIME_TYPE, TORRENT_ENCLOSURE_MIME_TYPES, USENET_ENCLOSURE_MIME_TYPES,
};
use crate::common::xml::{XmlDocument, XmlElement};
use crate::common::{parse_date, IndexerResponse};
use crate::{IndexerError, IndexerFlags, ReleaseInfo};

/// Upstream `NewznabRssParser.CheckError`: maps an `<error>` element to an
/// error. Codes 100-199 are API key problems.
pub(crate) fn check_error(
    doc: &XmlDocument,
    response: &IndexerResponse,
) -> Result<(), IndexerError> {
    let Some(error) = doc.descendants_named("error").into_iter().next() else {
        return Ok(());
    };

    let code: i32 = error
        .attribute("code")
        .and_then(|c| c.trim().parse().ok())
        .unwrap_or(0);
    let message = error.attribute("description").unwrap_or_default();

    if (100..=199).contains(&code) {
        return Err(IndexerError::Auth(message.to_string()));
    }

    if !response.request_url().contains("apikey=")
        && (message == "Missing parameter" || message.contains("apikey"))
    {
        return Err(IndexerError::Auth("Indexer requires an API key".into()));
    }

    if message == "Request limit reached" {
        return Err(IndexerError::RequestLimitReached { retry_after: None });
    }

    Err(IndexerError::Other(message.to_string()))
}

/// Upstream `NewznabRssParser.PreProcess`: the generic status / HTML checks
/// only apply to HTTP errors without an XML body.
pub(crate) fn pre_process_unless_xml(response: &IndexerResponse) -> Result<(), IndexerError> {
    let xml = response
        .content_type
        .as_deref()
        .is_some_and(|c| c.contains("xml"));
    if response.has_http_error() && !xml {
        pre_process(response)?;
    }
    Ok(())
}

/// Parses a Newznab feed or search response into releases.
pub fn parse_newznab_response(
    response: &IndexerResponse,
) -> Result<Vec<ReleaseInfo>, IndexerError> {
    pre_process_unless_xml(response)?;

    let doc = load_xml_document(response)?;
    check_error(&doc, response)?;

    let items = doc.rss_items();
    let releases = parse_items(&items, response, |item| process_item(item, response))?;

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

fn process_item(item: &XmlElement, response: &IndexerResponse) -> ItemResult<ReleaseInfo> {
    let attrs = NsAttributes::new(item, NEWZNAB_NS);
    let comments = item.try_get_value("comments", "");
    let base = response.request_url();

    let mut release = ReleaseInfo {
        guid: get_guid(item),
        title: get_title(item),
        publish_date: get_publish_date(item, &attrs)?,
        download_url: preferred_enclosure(item, USENET_ENCLOSURE_MIME_TYPES)
            .and_then(|e| parse_url(base, e.url))
            .unwrap_or_default(),
        info_url: parse_url(base, Some(trim_end_str(&comments, "#comments").to_string())),
        comment_url: parse_url(base, Some(comments.clone())),
        languages: get_languages(item, &attrs),
        ..ReleaseInfo::default()
    };

    release.size = attrs.get_size().unwrap_or_else(|| {
        preferred_enclosure(item, USENET_ENCLOSURE_MIME_TYPES)
            .map(|e| e.length)
            .unwrap_or(0)
    });

    release.tvdb_id = attrs.get_int_or_zero("tvdbid");
    release.tv_rage_id = attrs.get_int_or_zero("rageid");
    release.imdb_id = attrs.get_imdb_id();
    release.indexer_flags = get_flags(&attrs);

    Ok(release)
}

fn get_publish_date(item: &XmlElement, attrs: &NsAttributes<'_>) -> ItemResult<DateTime<Utc>> {
    let usenet_date = attrs.get("usenetdate");
    if !usenet_date.trim().is_empty() {
        return parse_date(usenet_date).map_err(|e| ItemError::Other(e.to_string()));
    }
    get_pub_date(item)
}

/// Upstream `GetLanguages`: `language` attributes (comma separated), or
/// plain `<language>` elements for indexers that do not follow the spec.
/// Names are returned as reported; the caller maps them to languages
/// (upstream keeps only names known to `IsoLanguages.FindByName`).
fn get_languages(item: &XmlElement, attrs: &NsAttributes<'_>) -> Vec<String> {
    let mut values: Vec<String> = attrs
        .get_all("language")
        .into_iter()
        .map(str::to_string)
        .collect();
    if values.is_empty() {
        values = item.elements("language").map(XmlElement::value).collect();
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
