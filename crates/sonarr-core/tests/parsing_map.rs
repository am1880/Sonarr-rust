//! Port of upstream `ParserTests/ParsingServiceTests/MapFixture.cs`.

mod parsing_support;

use parsing_support::*;
use sonarr_core::ids::SeriesId;
use sonarr_core::models::{
    Episode, Language, ParsedEpisodeInfo, SceneMapping, Series, SeriesMatchType, SeriesTitleInfo,
};

struct Map {
    fx: Fixture,
    series: Series,
    episodes: Vec<Episode>,
    parsed: ParsedEpisodeInfo,
}

impl Map {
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
            series_title_info: SeriesTitleInfo::default(),
            season_numbers: vec![1],
            episode_numbers: vec![1],
            languages: vec![Language::ENGLISH],
            ..Default::default()
        };

        Self {
            fx: Fixture::new(),
            series,
            episodes,
            parsed,
        }
    }

    fn criteria(&self) -> sonarr_core::decision::SearchCriteria {
        single_episode_criteria(&self.series, &self.episodes)
    }

    fn given_match_by_series_title(&self) {
        let series = self.series.clone();
        self.fx
            .series
            .find_all_by_title
            .set(move |_| vec![series.clone()]);
    }

    fn given_match_by_tvdb_id(&self) {
        let series = self.series.clone();
        self.fx
            .series
            .find_by_tvdb_id
            .set(move |_| Some(series.clone()));
    }

    fn given_match_by_tv_rage_id(&self) {
        let series = self.series.clone();
        self.fx
            .series
            .find_by_tv_rage_id
            .set(move |_| vec![series.clone()]);
    }

    fn given_parse_result_series_doesnt_match_search_criteria(&mut self) {
        self.parsed.series_title = "Another Name".to_string();
    }

    fn series_calls(&self, f: impl Fn(&SeriesCall) -> bool) -> usize {
        self.fx.series.calls.count(f)
    }
}

fn find_all_by_title(c: &SeriesCall) -> bool {
    matches!(c, SeriesCall::FindAllByTitle(_))
}

fn find_by_tvdb_id(c: &SeriesCall) -> bool {
    matches!(c, SeriesCall::FindByTvdbId(_))
}

fn find_by_tv_rage_id(c: &SeriesCall) -> bool {
    matches!(c, SeriesCall::FindByTvRageId(_))
}

fn find_by_imdb_id(c: &SeriesCall) -> bool {
    matches!(c, SeriesCall::FindByImdbId(_))
}

#[tokio::test]
async fn should_lookup_series_by_name() {
    let t = Map::new();
    t.given_match_by_series_title();

    t.fx.subject
        .map(
            &t.parsed,
            t.series.tvdb_id,
            t.series.tv_rage_id,
            t.series.imdb_id.as_deref(),
            None,
        )
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_all_by_title), 1);
}

#[tokio::test]
async fn should_use_tvdbid_when_series_title_lookup_fails() {
    let t = Map::new();
    t.given_match_by_tvdb_id();

    t.fx.subject
        .map(
            &t.parsed,
            t.series.tvdb_id,
            t.series.tv_rage_id,
            t.series.imdb_id.as_deref(),
            None,
        )
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_tvdb_id), 1);
}

#[tokio::test]
async fn should_use_tvrageid_when_series_title_lookup_fails() {
    let t = Map::new();
    t.given_match_by_tv_rage_id();

    t.fx.subject
        .map(&t.parsed, 0, t.series.tv_rage_id, None, None)
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_tv_rage_id), 1);
}

#[tokio::test]
async fn should_not_use_tvrageid_when_scene_naming_exception_exists() {
    let t = Map::new();
    t.given_match_by_tv_rage_id();
    t.fx.scenes.find_scene_mapping.set(|_| {
        Some(SceneMapping {
            tvdb_id: 10,
            ..Default::default()
        })
    });

    let result =
        t.fx.subject
            .map(
                &t.parsed,
                t.series.tvdb_id,
                t.series.tv_rage_id,
                t.series.imdb_id.as_deref(),
                None,
            )
            .await
            .unwrap();

    assert_eq!(t.series_calls(find_by_tv_rage_id), 0);
    assert!(result.series.is_none());
}

#[tokio::test]
async fn should_use_search_criteria_series_title() {
    let t = Map::new();
    t.given_match_by_series_title();
    let criteria = t.criteria();

    t.fx.subject
        .map(
            &t.parsed,
            t.series.tvdb_id,
            t.series.tv_rage_id,
            t.series.imdb_id.as_deref(),
            Some(&criteria),
        )
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_all_by_title), 0);
}

#[tokio::test]
async fn should_find_by_title_when_search_criteria_matching_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 10, 10, None, Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_all_by_title), 1);
}

#[tokio::test]
async fn should_find_by_title_using_year_when_find_by_title_matching_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    t.parsed.series_title_info = SeriesTitleInfo {
        title: "Series Title 2017".to_string(),
        title_without_year: "Series Title".to_string(),
        year: 2017,
        ..Default::default()
    };
    let series = t.series.clone();
    t.fx.series
        .find_all_by_title_and_year
        .set(move |(title, year)| {
            if title == "Series Title" && year == 2017 {
                vec![series.clone()]
            } else {
                Vec::new()
            }
        });
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 10, 10, None, Some(&criteria))
        .await
        .unwrap();

    assert_eq!(
        t.series_calls(|c| matches!(c, SeriesCall::FindAllByTitleAndYear(..))),
        1
    );
}

#[tokio::test]
async fn should_find_by_tvdb_id_when_search_criteria_and_find_by_title_matching_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 10, 10, None, Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_tvdb_id), 1);
}

#[tokio::test]
async fn should_find_by_tv_rage_id_when_search_criteria_and_find_by_title_matching_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 0, 10, None, Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_tv_rage_id), 1);
}

#[tokio::test]
async fn should_not_find_by_tv_rage_id_when_search_criteria_and_find_by_title_matching_fails_and_tvdb_id_is_specified(
) {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 10, 10, None, Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_tv_rage_id), 0);
}

#[tokio::test]
async fn should_find_by_imdb_id_when_search_criteria_and_find_by_title_matching_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 0, 0, Some("tt12345"), Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_imdb_id), 1);
}

#[tokio::test]
async fn should_not_find_by_imdb_id_when_search_criteria_and_find_by_title_matching_fails_and_tvdb_id_is_specified(
) {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(&t.parsed, 10, 10, Some("tt12345"), Some(&criteria))
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_by_imdb_id), 0);
}

#[tokio::test]
async fn should_use_tvdbid_matching_when_alias_is_found() {
    let t = Map::new();
    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes.find_tvdb_id.set(move |_| Some(tvdb_id));
    let criteria = t.criteria();

    t.fx.subject
        .map(
            &t.parsed,
            t.series.tvdb_id,
            t.series.tv_rage_id,
            t.series.imdb_id.as_deref(),
            Some(&criteria),
        )
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_all_by_title), 0);
}

#[tokio::test]
async fn should_use_tvrageid_match_from_search_criteria_when_title_match_fails() {
    let mut t = Map::new();
    t.given_parse_result_series_doesnt_match_search_criteria();
    let criteria = t.criteria();

    t.fx.subject
        .map(
            &t.parsed,
            t.series.tvdb_id,
            t.series.tv_rage_id,
            t.series.imdb_id.as_deref(),
            Some(&criteria),
        )
        .await
        .unwrap();

    assert_eq!(t.series_calls(find_all_by_title), 0);
}

fn given_xem_mapping(t: &Map, season: i32) -> SceneMapping {
    let mapping = SceneMapping {
        kind: Some("XemService".to_string()),
        scene_season_number: Some(2),
        ..Default::default()
    };
    let returned = mapping.clone();
    let series_title = t.parsed.series_title.clone();
    let release_title = t.parsed.release_title.clone();
    t.fx.scenes.find_scene_mapping.set(move |(s, r, n)| {
        (s == series_title && r == release_title && n == season).then(|| returned.clone())
    });
    mapping
}

#[tokio::test]
async fn should_use_scene_season_number_from_xem_mapping_if_alias_matches_a_specific_season_number()
{
    let mut t = Map::new();
    t.parsed.season_numbers = vec![1];
    let mapping = given_xem_mapping(&t, 1);

    let result =
        t.fx.subject
            .map_to_series(&t.parsed, &t.series)
            .await
            .unwrap();

    assert_eq!(result.mapped_season_number, mapping.scene_season_number);
}

#[tokio::test]
async fn should_not_use_scene_season_number_from_xem_mapping_if_alias_matches_a_specific_season_number_but_did_not_parse_season_1(
) {
    let mut t = Map::new();
    t.parsed.season_numbers = vec![2];
    let mapping = given_xem_mapping(&t, 2);

    let result =
        t.fx.subject
            .map_to_series(&t.parsed, &t.series)
            .await
            .unwrap();

    assert_eq!(result.mapped_season_number, mapping.scene_season_number);
}

#[tokio::test]
async fn should_use_tvdbid_matching_when_alias_without_year_is_found() {
    let mut t = Map::new();
    let alias = "Series Alias";
    t.parsed.series_title = format!("{alias} {}", t.series.year);
    t.parsed.series_title_info.title_without_year = alias.to_string();
    t.parsed.series_title_info.year = t.series.year;

    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes
        .find_tvdb_id
        .set(move |(title, _, _)| (title == alias).then_some(tvdb_id));
    let series = t.series.clone();
    let series_id = t.series.id.get();
    t.fx.series
        .find_by_tvdb_id
        .set(move |id| (id == series_id).then(|| series.clone()));

    let result =
        t.fx.subject
            .map(
                &t.parsed,
                t.series.tvdb_id,
                t.series.tv_rage_id,
                t.series.imdb_id.as_deref(),
                None,
            )
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
    assert_eq!(t.series_calls(find_by_tvdb_id), 1);
}

#[tokio::test]
async fn should_not_use_tvdbid_matching_when_alias_without_year_is_found_with_wrong_year() {
    let mut t = Map::new();
    let alias = "Series Alias";
    t.parsed.series_title = format!("{alias} {}", t.series.year);
    t.parsed.series_title_info.title_without_year = alias.to_string();
    t.parsed.series_title_info.year = t.series.year + 1;

    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes
        .find_tvdb_id
        .set(move |(title, _, _)| (title == alias).then_some(tvdb_id));
    let series = t.series.clone();
    let series_id = t.series.id.get();
    t.fx.series
        .find_by_tvdb_id
        .set(move |id| (id == series_id).then(|| series.clone()));

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, Some(""), None)
            .await
            .unwrap();

    assert!(result.series.is_none());
    assert_eq!(t.series_calls(find_by_tvdb_id), 1);
}

#[tokio::test]
async fn should_use_year_when_looking_up_by_all_titles_in_release_title() {
    let mut t = Map::new();
    let alias = "Series Alias";
    let title = "Series Title";
    t.parsed.series_title = format!("Series Title AKA Series Alias {}", t.series.year);
    t.parsed.series_title_info.all_titles = vec![title.to_string(), alias.to_string()];
    t.parsed.series_title_info.year = t.series.year;

    let series = t.series.clone();
    let year = t.series.year;
    t.fx.series.find_all_by_title_and_year.set(move |(t, y)| {
        if t == title && y == year {
            vec![series.clone()]
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, Some(""), None)
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
}

#[tokio::test]
async fn should_use_title_with_year_when_looking_up_by_all_titles_in_release_title() {
    let mut t = Map::new();
    let alias = "Series Alias";
    let title = "Series Title";
    t.parsed.series_title = format!("Series Title AKA Series Alias {}", t.series.year);
    t.parsed.series_title_info.all_titles = vec![title.to_string(), alias.to_string()];
    t.parsed.series_title_info.year = t.series.year;

    let series = t.series.clone();
    let expected = format!("{title} {}", t.series.year);
    t.fx.series.find_all_by_title.set(move |t| {
        if t == expected {
            vec![series.clone()]
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, Some(""), None)
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
}

#[tokio::test]
async fn should_not_have_a_mapped_season_number_when_the_scene_mapping_has_no_season() {
    let mut t = Map::new();
    t.given_match_by_series_title();
    t.parsed.season_numbers = Vec::new();
    t.parsed.is_season_title = true;
    t.parsed.episode_numbers = Vec::new();
    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes.find_scene_mapping.set(move |_| {
        Some(SceneMapping {
            tvdb_id,
            ..Default::default()
        })
    });

    let result =
        t.fx.subject
            .map(
                &t.parsed,
                t.series.tvdb_id,
                t.series.tv_rage_id,
                t.series.imdb_id.as_deref(),
                None,
            )
            .await
            .unwrap();

    assert_eq!(result.mapped_season_number, None);
}

#[tokio::test]
async fn should_ignore_scene_mapping_for_multi_season_pack_when_series_uses_non_official_season_order(
) {
    let mut t = Map::new();
    t.series.season_type = Some("dvd".to_string());
    t.given_match_by_tvdb_id();
    t.parsed.season_numbers = vec![1, 2];
    t.parsed.episode_numbers = Vec::new();
    t.parsed.full_season = true;

    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes.find_scene_mapping.set(move |_| {
        Some(SceneMapping {
            tvdb_id,
            scene_season_number: Some(1),
            season_number: Some(3),
            ..Default::default()
        })
    });
    let series_id = t.series.id.get();
    t.fx.episodes.episodes_by_series.set(move |id| {
        if id != series_id {
            return Vec::new();
        }
        (1..=3)
            .map(|n| Episode {
                id: n.into(),
                season_number: n,
                ..Default::default()
            })
            .collect()
    });

    let result =
        t.fx.subject
            .map(
                &t.parsed,
                t.series.tvdb_id,
                t.series.tv_rage_id,
                t.series.imdb_id.as_deref(),
                None,
            )
            .await
            .unwrap();

    assert_eq!(result.mapped_season_number, Some(1));
    assert!(result.scene_mapping.is_none());
    assert_eq!(
        result
            .episodes
            .iter()
            .map(|e| e.season_number)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        t.fx.scenes
            .calls
            .count(|c| matches!(c, SceneCall::FindSceneMappings(..))),
        0
    );
}

#[tokio::test]
async fn should_not_apply_xem_mapping_of_later_season_to_first_season_of_multi_season_pack() {
    let mut t = Map::new();
    t.given_match_by_tvdb_id();
    t.parsed.season_numbers = vec![1, 2];
    t.parsed.episode_numbers = Vec::new();
    t.parsed.full_season = true;

    let tvdb_id = t.series.tvdb_id;
    t.fx.scenes.find_scene_mapping.set(move |(_, _, season)| {
        (season == 2).then(|| SceneMapping {
            tvdb_id,
            kind: Some("XemService".to_string()),
            scene_season_number: Some(2),
            season_number: Some(2),
            ..Default::default()
        })
    });

    let result =
        t.fx.subject
            .map(
                &t.parsed,
                t.series.tvdb_id,
                t.series.tv_rage_id,
                t.series.imdb_id.as_deref(),
                None,
            )
            .await
            .unwrap();

    assert_eq!(result.mapped_season_number, Some(1));
    assert!(result.scene_mapping.is_none());
}

#[tokio::test]
async fn should_report_ambiguous_series_when_title_matches_multiple_series() {
    let t = Map::new();
    let other = Series {
        id: SeriesId::new(2),
        ..nbuilder_series()
    };
    let both = vec![t.series.clone(), other.clone()];
    t.fx.series.find_all_by_title.set(move |_| both.clone());

    let result = t.fx.subject.map(&t.parsed, 0, 0, None, None).await.unwrap();

    assert!(result.series.is_none());
    assert_eq!(result.ambiguous_series, vec![t.series.clone(), other]);
}

#[tokio::test]
async fn should_match_by_id_when_title_matches_multiple_series() {
    let mut t = Map::new();
    let other = Series {
        id: SeriesId::new(2),
        ..nbuilder_series()
    };
    t.series.tvdb_id = 81189;
    let both = vec![t.series.clone(), other];
    t.fx.series.find_all_by_title.set(move |_| both.clone());
    let series = t.series.clone();
    t.fx.series
        .find_by_tvdb_id
        .set(move |id| (id == 81189).then(|| series.clone()));

    let result =
        t.fx.subject
            .map(&t.parsed, 81189, 0, None, None)
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
    assert_eq!(result.series_match_type, SeriesMatchType::Id);
}

#[tokio::test]
async fn should_select_series_by_title_when_multiple_series_share_an_imdb_id() {
    let mut t = Map::new();
    let other = Series {
        id: SeriesId::new(2),
        clean_title: "otherseries".to_string(),
        ..nbuilder_series()
    };
    t.series.clean_title = "30stone".to_string();
    let both = vec![other, t.series.clone()];
    t.fx.series.find_by_imdb_id.set(move |id| {
        if id == "tt0496424" {
            both.clone()
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, Some("tt0496424"), None)
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
}

fn two_unrelated_series() -> (Series, Series) {
    (
        Series {
            id: SeriesId::new(2),
            clean_title: "seriesa".to_string(),
            ..nbuilder_series()
        },
        Series {
            id: SeriesId::new(3),
            clean_title: "seriesb".to_string(),
            ..nbuilder_series()
        },
    )
}

#[tokio::test]
async fn should_report_ambiguous_series_when_multiple_series_share_an_imdb_id_and_title_does_not_match(
) {
    let t = Map::new();
    let (series, other) = two_unrelated_series();
    let both = vec![series.clone(), other.clone()];
    t.fx.series.find_by_imdb_id.set(move |id| {
        if id == "tt0496424" {
            both.clone()
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, Some("tt0496424"), None)
            .await
            .unwrap();

    assert!(result.series.is_none());
    assert_eq!(result.ambiguous_series, vec![series, other]);
}

#[tokio::test]
async fn should_report_ambiguous_series_when_multiple_series_share_a_tvrage_id_and_title_does_not_match(
) {
    let t = Map::new();
    let (series, other) = two_unrelated_series();
    let both = vec![series.clone(), other.clone()];
    t.fx.series.find_by_tv_rage_id.set(move |id| {
        if id == 12345 {
            both.clone()
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 12345, None, None)
            .await
            .unwrap();

    assert!(result.series.is_none());
    assert_eq!(result.ambiguous_series, vec![series, other]);
}

// Not in upstream's fixture: `Map(parsedEpisodeInfo, seriesId, episodeIds)`.
#[tokio::test]
async fn should_map_to_series_and_episodes_by_id() {
    let t = Map::new();
    let series = t.series.clone();
    t.fx.series
        .get_series
        .set(move |id| (id == 1).then(|| series.clone()));
    let episodes = t.episodes.clone();
    t.fx.episodes.episodes_by_ids.set(move |ids| {
        if ids == vec![1] {
            episodes.clone()
        } else {
            Vec::new()
        }
    });

    let result =
        t.fx.subject
            .map_to_episodes(&t.parsed, SeriesId::new(1), &[1.into()])
            .await
            .unwrap();

    assert_eq!(result.series.as_ref(), Some(&t.series));
    assert_eq!(result.episodes, t.episodes);
    assert_eq!(result.parsed_episode_info, t.parsed);
}

// Not in upstream's fixture: a requested episode is flagged.
#[tokio::test]
async fn should_flag_requested_episodes_from_search_criteria() {
    let t = Map::new();
    t.given_match_by_series_title();
    let criteria = t.criteria();

    let result =
        t.fx.subject
            .map(&t.parsed, 0, 0, None, Some(&criteria))
            .await
            .unwrap();

    assert_eq!(result.episodes, t.episodes);
    assert!(result.episode_requested);
    assert_eq!(result.languages, vec![Language::ENGLISH]);
}
