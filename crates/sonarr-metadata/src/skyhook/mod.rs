//! SkyHook client, ported from upstream
//! `MetadataSource/SkyHook/SkyHookProxy.cs`.

mod mapping;
mod resource;
mod search_term;

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use reqwest::StatusCode;

pub use search_term::{normalize_imdb_id, parse_search_term, SearchTerm};

use crate::cloud::{join_segments, CloudUrls};
use crate::error::{MetadataError, Result};
use crate::http::default_client;
use crate::model::{RemoteSeries, SeriesInfo};
use resource::ShowResource;

/// Upstream falls back to English when the requested language has no ISO
/// code.
pub const DEFAULT_LANGUAGE: &str = "eng";

/// The `{language}` segment of upstream v4's SkyHook template
/// (`SonarrCloudRequestBuilder` fixes it to `en`).
const SKYHOOK_LANGUAGE: &str = "en";

/// The series metadata source (upstream `IProvideSeriesInfo` +
/// `ISearchForNewSeries`), as a trait so core can mock it.
///
/// `language` is the ISO 639-2 three-letter code SkyHook expects (`eng`,
/// `fra`, ...). An empty string means English, as upstream's
/// `IsoLanguages.Get(language) ?? English`.
///
/// Upstream's search also replaces each result by the library's existing
/// series with the same TVDB id (`ISeriesService.FindByTvdbId`), including
/// for `tvdb:` terms before any request is made. That lookup belongs to
/// core: it can call [`parse_search_term`] first and only consult this
/// trait when the series is not in the library.
#[async_trait]
pub trait SeriesMetadataSource: Send + Sync {
    /// Fetch a series and its episodes in the given season ordering
    /// (`official`, `dvd`, ... see [`crate::SEASON_TYPE_OFFICIAL`]).
    ///
    /// Errors: [`MetadataError::SeriesNotFound`] on 404,
    /// [`MetadataError::Unavailable`] on other HTTP or transport failures,
    /// [`MetadataError::Parse`] on an unreadable response.
    async fn get_series_info(
        &self,
        tvdb_id: i32,
        language: &str,
        season_type: &str,
    ) -> Result<SeriesInfo>;

    /// Search by free text or by an id prefix (`tvdb:`/`tvdbid:` resolved
    /// locally; `imdb:`, `tmdb:`, `anilist:`, `mal:` resolved by SkyHook).
    ///
    /// Errors: [`MetadataError::InvalidSearchTerm`] for path-like terms,
    /// [`MetadataError::Unavailable`] for every other failure.
    async fn search_for_new_series(&self, term: &str, language: &str) -> Result<Vec<RemoteSeries>>;

    /// Search by IMDb id; an id that does not normalise returns no results
    /// without searching.
    async fn search_for_new_series_by_imdb_id(
        &self,
        imdb_id: &str,
        language: &str,
    ) -> Result<Vec<RemoteSeries>> {
        match normalize_imdb_id(imdb_id) {
            Some(id) => {
                self.search_for_new_series(&format!("imdb:{id}"), language)
                    .await
            }
            None => Ok(Vec::new()),
        }
    }

    /// Search by TMDB id.
    async fn search_for_new_series_by_tmdb_id(
        &self,
        tmdb_id: i32,
        language: &str,
    ) -> Result<Vec<RemoteSeries>> {
        self.search_for_new_series(&format!("tmdb:{tmdb_id}"), language)
            .await
    }

    /// Search by AniList id.
    async fn search_for_new_series_by_ani_list_id(
        &self,
        ani_list_id: i32,
        language: &str,
    ) -> Result<Vec<RemoteSeries>> {
        self.search_for_new_series(&format!("anilist:{ani_list_id}"), language)
            .await
    }

    /// Search by MyAnimeList id.
    async fn search_for_new_series_by_my_anime_list_id(
        &self,
        mal_id: i32,
        language: &str,
    ) -> Result<Vec<RemoteSeries>> {
        self.search_for_new_series(&format!("mal:{mal_id}"), language)
            .await
    }
}

/// Answers upstream's `IDailySeriesService.IsDailySeries`, so mapped series
/// get `SeriesType::Daily`.
pub trait DailySeriesLookup: Send + Sync {
    fn is_daily_series(&self, tvdb_id: i32) -> bool;
}

impl DailySeriesLookup for HashSet<i32> {
    fn is_daily_series(&self, tvdb_id: i32) -> bool {
        self.contains(&tvdb_id)
    }
}

/// SkyHook HTTP client.
#[derive(Clone)]
pub struct SkyHookProxy {
    client: reqwest::Client,
    urls: CloudUrls,
    daily_series: Option<Arc<dyn DailySeriesLookup>>,
}

impl std::fmt::Debug for SkyHookProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkyHookProxy")
            .field("skyhook_tvdb", &self.urls.skyhook_tvdb.as_str())
            .field("daily_series", &self.daily_series.is_some())
            .finish()
    }
}

impl SkyHookProxy {
    /// Client against the default (production) URLs.
    pub fn new() -> Result<Self> {
        Ok(Self::with_client(default_client()?, CloudUrls::default()))
    }

    /// Client with an injected HTTP client and base URLs.
    pub fn with_client(client: reqwest::Client, urls: CloudUrls) -> Self {
        Self {
            client,
            urls,
            daily_series: None,
        }
    }

    /// Use `lookup` to mark daily series.
    pub fn with_daily_series(mut self, lookup: Arc<dyn DailySeriesLookup>) -> Self {
        self.daily_series = Some(lookup);
        self
    }

    fn is_daily(&self, tvdb_id: i32) -> bool {
        self.daily_series
            .as_ref()
            .is_some_and(|d| d.is_daily_series(tvdb_id))
    }

    async fn search(&self, term: &str, query: &str, language: &str) -> Result<Vec<RemoteSeries>> {
        // Upstream v4: `v1/tvdb/search/en/?term=<lower, trimmed>`; the
        // language segment is always `en`.
        let _ = language;
        let mut url = join_segments(&self.urls.skyhook_tvdb, &["search", SKYHOOK_LANGUAGE, ""])?;
        url.query_pairs_mut().append_pair("term", query);

        let unavailable = |e: &dyn std::fmt::Display| {
            tracing::warn!(error = %e, "SkyHook search failed");
            MetadataError::Unavailable(format!(
                "Search for '{term}' failed. Unable to communicate with SkyHook. {e}"
            ))
        };
        let invalid = |e: &dyn std::fmt::Display| {
            tracing::warn!(error = %e, "SkyHook search returned an invalid response");
            MetadataError::Unavailable(format!(
                "Search for '{term}' failed. Invalid response received from SkyHook. {e}"
            ))
        };

        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| unavailable(&e))?;
        let response = response.error_for_status().map_err(|e| unavailable(&e))?;
        let body = response.bytes().await.map_err(|e| unavailable(&e))?;
        let shows: Vec<ShowResource> = serde_json::from_slice(&body).map_err(|e| invalid(&e))?;

        shows
            .into_iter()
            .map(|show| {
                let daily = self.is_daily(show.tvdb_id);
                mapping::map_series(show, daily)
            })
            .collect::<Result<Vec<_>>>()
            .map_err(|e| invalid(&e))
    }
}

#[async_trait]
impl SeriesMetadataSource for SkyHookProxy {
    async fn get_series_info(
        &self,
        tvdb_id: i32,
        language: &str,
        season_type: &str,
    ) -> Result<SeriesInfo> {
        // Upstream v4: `v1/tvdb/shows/en/{tvdbId}`. v4 has neither
        // per-series metadata languages nor alternative episode orders, so
        // both arguments are accepted for API compatibility and ignored.
        let _ = (language, season_type);
        let tvdb_segment = tvdb_id.to_string();
        let url = join_segments(
            &self.urls.skyhook_tvdb,
            &["shows", SKYHOOK_LANGUAGE, &tvdb_segment],
        )?;

        tracing::debug!(tvdb_id, "fetching series info from SkyHook");

        let response = self.client.get(url).send().await.map_err(|e| {
            MetadataError::Unavailable(format!(
                "Unable to communicate with SkyHook for tvdbid {tvdb_id}: {e}"
            ))
        })?;

        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Err(MetadataError::SeriesNotFound { tvdb_id });
        }
        if !status.is_success() {
            return Err(MetadataError::Unavailable(format!(
                "SkyHook returned HTTP {status} for tvdbid {tvdb_id}"
            )));
        }

        let body = response.bytes().await.map_err(|e| {
            MetadataError::Unavailable(format!(
                "Unable to read SkyHook response for tvdbid {tvdb_id}: {e}"
            ))
        })?;
        let mut show: ShowResource = serde_json::from_slice(&body).map_err(|e| {
            MetadataError::Parse(format!("invalid SkyHook show for tvdbid {tvdb_id}: {e}"))
        })?;

        let episodes = std::mem::take(&mut show.episodes)
            .into_iter()
            .map(mapping::map_episode)
            .collect();
        let daily = self.is_daily(show.tvdb_id);
        let series = mapping::map_series(show, daily)?;

        Ok(SeriesInfo { series, episodes })
    }

    async fn search_for_new_series(&self, term: &str, language: &str) -> Result<Vec<RemoteSeries>> {
        match parse_search_term(term)? {
            SearchTerm::Empty => Ok(Vec::new()),
            SearchTerm::TvdbId(tvdb_id) => {
                match self
                    .get_series_info(tvdb_id, language, crate::model::SEASON_TYPE_OFFICIAL)
                    .await
                {
                    Ok(info) => Ok(vec![info.series]),
                    Err(MetadataError::SeriesNotFound { .. }) => Ok(Vec::new()),
                    Err(e) => {
                        tracing::warn!(error = %e, "SkyHook search failed");
                        Err(MetadataError::Unavailable(format!(
                            "Search for '{term}' failed. Unable to communicate with SkyHook. {e}"
                        )))
                    }
                }
            }
            SearchTerm::Query(query) => self.search(term, &query, language).await,
        }
    }
}
