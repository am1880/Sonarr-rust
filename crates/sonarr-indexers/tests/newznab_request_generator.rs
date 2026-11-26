//! Port of upstream `NewznabRequestGeneratorFixture`.

use sonarr_indexers::common::PageableRequestChain;
use sonarr_indexers::newznab::{NewznabCapabilities, NewznabRequestGenerator, NewznabSettings};
use sonarr_indexers::{
    AnimeEpisodeSearchCriteria, AnimeSeasonSearchCriteria, DailyEpisodeSearchCriteria,
    DailySeasonSearchCriteria, SearchCriteriaBase, SearchMode, SeasonSearchCriteria,
    SeriesSearchInfo, SeriesType, SingleEpisodeSearchCriteria, SpecialEpisodeSearchCriteria,
};

struct Fixture {
    settings: NewznabSettings,
    caps: NewznabCapabilities,
    single: SingleEpisodeSearchCriteria,
    season: SeasonSearchCriteria,
    anime: AnimeEpisodeSearchCriteria,
    anime_season: AnimeSeasonSearchCriteria,
}

fn series() -> SeriesSearchInfo {
    SeriesSearchInfo {
        tv_rage_id: 10,
        tvdb_id: 20,
        tv_maze_id: 30,
        imdb_id: Some("t40".into()),
        tmdb_id: 50,
        ..Default::default()
    }
}

fn base(titles: &[&str]) -> SearchCriteriaBase {
    SearchCriteriaBase {
        series: series(),
        scene_titles: titles.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    }
}

impl Fixture {
    fn new() -> Self {
        Self {
            settings: NewznabSettings {
                base_url: "http://127.0.0.1:1234/".into(),
                categories: vec![1, 2],
                anime_categories: vec![3, 4],
                api_key: "abcd".into(),
                ..Default::default()
            },
            caps: NewznabCapabilities::default(),
            single: SingleEpisodeSearchCriteria {
                base: base(&["Monkey Island"]),
                season_number: 1,
                episode_number: 2,
            },
            season: SeasonSearchCriteria {
                base: base(&["Monkey Island"]),
                season_number: 1,
            },
            anime: AnimeEpisodeSearchCriteria {
                base: base(&["Monkey+Island"]),
                absolute_episode_number: 100,
                season_number: 5,
                episode_number: 4,
                is_season_search: false,
            },
            anime_season: AnimeSeasonSearchCriteria {
                base: base(&["Monkey Island"]),
                season_number: 3,
                season_scene_titles: Vec::new(),
            },
        }
    }

    fn subject(&self) -> NewznabRequestGenerator<'_> {
        let mut g = NewznabRequestGenerator::new(&self.settings, &self.caps);
        g.indexer_name = "Newznab";
        g
    }

    fn set_tv_params(&mut self, params: &[&str]) {
        self.caps.supported_tv_search_parameters =
            Some(params.iter().map(|p| p.to_string()).collect());
    }
}

fn first_url(chain: &PageableRequestChain) -> String {
    chain.all_tiers().next().unwrap()[0].url.clone()
}

fn first_query(chain: &PageableRequestChain) -> String {
    chain.all_tiers().next().unwrap()[0].query().to_string()
}

fn tier_first_urls(chain: &PageableRequestChain, tier: usize) -> Vec<String> {
    chain.tier(tier).iter().map(|p| p[0].url.clone()).collect()
}

fn all_first_urls(chain: &PageableRequestChain) -> Vec<String> {
    chain.all_tiers().map(|p| p[0].url.clone()).collect()
}

#[test]
fn should_use_all_categories_for_feed() {
    let f = Fixture::new();
    let results = f.subject().recent_requests();
    assert_eq!(results.all_tiers().count(), 1);
    assert!(first_query(&results).contains("&cat=1,2,3,4&"));
}

#[test]
fn should_not_have_duplicate_categories() {
    let mut f = Fixture::new();
    f.settings.categories = vec![1, 2, 3];
    let results = f.subject().recent_requests();
    assert_eq!(results.all_tiers().count(), 1);
    assert!(first_url(&results).contains("&cat=1,2,3,4&"));
}

#[test]
fn should_use_only_anime_categories_for_anime_search() {
    let f = Fixture::new();
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.all_tiers().count(), 2);
    let pages = tier_first_urls(&results, 0);
    assert!(pages[0].contains("&cat=3,4&"));
    assert!(pages[1].contains("&cat=3,4&"));
}

#[test]
fn should_use_mode_search_for_anime() {
    let f = Fixture::new();
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.all_tiers().count(), 2);
    let urls = all_first_urls(&results);
    assert!(urls.first().unwrap().contains("?t=tvsearch&"));
    assert!(urls.last().unwrap().contains("?t=search&"));
}

#[test]
fn should_return_subsequent_pages() {
    let f = Fixture::new();
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.all_tiers().count(), 2);
    let pages = results.all_tiers().next().unwrap();
    assert!(pages[0].url.contains("&offset=0&"));
    assert!(pages[1].url.contains("&offset=100&"));
    assert!(pages[2].url.contains("&offset=200&"));
}

#[test]
fn should_not_get_unlimited_pages() {
    let f = Fixture::new();
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.all_tiers().count(), 2);
    let pages = results.all_tiers().next().unwrap();
    assert!(pages.iter().take(500).count() < 500);
}

#[test]
fn should_use_only_absolute_numbering_for_anime_search() {
    let f = Fixture::new();
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.all_tiers().count(), 2);
    let pages = tier_first_urls(&results, 0);
    assert!(pages[0].contains("rid=10&q=100"));
    assert!(pages[1].contains("q=Monkey%20Island+100"));
}

#[test]
fn should_also_use_standard_numbering_for_anime_search() {
    let mut f = Fixture::new();
    f.settings.anime_standard_format_search = true;
    let results = f.subject().anime_episode_requests(&f.anime);
    assert_eq!(results.tier(0).len(), 4);
    let pages = tier_first_urls(&results, 0);
    assert!(pages[0].contains("rid=10&q=100"));
    assert!(pages[1].contains("rid=10&season=5&ep=4"));
    assert!(pages[2].contains("q=Monkey%20Island+100"));
    assert!(pages[3].contains("q=Monkey%20Island&season=5&ep=4"));
}

#[test]
fn should_search_by_standard_season_number() {
    let mut f = Fixture::new();
    f.settings.anime_standard_format_search = true;
    let results = f.subject().anime_season_requests(&f.anime_season);
    assert_eq!(results.tier(0).len(), 2);
    let pages = tier_first_urls(&results, 0);
    assert!(pages[0].contains("rid=10&season=3"));
    assert!(pages[1].contains("q=Monkey%20Island&season=3"));
}

#[test]
fn should_search_season_title_alias_without_the_season_parameter() {
    let mut f = Fixture::new();
    f.settings.anime_standard_format_search = true;
    f.anime_season.season_scene_titles = vec!["Monkey Island".into()];
    let results = f.subject().anime_season_requests(&f.anime_season);
    let pages = all_first_urls(&results);
    assert_eq!(pages.iter().filter(|p| p.contains("q=")).count(), 1);
    assert!(pages.iter().any(|p| p.contains("?t=search&")
        && p.contains("q=Monkey%20Island")
        && !p.contains("season=")));
}

#[test]
fn should_search_season_title_alias_when_standard_format_search_is_disabled() {
    let mut f = Fixture::new();
    f.settings.anime_standard_format_search = false;
    f.anime_season.season_scene_titles = vec!["Monkey Island".into()];
    let results = f.subject().anime_season_requests(&f.anime_season);
    let pages = all_first_urls(&results);
    assert_eq!(pages.len(), 1);
    assert!(pages
        .iter()
        .any(|p| p.contains("q=Monkey%20Island") && !p.contains("season=")));
}

#[test]
fn should_only_search_the_season_title_without_the_season_parameter() {
    let mut f = Fixture::new();
    f.settings.anime_standard_format_search = true;
    f.anime_season.base.scene_titles = vec!["Monkey Island".into(), "Monkey Island Revenge".into()];
    f.anime_season.season_scene_titles = vec!["Monkey Island Revenge".into()];
    let results = f.subject().anime_season_requests(&f.anime_season);
    let pages = all_first_urls(&results);
    assert!(pages
        .iter()
        .any(|p| p.contains("q=Monkey%20Island&season=3")));
    assert!(pages
        .iter()
        .any(|p| p.contains("q=Monkey%20Island%20Revenge") && !p.contains("season=")));
}

#[test]
fn should_not_search_by_rid_if_not_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.all_tiers().count(), 1);
    let query = first_query(&results);
    assert!(!query.contains("rid=10"));
    assert!(query.contains("q=Monkey"));
}

#[test]
fn should_search_by_rid_if_supported() {
    let f = Fixture::new();
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("rid=10"));
}

#[test]
fn should_not_search_by_tvdbid_if_not_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    let query = first_query(&results);
    assert!(!query.contains("rid=10"));
    assert!(query.contains("q=Monkey"));
}

#[test]
fn should_search_by_tvdbid_if_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("tvdbid=20"));
}

#[test]
fn should_search_by_tvmaze_if_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvmazeid", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("tvmazeid=30"));
}

#[test]
fn should_search_by_imdbid_if_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "imdbid", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("imdbid=t40"));
}

#[test]
fn should_search_by_tmdb_if_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tmdbid", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("tmdbid=50"));
}

#[test]
fn should_prefer_search_by_tvdbid_if_rid_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid", "rid", "season", "ep"]);
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    let query = first_query(&results);
    assert!(query.contains("tvdbid=20"));
    assert!(!query.contains("rid=10"));
}

#[test]
fn should_use_aggregrated_id_search_if_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid", "rid", "season", "ep"]);
    f.caps.supports_aggregate_id_search = true;
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tier(0).len(), 1);
    let query = results.tier(0)[0][0].query().to_string();
    assert!(query.contains("tvdbid=20"));
    assert!(query.contains("rid=10"));
}

#[test]
fn should_not_use_aggregrated_id_search_if_no_ids_supported() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "season", "ep"]);
    // Turns true if indexer supplies supportedParams.
    f.caps.supports_aggregate_id_search = true;
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 1);
    assert_eq!(results.tier(0).len(), 1);
    assert!(results.tier(0)[0][0].query().contains("q="));
}

#[test]
fn should_not_use_aggregrated_id_search_if_no_ids_are_known() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "rid", "season", "ep"]);
    f.caps.supports_aggregate_id_search = true;
    f.single.base.series.tv_rage_id = 0;
    let results = f.subject().single_episode_requests(&f.single);
    assert!(results.tier(0)[0][0].query().contains("q="));
}

#[test]
fn should_fallback_to_title() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "title", "tvdbid", "rid", "season", "ep"]);
    f.caps.supports_aggregate_id_search = true;
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 2);
    let query = results.tier(1)[0][0].query().to_string();
    assert!(!query.contains("tvdbid=20"));
    assert!(!query.contains("rid=10"));
    assert!(!query.contains("q="));
    assert!(query.contains("title=Monkey%20Island"));
}

#[test]
fn should_url_encode_title() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "title", "tvdbid", "rid", "season", "ep"]);
    f.caps.supports_aggregate_id_search = true;
    f.single.base.scene_titles[0] = "Elith & Little".into();
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 2);
    let query = results.tier(1)[0][0].query().to_string();
    assert!(!query.contains("tvdbid=20"));
    assert!(!query.contains("rid=10"));
    assert!(!query.contains("q="));
    assert!(query.contains("title=Elith%20%26%20Little"));
}

#[test]
fn should_fallback_to_q() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid", "rid", "season", "ep"]);
    f.caps.supports_aggregate_id_search = true;
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 2);
    let query = results.tier(1)[0][0].query().to_string();
    assert!(!query.contains("tvdbid=20"));
    assert!(!query.contains("rid=10"));
    assert!(query.contains("q="));
}

#[test]
fn should_encode_raw_title() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "season", "ep"]);
    f.caps.tv_text_search_engine = "raw".into();
    f.single.base.scene_titles[0] = "Edith & Little".into();
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 1);
    let query = results.tier(0)[0][0].query().to_string();
    assert!(query.contains("q=Edith%20%26%20Little"));
    assert!(!query.contains(" & "));
    assert!(query.contains("%26"));
}

#[test]
fn should_use_clean_title_and_encode() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "season", "ep"]);
    f.caps.tv_text_search_engine = "sphinx".into();
    f.single.base.scene_titles[0] = "Edith & Little".into();
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(results.tiers(), 1);
    let query = results.tier(0)[0][0].query().to_string();
    assert!(query.contains("q=Edith%20and%20Little"));
    assert!(query.contains("and"));
    assert!(!query.contains(" & "));
    assert!(!query.contains("%26"));
}

#[test]
fn should_allow_season_search_even_if_episode_search_is_not_allowed() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid", "season"]);
    let results = f.subject().season_requests(&f.season);
    assert_eq!(results.tier(0).len(), 1);
    assert!(first_query(&results).contains("tvdbid=20"));
}

#[test]
fn should_not_allow_season_search_if_season_param_is_not_allowed() {
    let mut f = Fixture::new();
    f.set_tv_params(&["q", "tvdbid"]);
    let results = f.subject().season_requests(&f.season);
    assert_eq!(results.tier(0).len(), 0);
}

// --- Additional coverage beyond the upstream fixture ----------------------

#[test]
fn builds_full_urls_with_api_key_and_paging() {
    let mut f = Fixture::new();
    f.settings.additional_parameters = "&extra=1".into();
    let results = f.subject().single_episode_requests(&f.single);
    assert_eq!(
        results.tier(0)[0][1].url,
        "http://127.0.0.1:1234/api?t=tvsearch&cat=1,2&extended=1&extra=1&apikey=abcd&offset=100&limit=100&rid=10&season=1&ep=2"
    );
    assert_eq!(results.tier(0)[0].len(), 30);
}

#[test]
fn page_size_zero_disables_paging() {
    let f = Fixture::new();
    let mut g = f.subject();
    g.page_size = 0;
    let results = g.recent_requests();
    let pages = results.all_tiers().next().unwrap();
    assert_eq!(pages.len(), 1);
    assert!(!pages[0].url.contains("offset="));
}

#[test]
fn season_zero_is_sent_as_00() {
    let mut f = Fixture::new();
    f.single.season_number = 0;
    let results = f.subject().single_episode_requests(&f.single);
    assert!(first_url(&results).contains("&season=00&ep=2"));
}

#[test]
fn daily_episode_uses_date_format() {
    let f = Fixture::new();
    let criteria = DailyEpisodeSearchCriteria {
        base: base(&["Daily Show"]),
        air_date: chrono::NaiveDate::from_ymd_opt(2024, 3, 7).unwrap(),
    };
    let results = f.subject().daily_episode_requests(&criteria);
    assert_eq!(results.tiers(), 2);
    assert!(first_url(&results).contains("rid=10&season=2024&ep=03/07"));
    assert!(results.tier(1)[0][0]
        .url
        .contains("q=Daily%20Show&season=2024&ep=03/07"));
}

#[test]
fn daily_season_uses_year() {
    let f = Fixture::new();
    let criteria = DailySeasonSearchCriteria {
        base: base(&["Daily Show"]),
        year: 2023,
    };
    let results = f.subject().daily_season_requests(&criteria);
    assert!(first_url(&results).contains("rid=10&season=2023"));
}

#[test]
fn search_title_mode_uses_titles_only() {
    let mut f = Fixture::new();
    f.single.base.search_mode = SearchMode::SearchTitle;
    let results = f.subject().single_episode_requests(&f.single);
    // As upstream, the (empty) fallback tier is still opened.
    assert_eq!(results.tiers(), 2);
    assert!(results.tier(1).is_empty());
    let urls = all_first_urls(&results);
    assert_eq!(urls.len(), 1);
    assert!(urls[0].contains("q=Monkey%20Island&season=1&ep=2"));
}

#[test]
fn search_id_mode_uses_ids_only() {
    let mut f = Fixture::new();
    f.single.base.search_mode = SearchMode::SearchId;
    let results = f.subject().single_episode_requests(&f.single);
    let urls = all_first_urls(&results);
    assert_eq!(urls.len(), 1);
    assert!(urls[0].contains("rid=10"));
}

#[test]
fn anime_series_single_episode_uses_anime_categories_for_ids() {
    let mut f = Fixture::new();
    f.single.base.series.series_type = SeriesType::Anime;
    let results = f.subject().single_episode_requests(&f.single);
    assert!(first_url(&results).contains("&cat=3,4&"));
    // Title fallback always uses the standard categories, as upstream.
    assert!(results.tier(1)[0][0].url.contains("&cat=1,2&"));
}

#[test]
fn special_search_uses_form_encoding() {
    let f = Fixture::new();
    let criteria = SpecialEpisodeSearchCriteria {
        base: base(&["Monkey Island"]),
        episode_query_titles: vec!["Monkey+Island+Christmas Special".into()],
    };
    let results = f.subject().special_episode_requests(&criteria);
    let url = first_url(&results);
    assert!(url.contains("?t=search&"));
    assert!(url.contains("&q=Monkey+Island+Christmas+Special"));
}

#[test]
fn recent_uses_search_with_anime_categories_without_tv_search() {
    let mut f = Fixture::new();
    f.caps.supported_tv_search_parameters = None;
    let results = f.subject().recent_requests();
    let url = first_url(&results);
    assert!(url.contains("?t=search&cat=3,4&"));
}

#[test]
fn anime_season_zero_is_not_searched() {
    let mut f = Fixture::new();
    f.anime_season.season_number = 0;
    let results = f.subject().anime_season_requests(&f.anime_season);
    assert_eq!(results.all_tiers().count(), 0);
}
