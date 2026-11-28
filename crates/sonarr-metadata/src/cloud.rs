//! Base URLs of Sonarr's cloud services, ported from upstream
//! `NzbDrone.Common/Cloud/SonarrCloudRequestBuilder.cs` (plus TheXEM's root,
//! which upstream hard-codes in `XemProxy`).
//!
//! Every URL is injectable so tests can point the clients at a local mock
//! server.

use url::Url;

use crate::error::{MetadataError, Result};

/// Default `Services` base (`ISonarrCloudRequestBuilder.Services`).
pub const DEFAULT_SERVICES_URL: &str = "https://services.sonarr.tv/v1/";
/// Default SkyHook TVDB base. Upstream v4's template is
/// `https://skyhook.sonarr.tv/v1/tvdb/{route}/{language}/` with the language
/// segment fixed to `en`; the `{route}` segment (`shows` or `search`) and
/// the language are appended per request.
///
/// Not `v2`: v2 (upstream's develop branch) returns different title slugs
/// (`413033-berlin` instead of `berlin-2023`), and a refresh would rewrite
/// the slugs of a library migrated from upstream v4.
pub const DEFAULT_SKYHOOK_TVDB_URL: &str = "https://skyhook.sonarr.tv/v1/tvdb/";
/// Default TheXEM map root (`XemProxy.ROOT_URL`).
pub const DEFAULT_XEM_URL: &str = "https://thexem.info/map/";

/// The set of cloud service base URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudUrls {
    /// Base for `services.sonarr.tv` (scene mappings, daily series).
    pub services: Url,
    /// Base for SkyHook's TVDB proxy, without the `{route}` segment.
    pub skyhook_tvdb: Url,
    /// Base for TheXEM's `map` API.
    pub xem: Url,
}

impl CloudUrls {
    /// Build from explicit base URLs. A trailing `/` is added if missing so
    /// relative joins keep the last path segment.
    pub fn new(services: &str, skyhook_tvdb: &str, xem: &str) -> Result<Self> {
        Ok(Self {
            services: parse_base(services)?,
            skyhook_tvdb: parse_base(skyhook_tvdb)?,
            xem: parse_base(xem)?,
        })
    }

    /// Point every service at one base URL (handy with a single mock
    /// server): `<base>/services/`, `<base>/skyhook/`, `<base>/xem/`.
    pub fn with_single_base(base: &str) -> Result<Self> {
        let base = base.trim_end_matches('/');
        Self::new(
            &format!("{base}/services/"),
            &format!("{base}/skyhook/"),
            &format!("{base}/xem/"),
        )
    }
}

impl Default for CloudUrls {
    fn default() -> Self {
        Self {
            services: const_url(DEFAULT_SERVICES_URL),
            skyhook_tvdb: const_url(DEFAULT_SKYHOOK_TVDB_URL),
            xem: const_url(DEFAULT_XEM_URL),
        }
    }
}

fn const_url(s: &str) -> Url {
    match Url::parse(s) {
        Ok(url) => url,
        // Genuinely unreachable: the constants above are valid absolute URLs
        // (covered by a unit test).
        Err(_) => unreachable!("invalid built-in cloud URL"),
    }
}

fn parse_base(s: &str) -> Result<Url> {
    let with_slash = if s.ends_with('/') {
        s.to_owned()
    } else {
        format!("{s}/")
    };
    Url::parse(&with_slash)
        .map_err(|e| MetadataError::Parse(format!("invalid base url '{s}': {e}")))
}

/// Join path segments onto a base URL, percent-encoding each segment.
pub(crate) fn join_segments(base: &Url, segments: &[&str]) -> Result<Url> {
    let mut url = base.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| MetadataError::Parse(format!("url '{base}' cannot be a base")))?;
        path.pop_if_empty();
        for segment in segments {
            path.push(segment);
        }
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_upstream() {
        let urls = CloudUrls::default();
        assert_eq!(urls.services.as_str(), "https://services.sonarr.tv/v1/");
        assert_eq!(
            urls.skyhook_tvdb.as_str(),
            "https://skyhook.sonarr.tv/v1/tvdb/"
        );
        assert_eq!(urls.xem.as_str(), "https://thexem.info/map/");
    }

    #[test]
    fn new_adds_trailing_slash() {
        let urls = CloudUrls::new("http://a/v1", "http://b/tvdb", "http://c/map").unwrap();
        assert_eq!(urls.services.as_str(), "http://a/v1/");
        assert_eq!(
            join_segments(&urls.skyhook_tvdb, &["shows", "eng", "1", "official"])
                .unwrap()
                .as_str(),
            "http://b/tvdb/shows/eng/1/official"
        );
    }

    #[test]
    fn invalid_base_is_an_error() {
        assert!(CloudUrls::new("not a url", "http://b", "http://c").is_err());
    }
}
