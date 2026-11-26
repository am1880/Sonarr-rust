//! Newznab/Torznab request generation, ported from upstream
//! `NewznabRequestGenerator.cs`.

use super::capabilities::NewznabCapabilities;
use super::fetch::{IndexerRequest, PageableRequest, PageableRequestChain};
use super::settings::NewznabSettings;
use crate::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DailyEpisodeSearchCriteria,
    DailySeasonSearchCriteria, SearchCriteria, SearchCriteriaBase, SearchMode,
    SeasonSearchCriteria, SeriesType, SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};

/// Upstream default `MaxPages`.
pub const DEFAULT_MAX_PAGES: usize = 30;

/// Builds request chains for a Newznab-protocol indexer from its settings
/// and capabilities.
#[derive(Debug, Clone)]
pub struct NewznabRequestGenerator<'a> {
    pub settings: &'a NewznabSettings,
    pub capabilities: &'a NewznabCapabilities,
    /// Indexer name, for log messages.
    pub indexer_name: &'a str,
    pub max_pages: usize,
    /// Results per page; 0 disables paging.
    pub page_size: i32,
}

impl<'a> NewznabRequestGenerator<'a> {
    pub fn new(settings: &'a NewznabSettings, capabilities: &'a NewznabCapabilities) -> Self {
        Self {
            settings,
            capabilities,
            indexer_name: "",
            max_pages: DEFAULT_MAX_PAGES,
            page_size: 100,
        }
    }

    // --- capability checks -------------------------------------------------

    /// Used for anime.
    fn supports_search(&self) -> bool {
        self.capabilities.supports_search_param("q")
    }

    fn supports_tv_query_search(&self) -> bool {
        self.capabilities.supports_tv_param("q")
    }

    fn supports_tv_title_search(&self) -> bool {
        self.capabilities.supports_tv_param("title")
    }

    fn supports_tv_text_searches(&self) -> bool {
        self.supports_tv_query_search() || self.supports_tv_title_search()
    }

    fn supports_tvdb_search(&self) -> bool {
        self.capabilities.supports_tv_param("tvdbid")
    }

    fn supports_imdb_search(&self) -> bool {
        self.capabilities.supports_tv_param("imdbid")
    }

    fn supports_tv_rage_search(&self) -> bool {
        self.capabilities.supports_tv_param("rid")
    }

    fn supports_tv_maze_search(&self) -> bool {
        self.capabilities.supports_tv_param("tvmazeid")
    }

    fn supports_tmdb_search(&self) -> bool {
        self.capabilities.supports_tv_param("tmdbid")
    }

    fn supports_tv_id_searches(&self) -> bool {
        self.supports_tvdb_search()
            || self.supports_imdb_search()
            || self.supports_tv_rage_search()
            || self.supports_tv_maze_search()
            || self.supports_tmdb_search()
    }

    fn supports_season_search(&self) -> bool {
        self.capabilities.supports_tv_param("season")
    }

    fn supports_episode_search(&self) -> bool {
        self.capabilities.supports_tv_param("season") && self.capabilities.supports_tv_param("ep")
    }

    fn text_search_engine_is_raw(&self) -> bool {
        self.capabilities.text_search_engine == "raw"
    }

    fn tv_text_search_engine_is_raw(&self) -> bool {
        self.capabilities.tv_text_search_engine == "raw"
    }

    // --- public API ----------------------------------------------------------

    /// Request chain for any search criteria.
    pub fn search_requests(&self, criteria: &SearchCriteria) -> PageableRequestChain {
        match criteria {
            SearchCriteria::SingleEpisode(c) => self.single_episode_requests(c),
            SearchCriteria::Season(c) => self.season_requests(c),
            SearchCriteria::DailyEpisode(c) => self.daily_episode_requests(c),
            SearchCriteria::DailySeason(c) => self.daily_season_requests(c),
            SearchCriteria::AnimeEpisode(c) => self.anime_episode_requests(c),
            SearchCriteria::AnimeSeason(c) => self.anime_season_requests(c),
            SearchCriteria::Special(c) => self.special_episode_requests(c),
        }
    }

    /// Upstream `GetRecentRequests` (RSS sync).
    pub fn recent_requests(&self) -> PageableRequestChain {
        let mut chain = PageableRequestChain::new();

        if self.capabilities.supported_tv_search_parameters.is_some() {
            let categories: Vec<i32> = self
                .settings
                .categories
                .iter()
                .chain(&self.settings.anime_categories)
                .copied()
                .collect();
            chain.add(self.paged_requests(&categories, "tvsearch", ""));
        } else if self.capabilities.supported_search_parameters.is_some() {
            chain.add(self.paged_requests(&self.settings.anime_categories, "search", ""));
        }

        chain
    }

    pub fn single_episode_requests(&self, c: &SingleEpisodeSearchCriteria) -> PageableRequestChain {
        if !self.supports_episode_search() {
            tracing::debug!(
                "Indexer capabilities lacking season & ep query parameters, no Standard series search possible: {}",
                self.indexer_name
            );
            return PageableRequestChain::new();
        }
        let parameters = format!(
            "&season={}&ep={}",
            newznabify_season_number(c.season_number),
            c.episode_number
        );
        let categories = self.search_categories(&c.base);
        self.id_then_title_chain(&c.base, &categories, &parameters, "Standard")
    }

    pub fn season_requests(&self, c: &SeasonSearchCriteria) -> PageableRequestChain {
        if !self.supports_season_search() {
            tracing::debug!(
                "Indexer capabilities lacking season query parameter, no Standard series search possible: {}",
                self.indexer_name
            );
            return PageableRequestChain::new();
        }
        let parameters = format!("&season={}", newznabify_season_number(c.season_number));
        self.id_then_title_chain(&c.base, &self.settings.categories, &parameters, "Standard")
    }

    pub fn daily_episode_requests(&self, c: &DailyEpisodeSearchCriteria) -> PageableRequestChain {
        if !self.supports_episode_search() {
            tracing::debug!(
                "Indexer capabilities lacking season & ep query parameters, no Daily series search possible: {}",
                self.indexer_name
            );
            return PageableRequestChain::new();
        }
        let parameters = format!(
            "&season={}&ep={}",
            c.air_date.format("%Y"),
            c.air_date.format("%m/%d")
        );
        self.id_then_title_chain(&c.base, &self.settings.categories, &parameters, "Daily")
    }

    pub fn daily_season_requests(&self, c: &DailySeasonSearchCriteria) -> PageableRequestChain {
        if !self.supports_episode_search() {
            tracing::debug!(
                "Indexer capabilities lacking season query parameter, no Daily series search possible: {}",
                self.indexer_name
            );
            return PageableRequestChain::new();
        }
        let parameters = format!("&season={}", c.year);
        self.id_then_title_chain(&c.base, &self.settings.categories, &parameters, "Daily")
    }

    pub fn anime_episode_requests(&self, c: &AnimeEpisodeSearchCriteria) -> PageableRequestChain {
        let mut chain = PageableRequestChain::new();
        if !self.supports_search() {
            return chain;
        }

        let anime = &self.settings.anime_categories;
        self.add_tv_id_requests(
            &mut chain,
            anime,
            &c.base,
            &format!("&q={:02}", c.absolute_episode_number),
        );

        let include_standard = self.settings.anime_standard_format_search
            && c.season_number > 0
            && c.episode_number > 0
            && self.supports_episode_search();
        let standard = format!(
            "&season={}&ep={}",
            newznabify_season_number(c.season_number),
            c.episode_number
        );

        if include_standard {
            self.add_tv_id_requests(&mut chain, anime, &c.base, &standard);
        }

        let query_titles = if self.text_search_engine_is_raw() {
            c.base.all_scene_titles()
        } else {
            c.base.clean_scene_titles()
        };

        for title in query_titles {
            let title = newznabify_title(&title);
            chain.add(self.paged_requests(
                anime,
                "search",
                &format!("&q={title}+{:02}", c.absolute_episode_number),
            ));
            if include_standard {
                chain.add(self.paged_requests(anime, "tvsearch", &format!("&q={title}{standard}")));
            }
        }

        chain
    }

    pub fn anime_season_requests(&self, c: &AnimeSeasonSearchCriteria) -> PageableRequestChain {
        let mut chain = PageableRequestChain::new();
        if !self.supports_search() || c.season_number <= 0 {
            return chain;
        }

        let raw = self.text_search_engine_is_raw();
        let query_titles = if raw {
            c.base.all_scene_titles()
        } else {
            c.base.clean_scene_titles()
        };
        let season_query_titles = if raw {
            c.all_season_scene_titles()
        } else {
            c.clean_season_scene_titles()
        };

        let anime = &self.settings.anime_categories;
        let season = format!("&season={}", newznabify_season_number(c.season_number));

        if self.settings.anime_standard_format_search {
            self.add_tv_id_requests(&mut chain, anime, &c.base, &season);
        }

        for title in query_titles {
            let lower = title.to_lowercase();
            if season_query_titles
                .iter()
                .any(|t| t.to_lowercase() == lower)
            {
                // A season title alias already identifies the season.
                chain.add(self.paged_requests(
                    anime,
                    "search",
                    &format!("&q={}", newznabify_title(&title)),
                ));
            } else if self.settings.anime_standard_format_search {
                chain.add(self.paged_requests(
                    anime,
                    "tvsearch",
                    &format!("&q={}{season}", newznabify_title(&title)),
                ));
            }
        }

        chain
    }

    pub fn special_episode_requests(
        &self,
        c: &SpecialEpisodeSearchCriteria,
    ) -> PageableRequestChain {
        let mut chain = PageableRequestChain::new();
        if !self.supports_search() {
            return chain;
        }
        let categories = self.search_categories(&c.base);
        for title in &c.episode_query_titles {
            let query = url_encode_form(&title.replace('+', " "));
            chain.add(self.paged_requests(&categories, "search", &format!("&q={query}")));
        }
        chain
    }

    // --- helpers -------------------------------------------------------------

    /// The common shape of standard/daily searches: ids (and titles when
    /// title-only mode is requested) in the first tier, titles as fallback
    /// tier in default mode.
    fn id_then_title_chain(
        &self,
        base: &SearchCriteriaBase,
        categories: &[i32],
        parameters: &str,
        kind: &str,
    ) -> PageableRequestChain {
        let mut chain = PageableRequestChain::new();

        if !self.supports_tv_text_searches() && !self.supports_tv_id_searches() {
            tracing::debug!(
                "Indexer capabilities lacking q, title, tvdbid, imdbid, rid and tvmazeid parameters, no {} series search possible: {}",
                kind,
                self.indexer_name
            );
            return chain;
        }

        // Upstream `SearchMode` is a flags enum: `HasFlag(SearchID)` is true
        // for `SearchId` only, `HasFlag(SearchTitle)` for `SearchTitle` only.
        let mode = base.search_mode;
        if matches!(mode, SearchMode::SearchId | SearchMode::Default) {
            self.add_tv_id_requests(&mut chain, categories, base, parameters);
        }
        if mode == SearchMode::SearchTitle {
            self.add_title_requests(&mut chain, base, parameters);
        }

        chain.add_tier();

        if mode == SearchMode::Default {
            self.add_title_requests(&mut chain, base, parameters);
        }

        chain
    }

    fn add_tv_id_requests(
        &self,
        chain: &mut PageableRequestChain,
        categories: &[i32],
        base: &SearchCriteriaBase,
        parameters: &str,
    ) {
        let series = &base.series;
        let imdb_id = series.imdb_id.as_deref().map(str::trim).unwrap_or_default();

        let include_tvdb = self.supports_tvdb_search() && series.tvdb_id > 0;
        let include_imdb = self.supports_imdb_search() && !imdb_id.is_empty();
        let include_tv_rage = self.supports_tv_rage_search() && series.tv_rage_id > 0;
        let include_tv_maze = self.supports_tv_maze_search() && series.tv_maze_id > 0;
        let include_tmdb = self.supports_tmdb_search() && series.tmdb_id > 0;

        if self.capabilities.supports_aggregate_id_search
            && (include_tvdb || include_tv_rage || include_tv_maze || include_tmdb)
        {
            let mut ids = String::new();
            if include_tvdb {
                ids.push_str(&format!("&tvdbid={}", series.tvdb_id));
            }
            if include_imdb {
                ids.push_str(&format!("&imdbid={imdb_id}"));
            }
            if include_tv_rage {
                ids.push_str(&format!("&rid={}", series.tv_rage_id));
            }
            if include_tv_maze {
                ids.push_str(&format!("&tvmazeid={}", series.tv_maze_id));
            }
            if include_tmdb {
                ids.push_str(&format!("&tmdbid={}", series.tmdb_id));
            }
            chain.add(self.paged_requests(categories, "tvsearch", &format!("{ids}{parameters}")));
        } else {
            let id = if include_tvdb {
                Some(format!("&tvdbid={}", series.tvdb_id))
            } else if include_imdb {
                Some(format!("&imdbid={imdb_id}"))
            } else if include_tv_rage {
                Some(format!("&rid={}", series.tv_rage_id))
            } else if include_tv_maze {
                Some(format!("&tvmazeid={}", series.tv_maze_id))
            } else if include_tmdb {
                Some(format!("&tmdbid={}", series.tmdb_id))
            } else {
                None
            };
            if let Some(id) = id {
                chain.add(self.paged_requests(
                    categories,
                    "tvsearch",
                    &format!("{id}{parameters}"),
                ));
            }
        }
    }

    /// Upstream `AddTitlePageableRequests` (always uses the standard
    /// categories, as upstream does).
    fn add_title_requests(
        &self,
        chain: &mut PageableRequestChain,
        base: &SearchCriteriaBase,
        parameters: &str,
    ) {
        let categories = &self.settings.categories;
        if self.supports_tv_title_search() {
            for term in &base.scene_titles {
                chain.add(self.paged_requests(
                    categories,
                    "tvsearch",
                    &format!("&title={}{parameters}", escape_data_string(term)),
                ));
            }
        } else if self.supports_tv_query_search() {
            let titles = if self.tv_text_search_engine_is_raw() {
                base.all_scene_titles()
            } else {
                base.clean_scene_titles()
            };
            for title in titles {
                chain.add(self.paged_requests(
                    categories,
                    "tvsearch",
                    &format!("&q={}{parameters}", newznabify_title(&title)),
                ));
            }
        }
    }

    /// Upstream `GetPagedRequests`.
    fn paged_requests(
        &self,
        categories: &[i32],
        search_type: &str,
        parameters: &str,
    ) -> PageableRequest {
        if categories.is_empty() {
            return Vec::new();
        }

        let mut distinct: Vec<i32> = Vec::new();
        for c in categories {
            if !distinct.contains(c) {
                distinct.push(*c);
            }
        }
        let categories = distinct
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");

        let mut base_url = format!(
            "{}{}?t={search_type}&cat={categories}&extended=1{}",
            self.settings.base_url.trim_end_matches('/'),
            self.settings.api_path.trim_end_matches('/'),
            self.settings.additional_parameters
        );
        if !self.settings.api_key.trim().is_empty() {
            base_url.push_str("&apikey=");
            base_url.push_str(&self.settings.api_key);
        }

        if self.page_size == 0 {
            return vec![IndexerRequest::new(format!("{base_url}{parameters}"))];
        }

        let page_size = i64::from(self.page_size);
        (0..self.max_pages)
            .map(|page| {
                let offset = i64::try_from(page)
                    .unwrap_or(i64::MAX)
                    .saturating_mul(page_size);
                IndexerRequest::new(format!(
                    "{base_url}&offset={offset}&limit={page_size}{parameters}"
                ))
            })
            .collect()
    }

    fn search_categories(&self, base: &SearchCriteriaBase) -> Vec<i32> {
        if base.series.series_type == SeriesType::Anime {
            self.settings.anime_categories.clone()
        } else {
            self.settings.categories.clone()
        }
    }
}

/// Upstream `NewsnabifyTitle`: `+` back to spaces, then
/// `Uri.EscapeDataString`.
fn newznabify_title(title: &str) -> String {
    escape_data_string(&title.replace('+', " "))
}

/// Temporary upstream workaround for NNTMux treating `season=0` as null.
fn newznabify_season_number(season: i32) -> String {
    if season == 0 {
        "00".to_string()
    } else {
        season.to_string()
    }
}

/// .NET `Uri.EscapeDataString`: percent-encodes everything except RFC 3986
/// unreserved characters, with upper-case hex.
pub(crate) fn escape_data_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// .NET `HttpUtility.UrlEncode`: spaces become `+`, lower-case hex, and
/// `-_.!*()` are left alone.
pub(crate) fn url_encode_form(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'!' | b'*' | b'(' | b')')
        {
            out.push(char::from(b));
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_dotnet() {
        assert_eq!(escape_data_string("Elith & Little"), "Elith%20%26%20Little");
        assert_eq!(escape_data_string("Pokémon"), "Pok%C3%A9mon");
        assert_eq!(
            url_encode_form("Title: Special (1)"),
            "Title%3a+Special+(1)"
        );
    }
}
