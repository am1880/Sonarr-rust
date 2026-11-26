//! Ports of upstream `BasicRssParserFixture` (relative URLs, HTML entities)
//! and parser-level checks.

use sonarr_indexers::common::{IndexerRequest, IndexerResponse, RssParser};
use sonarr_indexers::IndexerError;

fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"))
}

fn response(url: &str, content: String) -> IndexerResponse {
    IndexerResponse::ok(IndexerRequest::rss(url), content)
}

#[test]
fn should_handle_relative_url() {
    let xml = fixture("torrent_rss/generic/relative_urls.xml");
    let result = RssParser::new()
        .parse_response(&response(
            "http://my.indexer.com/api?q=My+Favourite+Show",
            xml,
        ))
        .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].comment_url.as_deref(),
        Some("http://my.indexer.com/details/123#comments")
    );
    assert_eq!(
        result[0].download_url,
        "http://my.indexer.com/getnzb/123.nzb&i=782&r=123"
    );
}

#[test]
fn should_decode_html_entities_in_item_title() {
    let xml = fixture("torrent_rss/generic/encoded_title.xml");
    let result = RssParser::new()
        .parse_response(&response("http://my.indexer.com/rss", xml))
        .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].title,
        "Series.&.Title.S02E19.EAC3.5.1.1080p.WEBRip.x265-iVy"
    );
}

#[test]
fn should_reject_html_responses() {
    let mut r = response("http://x/rss", "<html><body>blocked</body></html>".into());
    r.content_type = Some("text/html; charset=utf-8".into());
    let err = RssParser::new().parse_response(&r).unwrap_err();
    assert!(matches!(err, IndexerError::Other(m) if m.contains("html content")));
}

#[test]
fn should_reject_unexpected_status() {
    let mut r = response("http://x/rss", String::new());
    r.status = 204;
    let err = RssParser::new().parse_response(&r).unwrap_err();
    assert!(matches!(err, IndexerError::Other(m) if m.contains("[204]")));
}

#[test]
fn should_fail_on_invalid_xml() {
    let r = response("http://x/rss", "<rss><channel>".into());
    assert!(matches!(
        RssParser::new().parse_response(&r),
        Err(IndexerError::Parse(_))
    ));
}

#[test]
fn should_reject_ezrss_placeholder_feed() {
    let xml = r#"<rss><channel><item><title>No items exist - Try again later</title>
        <pubDate>Mon, 15 Sep 2014 13:39:00 -0500</pubDate></item></channel></rss>"#;
    let err = RssParser::ezrss()
        .parse_response(&response("http://x/rss", xml.into()))
        .unwrap_err();
    assert!(matches!(err, IndexerError::Other(m) if m == "No results were found"));
}

#[test]
fn should_skip_items_with_bad_dates_and_assign_guids() {
    let xml = r#"<rss><channel>
        <item><title>A</title><link>http://x/a</link><pubDate>garbage</pubDate></item>
        <item><title>B</title><link>http://x/b</link><pubDate>Mon, 15 Sep 2014 13:39:00 -0500</pubDate></item>
        <item><title>C</title><link>http://x/c</link><pubDate>Mon, 15 Sep 2014 13:39:00 -0500</pubDate></item>
        </channel></rss>"#;
    let releases = RssParser::new()
        .parse_response(&response("http://x/rss", xml.into()))
        .unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].title, "B");
    assert_ne!(releases[0].guid, releases[1].guid);
    assert!(!releases[0].guid.is_empty());
}
