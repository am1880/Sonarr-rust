//! Helpers shared by the Newznab/Torznab integration tests.
#![allow(dead_code)]

use wiremock::matchers::{method, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub fn fixture(path: &str) -> String {
    let full = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("reading {full}: {e}"))
}

/// Caps that parse to `NewznabCapabilities::default()`.
pub const DEFAULT_CAPS: &str = "<caps></caps>";

pub fn xml(body: impl Into<String>) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("Content-Type", "application/rss+xml")
        .set_body_string(body.into())
}

/// Serves `caps` for `t=caps`.
pub async fn mount_caps(server: &MockServer, caps: &str) {
    Mock::given(method("GET"))
        .and(query_param("t", "caps"))
        .respond_with(xml(caps))
        .mount(server)
        .await;
}

/// Serves `feed` for `t=<t>` requests.
pub async fn mount_feed(server: &MockServer, t: &str, feed: &str) {
    Mock::given(method("GET"))
        .and(query_param("t", t))
        .respond_with(xml(feed))
        .mount(server)
        .await;
}

/// Requests received for `t=<t>`.
pub async fn requests_for(server: &MockServer, t: &str) -> Vec<wiremock::Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.url.query_pairs().any(|(k, v)| k == "t" && v == t))
        .collect()
}
