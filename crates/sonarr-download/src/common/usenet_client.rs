//! Upstream `UsenetClientBase.Download` (fetching the `.nzb`, up to
//! `AddFromNzbFile`) and `NzbValidationService`.

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

use super::clean_file_name;
use super::torrent_client::{check_release_status, RetryPolicy};
use crate::{DownloadClientError, RemoteRelease};

/// Upstream `UsenetClientBase.Download` up to `AddFromNzbFile`: returns the
/// `<clean title>.nzb` file name and the validated NZB, using
/// `release.file_content` when core already fetched it and downloading
/// `download_url` (following redirects) otherwise.
pub async fn fetch_nzb(
    http: &reqwest::Client,
    release: &RemoteRelease,
) -> Result<(String, Vec<u8>), DownloadClientError> {
    fetch_nzb_with(http, RetryPolicy::default(), release).await
}

pub(crate) async fn fetch_nzb_with(
    http: &reqwest::Client,
    retry: RetryPolicy,
    release: &RemoteRelease,
) -> Result<(String, Vec<u8>), DownloadClientError> {
    let filename = format!("{}.nzb", clean_file_name(&release.title));

    let content = match &release.file_content {
        Some(content) => content.clone(),
        None => {
            let url = release
                .download_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| {
                    DownloadClientError::Rejected(format!(
                        "Release '{}' has no download url",
                        release.title
                    ))
                })?;
            let response = retry.send("nzb", || http.get(url)).await.map_err(|e| {
                let e = e.without_url();
                tracing::error!(
                    "Downloading nzb for episode '{}' failed: {}",
                    release.title,
                    e
                );
                DownloadClientError::ReleaseDownload(format!(
                    "Downloading nzb failed: {}",
                    e.without_url()
                ))
            })?;
            check_release_status(&response, "nzb", &release.title)?;
            let bytes = response.bytes().await.map_err(|e| {
                DownloadClientError::ReleaseDownload(format!(
                    "Downloading nzb failed: {}",
                    e.without_url()
                ))
            })?;
            tracing::debug!(
                "Downloaded nzb for episode '{}' finished ({} bytes)",
                release.title,
                bytes.len()
            );
            bytes.to_vec()
        }
    };

    validate_nzb(&filename, &content)?;
    tracing::info!("Adding report [{}] to the queue.", release.title);
    Ok((filename, content))
}

/// Upstream `NzbValidationService.Validate`: the document must have an
/// `nzb` root element with at least one `file` child. An nZEDb-style
/// `<error code=".." description=".."/>` root is reported as an indexer
/// error. Failures are [`DownloadClientError::Rejected`] with upstream's
/// `Invalid NZB: ...` messages.
pub fn validate_nzb(filename: &str, content: &[u8]) -> Result<(), DownloadClientError> {
    let invalid = |msg: String| DownloadClientError::Rejected(format!("Invalid NZB: {msg}"));
    let unable = || invalid(format!("Unable to parse [{filename}]"));

    let mut reader = Reader::from_reader(content);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut seen_root = false;

    loop {
        let event = reader.read_event_into(&mut buf).map_err(|_| unable())?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_empty = matches!(event, Event::Empty(_));
                let local = e.local_name();
                let name = local.as_ref().to_string();
                if !seen_root {
                    seen_root = true;
                    if name == "error" {
                        let mut code = None;
                        let mut description = None;
                        for attr in e.attributes().flatten() {
                            let value = attr
                                .normalized_value(XmlVersion::Implicit1_0)
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            match attr.key.local_name().as_ref() {
                                "code" => code = Some(value),
                                "description" => description = Some(value),
                                _ => {}
                            }
                        }
                        if let (Some(code), Some(description)) = (code, description) {
                            return Err(invalid(format!(
                                "Contains indexer error: {code} - {description}"
                            )));
                        }
                    }
                    if name != "nzb" {
                        return Err(invalid(format!(
                            "Unexpected root element. Expected 'nzb' found '{name}' [{filename}]"
                        )));
                    }
                } else if depth == 1 && name == "file" {
                    return Ok(());
                }
                if !is_empty {
                    depth += 1;
                }
                if is_empty && depth == 0 {
                    // Empty root element: no files.
                    break;
                }
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if !seen_root {
        return Err(unable());
    }
    Err(invalid(format!("No files [{filename}]")))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const NZB: &[u8] = br#"<?xml version="1.0"?><!DOCTYPE nzb><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><head/><file subject="x"><segments/></file></nzb>"#;

    #[test]
    fn validates_nzbs() {
        assert!(validate_nzb("a.nzb", NZB).is_ok());
        assert!(validate_nzb(
            "a.nzb",
            b"<?xml version=\"1.0\"?><nzb><file subject=\"x\"/></nzb>"
        )
        .is_ok());
        assert!(validate_nzb("a.nzb", b"<nzb></nzb>").is_err());
        assert!(validate_nzb("a.nzb", b"<nzb/>").is_err());
        assert!(validate_nzb("a.nzb", b"").is_err());
        assert!(validate_nzb("a.nzb", b"<html><file/></html>").is_err());
        assert!(validate_nzb("a.nzb", b"<html></html>").is_err());
        let err = validate_nzb("a.nzb", br#"<error code="100" description="Bad key"/>"#);
        assert!(
            matches!(err, Err(DownloadClientError::Rejected(m)) if m.contains("100 - Bad key"))
        );
        assert!(validate_nzb("a.nzb", b"<nzb><head><file/></head></nzb>").is_err());
    }

    #[tokio::test]
    async fn fetches_and_validates() {
        let server = MockServer::start().await;
        Mock::given(path("/ok"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(NZB))
            .mount(&server)
            .await;
        Mock::given(path("/redirect"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", "/ok"))
            .mount(&server)
            .await;
        Mock::given(path("/gone"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(path("/flaky"))
            .respond_with(ResponseTemplate::new(503))
            .expect(3)
            .mount(&server)
            .await;

        let http = super::super::http_client().unwrap();
        let retry = RetryPolicy {
            delay: Duration::from_millis(1),
            max_retries: 2,
        };
        let release = |p: &str| RemoteRelease {
            title: "Show: S01E01".into(),
            download_url: Some(format!("{}/{p}", server.uri())),
            ..Default::default()
        };

        let (name, data) = fetch_nzb_with(&http, retry, &release("redirect"))
            .await
            .unwrap();
        assert_eq!(name, "Show - S01E01.nzb");
        assert_eq!(data, NZB);

        let err = fetch_nzb_with(&http, retry, &release("gone"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseUnavailable(_)),
            "{err:?}"
        );
        let err = fetch_nzb_with(&http, retry, &release("flaky"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseDownload(_)),
            "{err:?}"
        );

        // Content core fetched through the indexer wins over the url.
        Mock::given(path("/never"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(NZB))
            .expect(0)
            .mount(&server)
            .await;
        let mut fetched = release("never");
        fetched.file_content = Some(NZB.to_vec());
        let (_, data) = fetch_nzb_with(&http, retry, &fetched).await.unwrap();
        assert_eq!(data, NZB);

        let prefetched = RemoteRelease {
            title: "x".into(),
            file_content: Some(b"<nzb/>".to_vec()),
            ..Default::default()
        };
        assert!(matches!(
            fetch_nzb(&http, &prefetched).await,
            Err(DownloadClientError::Rejected(_))
        ));
    }
}
