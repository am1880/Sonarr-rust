//! Port of upstream `ParserTests/ParsingServiceTests/GetEpisodesFixture.cs`.

mod parsing_support;

use std::collections::BTreeMap;

use parsing_support::*;
use sonarr_core::decision::SearchCriteria;
use sonarr_core::ids::EpisodeId;
use sonarr_core::models::{Episode, Language, ParsedEpisodeInfo, SceneMapping, Series, SeriesType};
use sonarr_parser::title::parse_title;

struct GetEpisodes {
    fx: Fixture,
    series: Series,
    episodes: Vec<Episode>,
    parsed: ParsedEpisodeInfo,
}

impl GetEpisodes {
    fn new() -> Self {
        let series = Series {
            title: "30 Stone".to_string(),
            clean_title: "stone".to_string(),
            season_type: Some("official".to_string()),
            ..nbuilder_series()
        };

        let episodes: Vec<Episode> = nbuilder_episodes(1)
            .into_iter()
            .map(|e| Episode {
                air_date: Some(air_date(0)),
                ..e
            })
            .collect();

        let parsed = ParsedEpisodeInfo {
            series_title: series.title.clone(),
            season_numbers: vec![1],
            episode_numbers: vec![1],
            absolute_episode_numbers: Vec::new(),
            languages: vec![Language::ENGLISH],
            ..Default::default()
        };

        let t = Self {
            fx: Fixture::new(),
            series,
            episodes,
            parsed,
        };
        t.given_series_found_by_title();
        t
    }

    /// Setup: `FindAllByTitle(any)` returns the series. Re-run after the
    /// test changes the series.
    fn given_series_found_by_title(&self) {
        let series = self.series.clone();
        self.fx
            .series
            .find_all_by_title
            .set(move |_| vec![series.clone()]);
    }

    fn criteria(&self) -> SearchCriteria {
        single_episode_criteria(&self.series, &self.episodes)
    }

    fn given_daily_series(&mut self) {
        self.series.series_type = SeriesType::Daily;
        self.given_series_found_by_title();
    }

    fn given_daily_parse_result(&mut self) {
        self.parsed.air_date = Some(air_date(0));
    }

    fn given_scene_numbering_series(&mut self) {
        self.series.use_scene_numbering = true;
        self.given_series_found_by_title();
    }

    fn given_absolute_numbering_series(&mut self) {
        self.parsed.absolute_episode_numbers = vec![1];
    }

    fn given_full_season(&mut self) {
        self.parsed.full_season = true;
        self.parsed.episode_numbers = Vec::new();
    }

    fn given_series_episodes(&self, episodes: Vec<Vec<Episode>>) {
        let all: Vec<Episode> = episodes.into_iter().flatten().collect();
        let series_id = self.series.id.get();
        self.fx.episodes.episodes_by_series.set(move |id| {
            if id == series_id {
                all.clone()
            } else {
                Vec::new()
            }
        });
    }

    fn given_scene_mappings(&self, mappings: BTreeMap<i32, SceneMapping>) {
        let tvdb_id = self.series.tvdb_id;
        self.fx
            .scenes
            .find_scene_mappings
            .set(move |(_, _, id, _)| {
                if id == tvdb_id {
                    mappings.clone()
                } else {
                    BTreeMap::new()
                }
            });
    }

    async fn map(&self, criteria: Option<&SearchCriteria>) -> sonarr_core::models::RemoteEpisode {
        self.fx
            .subject
            .map(
                &self.parsed,
                self.series.tvdb_id,
                self.series.tv_rage_id,
                self.series.imdb_id.as_deref(),
                criteria,
            )
            .await
            .unwrap()
    }

    async fn get_episodes(&self, scene_source: bool) -> Vec<Episode> {
        self.fx
            .subject
            .get_episodes(&self.parsed, &self.series, scene_source, None)
            .await
            .unwrap()
    }

    fn episode_calls(&self, f: impl Fn(&EpisodeCall) -> bool) -> usize {
        self.fx.episodes.calls.count(f)
    }
}

/// `GivenSeasonEpisodes(seasonNumber, count)`.
fn season_episodes(season_number: i32, count: i32) -> Vec<Episode> {
    nbuilder_episodes(count)
        .into_iter()
        .enumerate()
        .map(|(i, e)| Episode {
            id: EpisodeId::new(season_number * 100 + i as i32),
            season_number,
            ..e
        })
        .collect()
}

fn seasons(episodes: &[Episode]) -> Vec<i32> {
    episodes.iter().map(|e| e.season_number).collect()
}

fn find_episode_in_season(season: i32) -> impl Fn(&EpisodeCall) -> bool {
    move |c| matches!(c, EpisodeCall::FindEpisode(_, s, _) if *s == season)
}

fn scene_numbering_in_season(season: i32) -> impl Fn(&EpisodeCall) -> bool {
    move |c| matches!(c, EpisodeCall::FindEpisodesBySceneNumbering(_, s, _) if *s == season)
}

fn any_find_episode(c: &EpisodeCall) -> bool {
    matches!(c, EpisodeCall::FindEpisode(..))
}

fn any_find_by_air_date(part: Option<i32>) -> impl Fn(&EpisodeCall) -> bool {
    move |c| matches!(c, EpisodeCall::FindEpisodeByAirDate(_, _, p) if *p == part)
}

fn any_scene_numbering(c: &EpisodeCall) -> bool {
    matches!(c, EpisodeCall::FindEpisodesBySceneNumbering(..))
}

fn by_season(c: &EpisodeCall) -> bool {
    matches!(c, EpisodeCall::EpisodesBySeason(..))
}

fn by_scene_season(c: &EpisodeCall) -> bool {
    matches!(c, EpisodeCall::EpisodesBySceneSeason(..))
}

async fn should_match_early_daily_release_to_known_air_date(days: i64) {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    let date = air_date(days);
    t.episodes[0].air_date = Some(date.clone());
    let parsed = parse_title(&format!("30.Stone.{date}.1080p.WEB-DL.H264-Sonarr"))
        .expect("early daily release parses");

    let episode = t.episodes[0].clone();
    let series_id = t.series.id.get();
    let expected_date = date.clone();
    t.fx.episodes
        .find_episode_by_air_date
        .set(move |(id, d, part)| {
            (id == series_id && d == expected_date && part.is_none()).then(|| episode.clone())
        });

    let result =
        t.fx.subject
            .map_to_series(&parsed, &t.series)
            .await
            .unwrap();

    assert_eq!(result.episodes, vec![t.episodes[0].clone()]);
}

#[tokio::test]
async fn should_match_early_daily_release_to_known_air_date_2() {
    should_match_early_daily_release_to_known_air_date(2).await;
}

#[tokio::test]
async fn should_match_early_daily_release_to_known_air_date_7() {
    should_match_early_daily_release_to_known_air_date(7).await;
}

#[tokio::test]
async fn should_match_early_daily_release_to_known_air_date_14() {
    should_match_early_daily_release_to_known_air_date(14).await;
}

#[tokio::test]
async fn should_not_match_early_daily_release_without_matching_episode_metadata() {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    let date = air_date(7);
    let parsed = parse_title(&format!("30.Stone.{date}.1080p.WEB-DL.H264-Sonarr"))
        .expect("early daily release parses");

    let result =
        t.fx.subject
            .map_to_series(&parsed, &t.series)
            .await
            .unwrap();

    assert!(result.episodes.is_empty());
}

#[tokio::test]
async fn should_get_daily_episode_episode_when_search_criteria_is_null() {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    t.given_daily_parse_result();

    t.map(None).await;

    assert_eq!(t.episode_calls(any_find_by_air_date(None)), 1);
}

#[tokio::test]
async fn should_use_search_criteria_episode_when_it_matches_daily() {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    t.given_daily_parse_result();
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_find_by_air_date(None)), 0);
}

#[tokio::test]
async fn should_fallback_to_daily_episode_lookup_when_search_criteria_episode_doesnt_match() {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    t.parsed.air_date = Some(air_date(-5));
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_find_by_air_date(None)), 1);
}

#[tokio::test]
async fn should_get_daily_episode_episode_should_lookup_including_daily_part() {
    let mut t = GetEpisodes::new();
    t.given_daily_series();
    t.given_daily_parse_result();
    t.parsed.daily_part = Some(1);

    t.map(None).await;

    assert_eq!(t.episode_calls(any_find_by_air_date(Some(1))), 1);
}

#[tokio::test]
async fn should_use_search_criteria_episode_when_it_matches_absolute() {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_find_by_air_date(None)), 0);
}

#[tokio::test]
async fn should_use_scene_numbering_when_series_uses_scene_numbering() {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();

    t.map(None).await;

    assert_eq!(t.episode_calls(any_scene_numbering), 1);
}

#[tokio::test]
async fn should_match_search_criteria_by_scene_numbering() {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_scene_numbering), 0);
}

#[tokio::test]
async fn should_fallback_to_find_episode_when_search_criteria_match_fails_for_scene_numbering() {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    t.episodes[0].scene_episode_number = Some(10);
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_scene_numbering), 1);
}

#[tokio::test]
async fn should_find_episode() {
    let t = GetEpisodes::new();

    t.map(None).await;

    assert_eq!(t.episode_calls(any_find_episode), 1);
}

#[tokio::test]
async fn should_match_episode_with_search_criteria() {
    let t = GetEpisodes::new();
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_find_episode), 0);
}

#[tokio::test]
async fn should_fallback_to_find_episode_when_search_criteria_match_fails() {
    let mut t = GetEpisodes::new();
    t.episodes[0].episode_number = 10;
    let criteria = t.criteria();

    t.map(Some(&criteria)).await;

    assert_eq!(t.episode_calls(any_find_episode), 1);
}

#[tokio::test]
async fn should_look_for_episode_in_season_zero_if_absolute_special() {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    t.parsed.special = true;

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(0)), 0);
    assert_eq!(t.episode_calls(find_episode_in_season(0)), 1);
}

fn given_scene_season_number(t: &GetEpisodes, season: i32) {
    let series_title = t.parsed.series_title.clone();
    t.fx.scenes
        .get_scene_season_number
        .set(move |(s, _)| (s == series_title).then_some(season));
}

fn given_scene_numbering_result(t: &GetEpisodes, season: i32, episodes: Vec<Episode>) {
    t.fx.episodes
        .find_episodes_by_scene_numbering
        .set(move |(_, s, _)| {
            if s == season {
                episodes.clone()
            } else {
                Vec::new()
            }
        });
}

async fn should_use_scene_numbering_when_scene_season_number_has_value(season: i32) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    given_scene_season_number(&t, season);
    given_scene_numbering_result(&t, season, Vec::new());

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 1);
}

#[tokio::test]
async fn should_use_scene_numbering_when_scene_season_number_has_value_0() {
    should_use_scene_numbering_when_scene_season_number_has_value(0).await;
}

#[tokio::test]
async fn should_use_scene_numbering_when_scene_season_number_has_value_1() {
    should_use_scene_numbering_when_scene_season_number_has_value(1).await;
}

#[tokio::test]
async fn should_use_scene_numbering_when_scene_season_number_has_value_2() {
    should_use_scene_numbering_when_scene_season_number_has_value(2).await;
}

async fn should_find_episode_by_season_and_scene_absolute_episode_number(season: i32) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    given_scene_season_number(&t, season);
    given_scene_numbering_result(&t, season, vec![t.episodes[0].clone()]);

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 0);
}

#[tokio::test]
async fn should_find_episode_by_season_and_scene_absolute_episode_number_0() {
    should_find_episode_by_season_and_scene_absolute_episode_number(0).await;
}

#[tokio::test]
async fn should_find_episode_by_season_and_scene_absolute_episode_number_1() {
    should_find_episode_by_season_and_scene_absolute_episode_number(1).await;
}

#[tokio::test]
async fn should_find_episode_by_season_and_scene_absolute_episode_number_2() {
    should_find_episode_by_season_and_scene_absolute_episode_number(2).await;
}

async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher(
    season: i32,
) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    t.parsed.season_numbers = vec![season];
    t.parsed.episode_numbers = Vec::new();
    given_scene_numbering_result(&t, season, vec![t.episodes[0].clone()]);

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 0);
}

#[tokio::test]
async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_2(
) {
    should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher(2)
        .await;
}

#[tokio::test]
async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_20(
) {
    should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher(20)
        .await;
}

async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_scene_season_number_lookup_failed(
    season: i32,
) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    t.parsed.season_numbers = vec![season];
    t.parsed.episode_numbers = Vec::new();
    given_scene_numbering_result(&t, season, Vec::new());
    let episode = t.episodes[0].clone();
    t.fx.episodes
        .find_episode
        .set(move |(_, s, _)| (s == season).then(|| episode.clone()));

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 1);
}

#[tokio::test]
async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_scene_season_number_lookup_failed_2(
) {
    should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_scene_season_number_lookup_failed(2).await;
}

#[tokio::test]
async fn should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_scene_season_number_lookup_failed_20(
) {
    should_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_scene_season_number_lookup_failed(20).await;
}

async fn should_not_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_a_episode_number_was_parsed(
    season: i32,
) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    t.parsed.season_numbers = vec![season];
    t.parsed.episode_numbers = vec![1];
    let episode = t.episodes[0].clone();
    t.fx.episodes
        .find_episodes_by_scene_absolute
        .set(move |_| vec![episode.clone()]);

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 0);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 0);
}

#[tokio::test]
async fn should_not_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_a_episode_number_was_parsed_2(
) {
    should_not_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_a_episode_number_was_parsed(2).await;
}

#[tokio::test]
async fn should_not_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_a_episode_number_was_parsed_20(
) {
    should_not_find_episode_by_parsed_season_and_absolute_episode_number_when_season_number_is_2_or_higher_and_a_episode_number_was_parsed(20).await;
}

async fn should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results(
    season: i32,
) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    given_scene_season_number(&t, season);
    given_scene_numbering_result(&t, season, nbuilder_episodes(5));

    let result = t.get_episodes(true).await;

    assert_eq!(result.len(), 5);
    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 0);
}

#[tokio::test]
async fn should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results_0() {
    should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results(0).await;
}

#[tokio::test]
async fn should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results_1() {
    should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results(1).await;
}

#[tokio::test]
async fn should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results_2() {
    should_return_episodes_when_scene_absolute_episode_number_returns_multiple_results(2).await;
}

async fn should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results(
    season: i32,
) {
    let mut t = GetEpisodes::new();
    t.given_absolute_numbering_series();
    given_scene_season_number(&t, season);
    given_scene_numbering_result(&t, season, Vec::new());

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(scene_numbering_in_season(season)), 1);
    assert_eq!(t.episode_calls(find_episode_in_season(season)), 1);
}

#[tokio::test]
async fn should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results_0(
) {
    should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results(0).await;
}

#[tokio::test]
async fn should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results_1(
) {
    should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results(1).await;
}

#[tokio::test]
async fn should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results_2(
) {
    should_find_episode_by_season_and_absolute_episode_number_when_scene_absolute_episode_number_returns_no_results(2).await;
}

fn find_episode_exact(series_id: i32, season: i32, episode: i32) -> impl Fn(&EpisodeCall) -> bool {
    move |c| *c == EpisodeCall::FindEpisode(series_id, season, episode)
}

#[tokio::test]
async fn should_use_tvdb_season_number_when_available_and_a_scene_source() {
    let t = GetEpisodes::new();
    let tvdb_season = 5;
    t.fx.scenes.find_scene_mapping.set(move |_| {
        Some(SceneMapping {
            scene_season_number: Some(1),
            season_number: Some(tvdb_season),
            ..Default::default()
        })
    });

    t.get_episodes(true).await;

    let id = t.series.id.get();
    assert_eq!(t.episode_calls(find_episode_exact(id, 1, 1)), 0);
    assert_eq!(t.episode_calls(find_episode_exact(id, tvdb_season, 1)), 1);
}

#[tokio::test]
async fn should_not_use_tvdb_season_number_when_available_for_a_different_season_and_a_scene_source(
) {
    let t = GetEpisodes::new();
    let tvdb_season = 5;
    t.fx.scenes.find_scene_mapping.set(move |_| {
        Some(SceneMapping {
            scene_season_number: Some(101),
            season_number: Some(tvdb_season),
            ..Default::default()
        })
    });

    t.get_episodes(true).await;

    let id = t.series.id.get();
    assert_eq!(t.episode_calls(find_episode_exact(id, tvdb_season, 1)), 0);
    assert_eq!(t.episode_calls(find_episode_exact(id, 1, 1)), 1);
}

#[tokio::test]
async fn should_not_use_tvdb_season_when_not_a_scene_source() {
    let t = GetEpisodes::new();
    let tvdb_season = 5;

    t.get_episodes(false).await;

    let id = t.series.id.get();
    assert_eq!(t.episode_calls(find_episode_exact(id, tvdb_season, 1)), 0);
    assert_eq!(t.episode_calls(find_episode_exact(id, 1, 1)), 1);
}

#[tokio::test]
async fn should_not_use_tvdb_season_when_tvdb_season_number_is_less_than_zero() {
    let t = GetEpisodes::new();
    let tvdb_season = -1;
    let series_title = t.parsed.series_title.clone();
    t.fx.scenes.find_scene_mapping.set(move |(s, _, _)| {
        (s == series_title).then(|| SceneMapping {
            season_number: Some(tvdb_season),
            scene_season_number: Some(1),
            ..Default::default()
        })
    });

    t.get_episodes(true).await;

    let id = t.series.id.get();
    assert_eq!(t.episode_calls(find_episode_exact(id, tvdb_season, 1)), 0);
    assert_eq!(t.episode_calls(find_episode_exact(id, 1, 1)), 1);
}

#[tokio::test]
async fn should_lookup_full_season_by_season_number_if_series_does_not_use_scene_numbering() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    let episodes = t.episodes.clone();
    t.fx.episodes
        .episodes_by_season
        .set(move |(_, s)| if s == 1 { episodes.clone() } else { Vec::new() });

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(by_season), 1);
    assert_eq!(t.episode_calls(by_scene_season), 0);
}

#[tokio::test]
async fn should_lookup_full_season_by_scene_season_number_if_series_uses_scene_numbering() {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    t.given_full_season();
    let episodes = t.episodes.clone();
    t.fx.episodes
        .episodes_by_scene_season
        .set(move |(_, s)| if s == 1 { episodes.clone() } else { Vec::new() });

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(by_season), 0);
    assert_eq!(t.episode_calls(by_scene_season), 1);
}

#[tokio::test]
async fn should_fallback_to_lookup_full_season_by_season_number_if_series_uses_scene_numbering_and_no_epsiodes_are_found_by_scene_season_number(
) {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    t.given_full_season();
    let episodes = t.episodes.clone();
    t.fx.episodes
        .episodes_by_season
        .set(move |(_, s)| if s == 1 { episodes.clone() } else { Vec::new() });

    t.get_episodes(true).await;

    assert_eq!(t.episode_calls(by_season), 1);
    assert_eq!(t.episode_calls(by_scene_season), 1);
}

#[tokio::test]
async fn should_lookup_every_season_in_a_multi_season_pack() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2, 3];
    t.given_series_episodes(vec![
        season_episodes(1, 2),
        season_episodes(2, 3),
        season_episodes(3, 1),
        season_episodes(4, 2),
    ]);

    let result = t.get_episodes(true).await;

    assert_eq!(seasons(&result), vec![1, 1, 2, 2, 2, 3]);
    let id = t.series.id.get();
    assert_eq!(
        t.episode_calls(|c| *c == EpisodeCall::EpisodesBySeries(id)),
        1
    );
    assert_eq!(t.episode_calls(by_season), 0);
    assert_eq!(t.episode_calls(by_scene_season), 0);
}

#[tokio::test]
async fn should_skip_seasons_missing_from_the_series_in_a_multi_season_pack() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.given_series_episodes(vec![season_episodes(1, 2)]);

    let result = t.get_episodes(true).await;

    assert_eq!(result.len(), 2);
}

fn with_scene_season(episodes: Vec<Episode>, scene_season: i32) -> Vec<Episode> {
    episodes
        .into_iter()
        .map(|e| Episode {
            scene_season_number: Some(scene_season),
            ..e
        })
        .collect()
}

#[tokio::test]
async fn should_lookup_every_season_of_a_multi_season_pack_by_scene_season_if_series_uses_scene_numbering(
) {
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.given_series_episodes(vec![
        with_scene_season(season_episodes(1, 2), 1),
        with_scene_season(season_episodes(2, 2), 1),
        with_scene_season(season_episodes(3, 2), 2),
    ]);

    let result = t.get_episodes(true).await;

    assert_eq!(seasons(&result), vec![1, 1, 2, 2, 3, 3]);
}

#[tokio::test]
async fn should_fall_back_to_season_number_for_multi_season_pack_if_no_episodes_match_scene_season()
{
    let mut t = GetEpisodes::new();
    t.given_scene_numbering_series();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.given_series_episodes(vec![
        with_scene_season(season_episodes(1, 2), 1),
        season_episodes(2, 2),
    ]);

    let result = t.get_episodes(true).await;

    assert_eq!(seasons(&result), vec![1, 1, 2, 2]);
}

#[tokio::test]
async fn should_map_each_season_of_a_multi_season_pack_with_its_own_scene_mapping() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.given_scene_mappings(BTreeMap::from([(
        2,
        SceneMapping {
            tvdb_id: t.series.tvdb_id,
            scene_season_number: Some(2),
            season_number: Some(5),
            ..Default::default()
        },
    )]));
    t.given_series_episodes(vec![
        season_episodes(1, 2),
        season_episodes(2, 2),
        season_episodes(5, 2),
    ]);

    let result = t.get_episodes(true).await;

    assert_eq!(seasons(&result), vec![1, 1, 5, 5]);
    let expected = SceneCall::FindSceneMappings(
        t.parsed.series_title.clone(),
        t.parsed.release_title.clone(),
        t.series.tvdb_id,
        t.parsed.season_numbers.clone(),
    );
    assert_eq!(t.fx.scenes.calls.count(|c| *c == expected), 1);
}

#[tokio::test]
async fn should_not_apply_scene_mapping_to_multi_season_pack_if_not_scene_source() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.given_series_episodes(vec![season_episodes(1, 2), season_episodes(2, 2)]);

    let result = t.get_episodes(false).await;

    assert_eq!(seasons(&result), vec![1, 1, 2, 2]);
    assert_eq!(
        t.fx.scenes
            .calls
            .count(|c| matches!(c, SceneCall::FindSceneMappings(..))),
        0
    );
}

#[tokio::test]
async fn should_not_return_duplicate_episodes_when_seasons_of_a_multi_season_pack_map_to_the_same_season(
) {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    let tvdb_id = t.series.tvdb_id;
    t.given_scene_mappings(BTreeMap::from([
        (
            1,
            SceneMapping {
                tvdb_id,
                scene_season_number: Some(1),
                season_number: Some(3),
                ..Default::default()
            },
        ),
        (
            2,
            SceneMapping {
                tvdb_id,
                scene_season_number: Some(2),
                season_number: Some(3),
                ..Default::default()
            },
        ),
    ]));
    t.given_series_episodes(vec![season_episodes(3, 2)]);

    let result = t.get_episodes(true).await;

    assert_eq!(result.len(), 2);
}

#[tokio::test]
async fn should_map_every_season_of_a_multi_season_pack_with_season_title() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    t.parsed.is_season_title = true;
    let mapping = SceneMapping {
        tvdb_id: t.series.tvdb_id,
        scene_season_number: Some(1),
        season_number: Some(1),
        ..Default::default()
    };
    t.given_scene_mappings(BTreeMap::from([(1, mapping.clone()), (2, mapping)]));
    t.given_series_episodes(vec![season_episodes(1, 2), season_episodes(2, 2)]);

    let result = t.get_episodes(true).await;

    assert_eq!(seasons(&result), vec![1, 1, 2, 2]);
}

#[tokio::test]
async fn should_only_use_first_season_to_find_scene_mapping_of_a_multi_season_pack() {
    let mut t = GetEpisodes::new();
    t.given_full_season();
    t.parsed.season_numbers = vec![1, 2];
    let tvdb_id = t.series.tvdb_id + 1;
    t.fx.scenes.find_scene_mapping.set(move |(_, _, s)| {
        (s == 2).then(|| SceneMapping {
            tvdb_id,
            scene_season_number: Some(2),
            season_number: Some(2),
            ..Default::default()
        })
    });

    let result = t.map(None).await;

    assert!(result.scene_mapping.is_none());
    assert_eq!(
        t.fx.scenes
            .calls
            .count(|c| matches!(c, SceneCall::FindSceneMapping(_, _, 2))),
        0
    );
}

#[tokio::test]
async fn should_only_use_first_season_to_find_tvdb_id_of_a_multi_season_pack() {
    let t = GetEpisodes::new();
    let tvdb_id = t.series.tvdb_id + 1;
    t.fx.scenes
        .find_tvdb_id
        .set(move |(_, _, s)| (s == 2).then_some(tvdb_id));

    let result =
        t.fx.subject
            .get_series("30.Stone.S01-S02.1080p.BluRay.x264-RlsGrp")
            .await
            .unwrap();

    assert_eq!(result.as_ref(), Some(&t.series));
    assert_eq!(
        t.fx.scenes
            .calls
            .count(|c| matches!(c, SceneCall::FindTvdbId(_, _, 2))),
        0
    );
    assert_eq!(
        t.fx.series
            .calls
            .count(|c| matches!(c, SeriesCall::FindByTvdbId(_))),
        0
    );
}

const SPECIAL_RELEASE: &str =
    "Series.Title.S01E00.My.Special.Episode.1080p.AMZN.WEB-DL.DDP5.1.H264-TEPES";

#[tokio::test]
async fn should_use_season_zero_when_looking_up_is_partial_special_episode_found_by_title() {
    let mut t = GetEpisodes::new();
    t.series.use_scene_numbering = false;
    t.given_series_found_by_title();
    t.parsed.season_numbers = vec![1];
    t.parsed.episode_numbers = vec![0];
    t.parsed.release_title = SPECIAL_RELEASE.to_string();

    let tvdb_id = t.series.tvdb_id;
    t.fx.episodes
        .find_episode_by_title
        .set(move |(id, season, title)| {
            (id == tvdb_id && season == 0 && title == SPECIAL_RELEASE).then(|| Episode {
                season_number: 0,
                episode_number: 1,
                ..nbuilder_episode(1)
            })
        });

    t.map(None).await;

    assert_eq!(t.episode_calls(find_episode_exact(tvdb_id, 0, 1)), 1);
}

#[tokio::test]
async fn should_use_original_parse_result_when_special_episode_lookup_by_title_fails() {
    let mut t = GetEpisodes::new();
    t.series.use_scene_numbering = false;
    t.given_series_found_by_title();
    t.parsed.season_numbers = vec![1];
    t.parsed.episode_numbers = vec![0];
    t.parsed.release_title = SPECIAL_RELEASE.to_string();

    t.map(None).await;

    let tvdb_id = t.series.tvdb_id;
    assert_eq!(t.episode_calls(find_episode_exact(tvdb_id, 1, 0)), 1);
}
