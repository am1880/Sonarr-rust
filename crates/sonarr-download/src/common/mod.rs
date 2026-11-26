//! Plumbing shared by every download client implementation, ported from
//! upstream `DownloadClientBase`, `TorrentClientBase`, `UsenetClientBase`,
//! `NzbValidationService`, `NzbDrone.Common.Disk.OsPath` and a few
//! `NzbDrone.Common` helpers:
//!
//! - [`net`]: base URLs, URL path joining, localhost detection, transport
//!   error mapping.
//! - [`os_path`]: [`OsPath`](os_path::OsPath), paths as the download client
//!   reports them (Windows or Unix, regardless of the host OS).
//! - [`torrent`]: magnet links and `.torrent` info hashes.
//! - [`torrent_client`]: the `TorrentClientBase.Download` flow.
//! - [`usenet_client`]: the `UsenetClientBase.Download` flow and NZB
//!   validation.
//! - [`validation`]: [`ValidationFailure`](validation::ValidationFailure) and
//!   test-result helpers.
//! - [`version`]: a `System.Version`-like version type.
//! - [`xmlrpc`]: a minimal XML-RPC encoder / decoder (rTorrent, Aria2).
//! - [`digest`]: HTTP Digest authentication (RFC 7616, MD5).

pub mod digest;
pub mod net;
pub mod os_path;
pub mod torrent;
pub mod torrent_client;
pub mod usenet_client;
pub mod validation;
pub mod version;
pub mod xmlrpc;

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{DownloadClientError, DownloadClientItem};

/// The `User-Agent` sent to download clients, `Sonarr/<version>`.
pub fn user_agent() -> String {
    format!("Sonarr/{}", env!("CARGO_PKG_VERSION"))
}

/// A `reqwest::ClientBuilder` preconfigured for download-client requests:
/// Sonarr user agent, gzip and a 100s timeout.
///
/// No cookie store: like upstream's `HttpClient` (which only keeps response
/// cookies when a request asks for it), every client that needs a session
/// cookie manages it explicitly and per instance.
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .gzip(true)
        .cookie_store(false)
        .timeout(Duration::from_secs(100))
}

/// Builds the HTTP client used for requests to the download client itself
/// and for fetching `.nzb` files (redirects are followed, like upstream's
/// `AllowAutoRedirect = true` default).
pub fn http_client() -> Result<reqwest::Client, DownloadClientError> {
    client_builder()
        .build()
        .map_err(|e| DownloadClientError::Http(e.without_url()))
}

/// Builds the HTTP client used to fetch `.torrent` files: redirects are
/// *not* followed so a redirect to a magnet link can be detected (upstream
/// `request.AllowAutoRedirect = false` in `TorrentClientBase`).
pub fn release_fetch_client() -> Result<reqwest::Client, DownloadClientError> {
    client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| DownloadClientError::Http(e.without_url()))
}

/// Upstream `FileNameBuilder.CleanFileName(name)` with the default naming
/// config: illegal characters replaced, "smart" colon replacement, leading
/// spaces/dots and trailing spaces trimmed.
pub fn clean_file_name(name: &str) -> String {
    const REPLACEMENTS: [(&str, &str); 8] = [
        ("\\", "+"),
        ("/", "+"),
        ("<", ""),
        (">", ""),
        ("?", "!"),
        ("*", "-"),
        ("|", ""),
        ("\"", ""),
    ];
    let mut result = name.replace(": ", " - ").replace(':', "-");
    for (bad, good) in REPLACEMENTS {
        result = result.replace(bad, good);
    }
    result
        .trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_string()
}

/// `Path.GetFileNameWithoutExtension`.
pub fn file_name_without_extension(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(idx) => &base[..idx],
        None => base,
    }
}

/// Upstream `DownloadClientBase.DeleteItemData`: deletes the item's output
/// folder or file. Failures are logged, not returned.
///
/// `item.output_path` must already be a *local* path: remote path mapping
/// is done by core before calling `remove_item(.., delete_data = true)`.
pub async fn delete_item_data(item: &DownloadClientItem) {
    let title = &item.title;
    let Some(path) = item.output_path.as_deref().filter(|p| !p.trim().is_empty()) else {
        tracing::trace!("[{title}] Doesn't have an outputPath, skipping delete data.");
        return;
    };

    let result = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_dir() => {
            tracing::debug!("[{title}] Deleting folder '{path}'.");
            tokio::fs::remove_dir_all(path).await
        }
        Ok(_) => {
            tracing::debug!("[{title}] Deleting file '{path}'.");
            tokio::fs::remove_file(path).await
        }
        Err(_) => {
            tracing::trace!("[{title}] File or folder '{path}' doesn't exist, skipping cleanup.");
            Ok(())
        }
    };

    if let Err(e) = result {
        tracing::warn!("[{title}] Error occurred while trying to delete data from '{path}': {e}");
    }
}

/// A random 32-character lower-case hex id (upstream `Guid.NewGuid()`
/// formatted with `"N"`).
pub fn new_guid_n() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut out = String::with_capacity(32);
    for part in 0u8..2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(count);
        hasher.write_u128(nanos);
        hasher.write_u8(part);
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_file_name_matches_upstream() {
        assert_eq!(
            clean_file_name("[ TOWN ]-[ http://www.town.ag ]-[ ANIME ]-[Usenet Provider >> http://www.ssl- <<] - [Commie] Aldnoah Zero 18 [234C8FC7]"),
            "[ TOWN ]-[ http-++www.town.ag ]-[ ANIME ]-[Usenet Provider  http-++www.ssl- ] - [Commie] Aldnoah Zero 18 [234C8FC7]"
        );
        assert_eq!(
            clean_file_name("Saturday Night Live - S38E08 - Jeremy Renner/Maroon 5 [SDTV]"),
            "Saturday Night Live - S38E08 - Jeremy Renner+Maroon 5 [SDTV]"
        );
        assert_eq!(clean_file_name("Title: Sub"), "Title - Sub");
        assert_eq!(clean_file_name("Show: Name/1?"), "Show - Name+1!");
        assert_eq!(clean_file_name(" .Show"), "Show");
        assert_eq!(clean_file_name(". a/b*c "), "a+b-c");
    }

    #[test]
    fn file_name_without_extension_strips_last_extension() {
        assert_eq!(file_name_without_extension("a.b.torrent"), "a.b");
        assert_eq!(file_name_without_extension("/x/y/name"), "name");
    }

    #[test]
    fn guids_are_unique_hex() {
        let a = new_guid_n();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, new_guid_n());
    }

    #[tokio::test]
    async fn delete_item_data_removes_folder_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.mkv"), b"x").unwrap();
        let file = dir.path().join("b.mkv");
        std::fs::write(&file, b"x").unwrap();

        for path in [&folder, &file] {
            let item = DownloadClientItem {
                title: "t".into(),
                output_path: Some(path.to_string_lossy().into_owned()),
                ..Default::default()
            };
            delete_item_data(&item).await;
            assert!(!path.exists());
        }

        // Missing paths and items without a path are ignored.
        delete_item_data(&DownloadClientItem::default()).await;
    }
}
