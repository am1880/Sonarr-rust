//! Upstream `MediaCover/MediaCoverService.ConvertToLocalUrls`,
//! `GetCoverPath` and `MediaCoverProxy` (v4 behaviour: local URLs carry
//! `?lastWrite=<ticks>` once the cover is on disk).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::app::AppContext;
use crate::models::{MediaCover, MediaCoverType};

/// Ticks (100 ns) between 0001-01-01 and the Unix epoch.
const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

/// Lower-case cover type name, as in upstream URLs and file names.
pub fn cover_type_name(cover_type: MediaCoverType) -> &'static str {
    match cover_type {
        MediaCoverType::Unknown => "unknown",
        MediaCoverType::Poster => "poster",
        MediaCoverType::Banner => "banner",
        MediaCoverType::Fanart => "fanart",
        MediaCoverType::Screenshot => "screenshot",
        MediaCoverType::Headshot => "headshot",
        MediaCoverType::Clearlogo => "clearlogo",
    }
}

/// Upstream `GetExtension`.
pub fn cover_extension(cover_type: MediaCoverType) -> &'static str {
    match cover_type {
        MediaCoverType::Clearlogo => ".png",
        _ => ".jpg",
    }
}

/// The folder holding a series' covers (`<appdata>/MediaCover/<id>`).
pub fn series_cover_folder(ctx: &AppContext, series_id: i32) -> PathBuf {
    ctx.app_data()
        .join("MediaCover")
        .join(series_id.to_string())
}

/// Upstream `GetCoverPath(seriesId, coverType, height)`.
pub fn cover_path(
    ctx: &AppContext,
    series_id: i32,
    cover_type: MediaCoverType,
    height: Option<i32>,
) -> PathBuf {
    let suffix = height.map(|h| format!("-{h}")).unwrap_or_default();
    series_cover_folder(ctx, series_id).join(format!(
        "{}{suffix}{}",
        cover_type_name(cover_type),
        cover_extension(cover_type)
    ))
}

fn ticks(time: SystemTime) -> i64 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => UNIX_EPOCH_TICKS + i64::try_from(d.as_nanos() / 100).unwrap_or(0),
        Err(_) => UNIX_EPOCH_TICKS,
    }
}

/// Remote URLs registered for `/MediaCoverProxy/<hash>/<file>`.
#[derive(Debug, Default)]
pub struct MediaCoverProxyCache {
    urls: Mutex<HashMap<String, String>>,
}

impl MediaCoverProxyCache {
    fn insert(&self, hash: String, url: String) {
        match self.urls.lock() {
            Ok(mut g) => {
                g.insert(hash, url);
            }
            Err(p) => {
                p.into_inner().insert(hash, url);
            }
        }
    }

    fn get(&self, hash: &str) -> Option<String> {
        match self.urls.lock() {
            Ok(g) => g.get(hash).cloned(),
            Err(p) => p.into_inner().get(hash).cloned(),
        }
    }
}

/// Hex SHA-256 of `text` (upstream `SHA256Hash`).
pub fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Upstream `MediaCoverProxy.RegisterUrl`.
pub fn register_proxy_url(ctx: &AppContext, url_base: &str, url: Option<&str>) -> Option<String> {
    let url = url.filter(|u| !u.trim().is_empty())?;
    let hash = sha256_hex(url);
    ctx.extensions()
        .get_or_init(MediaCoverProxyCache::default)
        .insert(hash.clone(), url.to_string());
    let file_name = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default();
    Some(format!("{url_base}/MediaCoverProxy/{hash}/{file_name}"))
}

/// The remote URL registered under `hash`.
pub fn proxied_url(ctx: &AppContext, hash: &str) -> Option<String> {
    ctx.extensions()
        .get::<MediaCoverProxyCache>()
        .and_then(|c| c.get(hash))
}

/// Upstream `ConvertToLocalUrls(seriesId, covers)`: series not in the
/// library (id 0) go through the proxy; others get `/MediaCover/<id>/<type>.jpg`
/// with `?lastWrite=` when the file exists.
pub async fn convert_to_local_urls(
    ctx: &AppContext,
    url_base: &str,
    series_id: i32,
    covers: &mut [MediaCover],
) {
    if series_id == 0 {
        for cover in covers {
            cover.url = register_proxy_url(ctx, url_base, cover.remote_url.as_deref());
        }
        return;
    }
    // One blocking task stats every cover file (rather than one
    // `tokio::fs::metadata` hop per cover).
    let paths: Vec<Option<PathBuf>> = covers
        .iter()
        .map(|c| {
            (c.cover_type != MediaCoverType::Unknown)
                .then(|| cover_path(ctx, series_id, c.cover_type, None))
        })
        .collect();
    let modified: Vec<Option<SystemTime>> = tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| {
                let meta = std::fs::metadata(p.as_ref()?).ok()?;
                meta.is_file().then(|| meta.modified().ok()).flatten()
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    for (i, cover) in covers.iter_mut().enumerate() {
        if cover.cover_type == MediaCoverType::Unknown {
            continue;
        }
        let mut url = format!(
            "{url_base}/MediaCover/{series_id}/{}{}",
            cover_type_name(cover.cover_type),
            cover_extension(cover.cover_type)
        );
        if let Some(Some(modified)) = modified.get(i) {
            url.push_str(&format!("?lastWrite={}", ticks(*modified)));
        }
        cover.url = Some(url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_ticks_match_dotnet() {
        assert_eq!(ticks(SystemTime::UNIX_EPOCH), 621_355_968_000_000_000);
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
