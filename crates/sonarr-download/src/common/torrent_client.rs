//! Upstream `TorrentClientBase.Download`: choosing between the magnet link
//! and the `.torrent` file, fetching the file without following redirects
//! (so a redirect to a magnet link is detected), the info-hash computation
//! and the blocklisted-hash check. The client-specific half is the
//! [`TorrentAdder`] trait.
//!
//! Left to core: upstream's `EnsureTorrentDoesNotContainRejectedFiles`
//! (reject torrents containing dangerous / executable / user-rejected file
//! extensions, per indexer settings, and blocklist them). Core can run it
//! before calling `download` by fetching the file itself, checking
//! [`file_names_from_torrent_file`](super::torrent::file_names_from_torrent_file)
//! and passing the bytes in [`RemoteRelease::file_content`].

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{header, StatusCode};

use super::clean_file_name;
use super::torrent::{info_hash_from_magnet, info_hash_from_torrent_file};
use crate::ports::{ClientPorts, TorrentBlocklist};
use crate::{DownloadClientError, RemoteRelease};

/// Maximum number of redirects followed when fetching a `.torrent`.
const MAX_REDIRECTS: usize = 10;

/// The client-specific half of upstream `TorrentClientBase`.
///
/// Both methods return the download id the client reports (normally the
/// upper-case info hash), or `None` when the client cannot tell. An adder
/// that cannot take a magnet link returns
/// [`DownloadClientError::NotSupported`]; the base then falls back to the
/// `.torrent` file when there is one.
#[async_trait]
pub trait TorrentAdder: Send + Sync {
    /// Upstream `PreferTorrentFile`.
    fn prefer_torrent_file(&self) -> bool {
        false
    }

    /// Adds a magnet link; `hash` is the upper-case hex info hash parsed
    /// from it.
    async fn add_from_magnet_link(
        &self,
        release: &RemoteRelease,
        hash: &str,
        magnet_link: &str,
    ) -> Result<Option<String>, DownloadClientError>;

    /// Adds a `.torrent` file; `hash` is the upper-case hex info hash of its
    /// `info` dictionary and `filename` is `<clean title>.torrent`.
    async fn add_from_torrent_file(
        &self,
        release: &RemoteRelease,
        hash: &str,
        filename: &str,
        file_content: &[u8],
    ) -> Result<Option<String>, DownloadClientError>;
}

/// The shared state of upstream `TorrentClientBase`: the HTTP client used to
/// fetch `.torrent` files and the blocklist port.
#[derive(Clone)]
pub struct TorrentClientBase {
    implementation: &'static str,
    fetch_http: reqwest::Client,
    blocklist: Option<Arc<dyn TorrentBlocklist>>,
    retry: RetryPolicy,
}

impl TorrentClientBase {
    /// `implementation` names the client in log messages.
    pub fn new(
        implementation: &'static str,
        ports: &ClientPorts,
    ) -> Result<Self, DownloadClientError> {
        Ok(Self {
            implementation,
            fetch_http: super::release_fetch_client()?,
            blocklist: ports.blocklist.clone(),
            retry: RetryPolicy::default(),
        })
    }

    /// Overrides the delay before retrying a fetch that failed with a
    /// server error (default 3s, doubling).
    pub fn set_retry_delay(&mut self, delay: Duration) {
        self.retry.delay = delay;
    }

    /// Upstream `TorrentClientBase.Download`.
    ///
    /// Deviation: with `PreferTorrentFile`, upstream rethrows a failed
    /// `.torrent` fetch when there *is* a magnet link and silently returns
    /// `null` when there is none (an inverted condition); this falls back to
    /// the magnet link when there is one and returns the error otherwise.
    pub async fn download<A: TorrentAdder + ?Sized>(
        &self,
        adder: &A,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError> {
        let download_url = non_blank(release.download_url.as_deref());
        let mut magnet_url = None;
        let mut torrent_url = None;
        match download_url {
            Some(url) if url.starts_with("magnet:") => magnet_url = Some(url),
            other => torrent_url = other,
        }
        if let Some(magnet) = non_blank(release.magnet_url.as_deref()) {
            magnet_url = Some(magnet);
        }
        // A torrent file core already fetched counts as a torrent source.
        let has_torrent = torrent_url.is_some() || release.file_content.is_some();

        if adder.prefer_torrent_file() {
            if has_torrent {
                match self
                    .download_from_web_url(adder, release, torrent_url)
                    .await
                {
                    Ok(id) => return Ok(id),
                    Err(e @ DownloadClientError::ReleaseBlocked(_)) => return Err(e),
                    Err(e) if magnet_url.is_none() => return Err(e),
                    Err(e) => tracing::debug!("Torrent download failed, trying magnet. ({e})"),
                }
            }
            if let Some(magnet) = magnet_url {
                return self
                    .download_from_magnet_url(adder, release, magnet)
                    .await
                    .map_err(magnet_not_supported);
            }
        } else {
            if let Some(magnet) = magnet_url {
                match self.download_from_magnet_url(adder, release, magnet).await {
                    Ok(id) => return Ok(id),
                    Err(DownloadClientError::NotSupported(msg)) if has_torrent => {
                        tracing::debug!(
                            "Magnet not supported by download client, trying torrent. ({msg})"
                        );
                    }
                    Err(e) => return Err(magnet_not_supported(e)),
                }
            }
            if has_torrent {
                return self
                    .download_from_web_url(adder, release, torrent_url)
                    .await;
            }
        }

        Err(DownloadClientError::Rejected(format!(
            "Release '{}' has no download url or magnet link",
            release.title
        )))
    }

    async fn download_from_web_url<A: TorrentAdder + ?Sized>(
        &self,
        adder: &A,
        release: &RemoteRelease,
        torrent_url: Option<&str>,
    ) -> Result<Option<String>, DownloadClientError> {
        let torrent_file = match (&release.file_content, torrent_url) {
            (Some(content), _) => content.clone(),
            (None, Some(url)) => match self.fetch_torrent(release, url).await? {
                Fetched::File(bytes) => bytes,
                Fetched::Magnet(magnet) => {
                    return self
                        .download_from_magnet_url(adder, release, &magnet)
                        .await
                        .map_err(magnet_not_supported);
                }
            },
            (None, None) => {
                return Err(DownloadClientError::Rejected(format!(
                    "Release '{}' has no download url",
                    release.title
                )))
            }
        };

        let filename = format!("{}.torrent", clean_file_name(&release.title));
        let hash = info_hash_from_torrent_file(&torrent_file)?;

        self.ensure_release_is_not_blocklisted(release, &hash)
            .await?;

        let actual_hash = adder
            .add_from_torrent_file(release, &hash, &filename, &torrent_file)
            .await?;
        self.log_hash_mismatch(release, &hash, actual_hash.as_deref());
        Ok(actual_hash)
    }

    async fn download_from_magnet_url<A: TorrentAdder + ?Sized>(
        &self,
        adder: &A,
        release: &RemoteRelease,
        magnet_url: &str,
    ) -> Result<Option<String>, DownloadClientError> {
        let hash = info_hash_from_magnet(magnet_url).map_err(|e| {
            DownloadClientError::ReleaseDownload(format!(
                "Failed to parse magnetlink for episode '{}': '{magnet_url}' ({e})",
                release.title
            ))
        })?;

        self.ensure_release_is_not_blocklisted(release, &hash)
            .await?;

        let actual_hash = adder
            .add_from_magnet_link(release, &hash, magnet_url)
            .await?;
        self.log_hash_mismatch(release, &hash, actual_hash.as_deref());
        Ok(actual_hash)
    }

    fn log_hash_mismatch(&self, release: &RemoteRelease, expected: &str, actual: Option<&str>) {
        if let Some(actual) = actual.filter(|a| !a.trim().is_empty()) {
            if actual != expected {
                tracing::debug!(
                    "{} did not return the expected InfoHash for '{}', Sonarr could potentially lose track of the download in progress.",
                    self.implementation,
                    release.title
                );
            }
        }
    }

    /// Upstream `EnsureReleaseIsNotBlocklisted`.
    async fn ensure_release_is_not_blocklisted(
        &self,
        release: &RemoteRelease,
        hash: &str,
    ) -> Result<(), DownloadClientError> {
        if non_blank(release.info_hash.as_deref()).is_some()
            || !release.reject_blocklisted_torrent_hash
        {
            return Ok(());
        }
        let (Some(blocklist), Some(series)) = (&self.blocklist, &release.series) else {
            return Ok(());
        };
        if blocklist.is_blocklisted_torrent_hash(series.id, hash).await {
            return Err(DownloadClientError::ReleaseBlocked(
                "Release previously added to blocklist".to_string(),
            ));
        }
        Ok(())
    }

    async fn fetch_torrent(
        &self,
        release: &RemoteRelease,
        url: &str,
    ) -> Result<Fetched, DownloadClientError> {
        let mut current = url::Url::parse(url).map_err(|e| {
            DownloadClientError::ReleaseDownload(format!(
                "Downloading torrent failed: invalid url ({e})"
            ))
        })?;

        for _ in 0..=MAX_REDIRECTS {
            let response = self
                .retry
                .send(self.implementation, || {
                    self.fetch_http
                        .get(current.clone())
                        .header(header::ACCEPT, "application/x-bittorrent")
                })
                .await
                .map_err(|e| {
                    let e = e.without_url();
                    tracing::error!(
                        "Downloading torrent file for episode '{}' failed: {}",
                        release.title,
                        e
                    );
                    DownloadClientError::ReleaseDownload(format!(
                        "Downloading torrent failed: {}",
                        e.without_url()
                    ))
                })?;

            let status = response.status();
            if is_redirect(status) {
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        DownloadClientError::ReleaseDownload(
                            "Downloading torrent failed: Remote website tried to redirect without providing a location."
                                .to_string(),
                        )
                    })?;
                tracing::trace!("Torrent request is being redirected");
                if location.starts_with("magnet:") {
                    return Ok(Fetched::Magnet(location));
                }
                current = current.join(&location).map_err(|e| {
                    DownloadClientError::ReleaseDownload(format!(
                        "Downloading torrent failed: invalid redirect location ({e})"
                    ))
                })?;
                continue;
            }

            check_release_status(&response, "torrent", &release.title)?;

            let bytes = response.bytes().await.map_err(|e| {
                DownloadClientError::ReleaseDownload(format!(
                    "Downloading torrent failed: {}",
                    e.without_url()
                ))
            })?;
            tracing::debug!(
                "Downloading torrent for episode '{}' finished ({} bytes)",
                release.title,
                bytes.len()
            );
            return Ok(Fetched::File(bytes.to_vec()));
        }

        Err(DownloadClientError::ReleaseDownload(
            "Downloading torrent failed: too many redirects".to_string(),
        ))
    }
}

impl std::fmt::Debug for TorrentClientBase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorrentClientBase")
            .field("implementation", &self.implementation)
            .field("blocklist", &self.blocklist.is_some())
            .finish()
    }
}

enum Fetched {
    File(Vec<u8>),
    Magnet(String),
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn is_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

/// Maps a magnet add that the client cannot handle to upstream's
/// `ReleaseDownloadException("Magnet not supported by download client.")`.
fn magnet_not_supported(e: DownloadClientError) -> DownloadClientError {
    match e {
        DownloadClientError::NotSupported(msg) => DownloadClientError::ReleaseDownload(format!(
            "Magnet not supported by download client. ({msg})"
        )),
        other => other,
    }
}

/// Upstream's `HttpException` handling when fetching a release file:
/// 404/410 → [`DownloadClientError::ReleaseUnavailable`], 429 →
/// [`DownloadClientError::ReleaseRateLimited`], any other error status →
/// [`DownloadClientError::ReleaseDownload`].
pub(crate) fn check_release_status(
    response: &reqwest::Response,
    what: &str,
    title: &str,
) -> Result<(), DownloadClientError> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
        tracing::error!(
            "Downloading {what} file for episode '{title}' failed since it no longer exists"
        );
        return Err(DownloadClientError::ReleaseUnavailable(format!(
            "Downloading {what} failed: release no longer exists (HTTP {})",
            status.as_u16()
        )));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        tracing::error!("API Grab Limit reached for '{title}'");
        return Err(DownloadClientError::ReleaseRateLimited {
            message: format!("Downloading {what} failed: API grab limit reached (HTTP 429)"),
            retry_after: retry_after(response.headers()),
        });
    }
    tracing::error!(
        "Downloading {what} for episode '{title}' failed (HTTP {})",
        status.as_u16()
    );
    Err(DownloadClientError::ReleaseDownload(format!(
        "Downloading {what} failed (HTTP {})",
        status.as_u16()
    )))
}

/// Parses a `Retry-After` header (delay in seconds or an HTTP date).
fn retry_after(headers: &header::HeaderMap) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    (date.with_timezone(&chrono::Utc) - chrono::Utc::now())
        .to_std()
        .ok()
}

/// Upstream `DownloadClientBase.RetryStrategy`: requests that fail with a
/// server error (5xx) or 408 are retried twice, waiting 3s then 6s (with
/// jitter upstream).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RetryPolicy {
    pub delay: Duration,
    pub max_retries: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            delay: Duration::from_secs(3),
            max_retries: 2,
        }
    }
}

impl RetryPolicy {
    pub(crate) async fn send(
        &self,
        name: &str,
        build: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let mut attempt = 0;
        loop {
            let result = build().send().await;
            let retryable = matches!(&result, Ok(r) if r.status().is_server_error() || r.status() == StatusCode::REQUEST_TIMEOUT);
            if !retryable || attempt >= self.max_retries {
                return result;
            }
            let delay = self.delay * 2u32.pow(attempt);
            if let Ok(r) = &result {
                tracing::info!(
                    "Request for {name} failed with status {}. Retrying in {}s.",
                    r.status().as_u16(),
                    delay.as_secs_f64()
                );
            }
            tokio::time::sleep(delay).await;
            attempt += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::ReleaseSeriesInfo;

    const MAGNET: &str =
        "magnet:?xt=urn:btih:c9e15763f722f23e98a29decdfae341b98d53056&tr=udp%3A%2F%2Ft";
    const MAGNET_HASH: &str = "C9E15763F722F23E98A29DECDFAE341B98D53056";

    fn torrent() -> (Vec<u8>, String) {
        let data = b"d8:announce3:foo4:infod4:name1:aee".to_vec();
        let hash = info_hash_from_torrent_file(&data).unwrap();
        (data, hash)
    }

    #[derive(Default)]
    struct Recorder {
        prefer_file: bool,
        magnet_unsupported: bool,
        calls: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl TorrentAdder for Recorder {
        fn prefer_torrent_file(&self) -> bool {
            self.prefer_file
        }

        async fn add_from_magnet_link(
            &self,
            _release: &RemoteRelease,
            hash: &str,
            _magnet_link: &str,
        ) -> Result<Option<String>, DownloadClientError> {
            if self.magnet_unsupported {
                return Err(DownloadClientError::NotSupported("no dht".into()));
            }
            self.calls.lock().unwrap().push(format!("magnet:{hash}"));
            Ok(Some(hash.to_string()))
        }

        async fn add_from_torrent_file(
            &self,
            _release: &RemoteRelease,
            hash: &str,
            filename: &str,
            _file_content: &[u8],
        ) -> Result<Option<String>, DownloadClientError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("file:{hash}:{filename}"));
            Ok(Some(hash.to_string()))
        }
    }

    fn base() -> TorrentClientBase {
        let mut base = TorrentClientBase::new("Test", &ClientPorts::default()).unwrap();
        base.set_retry_delay(Duration::from_millis(1));
        base
    }

    fn release(download_url: Option<String>, magnet: Option<&str>) -> RemoteRelease {
        RemoteRelease {
            title: "Show: S01E01".into(),
            download_url,
            magnet_url: magnet.map(str::to_string),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn prefers_magnet_unless_client_prefers_file() {
        let server = MockServer::start().await;
        let (data, hash) = torrent();
        Mock::given(path("/t"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(data))
            .mount(&server)
            .await;
        let url = Some(format!("{}/t", server.uri()));

        let adder = Recorder::default();
        let id = base()
            .download(&adder, &release(url.clone(), Some(MAGNET)))
            .await
            .unwrap();
        assert_eq!(id.as_deref(), Some(MAGNET_HASH));

        let adder = Recorder {
            prefer_file: true,
            ..Default::default()
        };
        let id = base()
            .download(&adder, &release(url, Some(MAGNET)))
            .await
            .unwrap();
        assert_eq!(id, Some(hash.clone()));
        assert_eq!(
            adder.calls.lock().unwrap().as_slice(),
            [format!("file:{hash}:Show - S01E01.torrent")]
        );
    }

    #[tokio::test]
    async fn falls_back_to_file_when_magnet_not_supported() {
        let server = MockServer::start().await;
        let (data, hash) = torrent();
        Mock::given(path("/t"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(data))
            .mount(&server)
            .await;

        let adder = Recorder {
            magnet_unsupported: true,
            ..Default::default()
        };
        let id = base()
            .download(
                &adder,
                &release(Some(format!("{}/t", server.uri())), Some(MAGNET)),
            )
            .await
            .unwrap();
        assert_eq!(id, Some(hash));

        let err = base()
            .download(&adder, &release(None, Some(MAGNET)))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, DownloadClientError::ReleaseDownload(m) if m.contains("Magnet not supported")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn follows_redirects_including_to_magnet() {
        let server = MockServer::start().await;
        let (data, hash) = torrent();
        Mock::given(path("/a"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", "/b"))
            .mount(&server)
            .await;
        Mock::given(path("/b"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(data))
            .mount(&server)
            .await;
        Mock::given(path("/m"))
            .respond_with(ResponseTemplate::new(301).insert_header("Location", MAGNET))
            .mount(&server)
            .await;

        let adder = Recorder::default();
        let id = base()
            .download(&adder, &release(Some(format!("{}/a", server.uri())), None))
            .await
            .unwrap();
        assert_eq!(id, Some(hash));
        let id = base()
            .download(&adder, &release(Some(format!("{}/m", server.uri())), None))
            .await
            .unwrap();
        assert_eq!(id.as_deref(), Some(MAGNET_HASH));
    }

    #[tokio::test]
    async fn maps_fetch_errors() {
        let server = MockServer::start().await;
        Mock::given(path("/gone"))
            .respond_with(ResponseTemplate::new(410))
            .mount(&server)
            .await;
        Mock::given(path("/limited"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "120"))
            .mount(&server)
            .await;
        Mock::given(path("/broken"))
            .respond_with(ResponseTemplate::new(500))
            .expect(3)
            .mount(&server)
            .await;
        Mock::given(path("/nolocation"))
            .respond_with(ResponseTemplate::new(302))
            .mount(&server)
            .await;

        let adder = Recorder::default();
        let get = |p: &str| release(Some(format!("{}/{p}", server.uri())), None);

        let err = base().download(&adder, &get("gone")).await.unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseUnavailable(_)),
            "{err:?}"
        );
        let err = base().download(&adder, &get("limited")).await.unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseRateLimited { retry_after: Some(d), .. } if d == Duration::from_secs(120)),
            "{err:?}"
        );
        let err = base().download(&adder, &get("broken")).await.unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseDownload(_)),
            "{err:?}"
        );
        let err = base()
            .download(&adder, &get("nolocation"))
            .await
            .unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseDownload(_)),
            "{err:?}"
        );
        assert!(adder.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn uses_prefetched_file_and_rejects_missing_sources() {
        let (data, hash) = torrent();
        let adder = Recorder::default();
        let mut r = release(None, None);
        r.file_content = Some(data.clone());
        assert_eq!(
            base().download(&adder, &r).await.unwrap(),
            Some(hash.clone())
        );

        // Content core fetched through the indexer wins over the url.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let mut r = release(Some(format!("{}/t.torrent", server.uri())), None);
        r.file_content = Some(data);
        assert_eq!(base().download(&adder, &r).await.unwrap(), Some(hash));

        let err = base()
            .download(&adder, &release(None, None))
            .await
            .unwrap_err();
        assert!(matches!(err, DownloadClientError::Rejected(_)));
        let err = base()
            .download(&adder, &release(None, Some("magnet:?dn=nohash")))
            .await
            .unwrap_err();
        assert!(matches!(err, DownloadClientError::ReleaseDownload(_)));
    }

    struct Blocked;

    #[async_trait]
    impl TorrentBlocklist for Blocked {
        async fn is_blocklisted_torrent_hash(&self, series_id: i32, info_hash: &str) -> bool {
            series_id == 7 && info_hash == MAGNET_HASH
        }
    }

    #[tokio::test]
    async fn checks_blocklist_when_requested_and_hash_unknown() {
        let ports = ClientPorts {
            blocklist: Some(Arc::new(Blocked)),
            ..Default::default()
        };
        let base = TorrentClientBase::new("Test", &ports).unwrap();
        let adder = Recorder::default();

        let mut r = release(None, Some(MAGNET));
        r.series = Some(ReleaseSeriesInfo {
            id: 7,
            ..Default::default()
        });
        // Not requested: no check.
        assert!(base.download(&adder, &r).await.is_ok());

        r.reject_blocklisted_torrent_hash = true;
        let err = base.download(&adder, &r).await.unwrap_err();
        assert!(
            matches!(err, DownloadClientError::ReleaseBlocked(_)),
            "{err:?}"
        );

        // A hash known from the indexer was already checked by core.
        r.info_hash = Some(MAGNET_HASH.into());
        assert!(base.download(&adder, &r).await.is_ok());
    }

    #[tokio::test]
    async fn prefer_file_falls_back_to_magnet() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"not a torrent".to_vec()))
            .mount(&server)
            .await;
        let adder = Recorder {
            prefer_file: true,
            ..Default::default()
        };
        let url = Some(format!("{}/t", server.uri()));
        let id = base()
            .download(&adder, &release(url.clone(), Some(MAGNET)))
            .await
            .unwrap();
        assert_eq!(id.as_deref(), Some(MAGNET_HASH));
        assert!(base().download(&adder, &release(url, None)).await.is_err());
    }
}
