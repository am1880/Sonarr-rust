//! `ParseSpecialEpisodeTitle` (upstream has no fixture of its own; these
//! follow `ParsingService.cs`) and the `ReleaseMapper` adapter.

mod parsing_support;

use std::sync::Arc;

use parsing_support::*;
use sonarr_core::decision::ports::ReleaseMapper;
use sonarr_core::models::{Episode, Language, ParsedEpisodeInfo, ReleaseInfo, Series};
use sonarr_core::parsing::{NoIndexers, ParsingReleaseMapper};

const RELEASE: &str = "Series.Title.S01E00.My.Special.Episode.1080p.AMZN.WEB-DL.DDP5.1.H264-TEPES";

fn special_episode() -> Episode {
    Episode {
        season_number: 0,
        episode_number: 3,
        title: "My Special Episode".to_string(),
        ..nbuilder_episode(1)
    }
}

fn series() -> Series {
    Series {
        title: "Series Title".to_string(),
        ..nbuilder_series()
    }
}

#[tokio::test]
async fn should_build_special_parse_result_from_episode_found_by_title() {
    let fx = Fixture::new();
    let series = series();
    fx.episodes
        .find_episode_by_title
        .set(|(_, season, _)| (season == 0).then(special_episode));

    let result = fx
        .subject
        .parse_special_episode_title_for_series(None, RELEASE, &series)
        .await
        .unwrap()
        .expect("special found");

    assert_eq!(result.release_title, RELEASE);
    assert_eq!(result.series_title, "Series Title");
    assert_eq!(result.series_title_info.title, "Series Title");
    assert_eq!(result.season_numbers, vec![0]);
    assert_eq!(result.episode_numbers, vec![3]);
    assert!(result.special);
    assert!(!result.full_season);
    assert_eq!(result.release_group.as_deref(), Some("TEPES"));
    assert_eq!(result.languages, vec![Language::UNKNOWN]);
}

#[tokio::test]
async fn should_return_original_parse_result_when_xem_maps_season_special() {
    let fx = Fixture::new();
    let series = Series {
        use_scene_numbering: true,
        ..series()
    };
    fx.episodes
        .find_episodes_by_scene_numbering
        .set(|(_, season, episode)| {
            if season == 1 && episode == 0 {
                vec![special_episode()]
            } else {
                Vec::new()
            }
        });
    let parsed = ParsedEpisodeInfo {
        series_title: "Series Title".to_string(),
        season_numbers: vec![1],
        episode_numbers: vec![0],
        ..Default::default()
    };

    let result = fx
        .subject
        .parse_special_episode_title_for_series(Some(&parsed), RELEASE, &series)
        .await
        .unwrap();

    assert_eq!(result, Some(parsed));
    assert_eq!(
        fx.episodes
            .calls
            .count(|c| matches!(c, EpisodeCall::FindEpisodeByTitle(..))),
        0
    );
}

#[tokio::test]
async fn should_use_search_criteria_series_when_tvdb_id_matches() {
    let fx = Fixture::new();
    let series = series();
    let criteria = single_episode_criteria(&series, &[]);
    fx.episodes
        .find_episode_by_title
        .set(|_| Some(special_episode()));

    let result = fx
        .subject
        .parse_special_episode_title(None, RELEASE, series.tvdb_id, 0, None, Some(&criteria))
        .await
        .unwrap();

    assert!(result.is_some());
    assert!(fx.series.calls.all().is_empty());
}

#[tokio::test]
async fn should_fall_back_through_title_inexact_and_ids() {
    let fx = Fixture::new();
    let series = series();
    let found = series.clone();
    fx.series.find_by_tv_rage_id.set(move |id| {
        if id == 7 {
            vec![found.clone()]
        } else {
            Vec::new()
        }
    });
    fx.episodes
        .find_episode_by_title
        .set(|_| Some(special_episode()));

    let result = fx
        .subject
        .parse_special_episode_title(None, RELEASE, 5, 7, None, None)
        .await
        .unwrap();

    assert!(result.is_some());
    let calls = fx.series.calls.all();
    assert!(calls.contains(&SeriesCall::FindByTitleInexact(RELEASE.to_string())));
    assert!(calls.contains(&SeriesCall::FindByTvdbId(5)));
    assert!(calls.contains(&SeriesCall::FindByTvRageId(7)));
}

#[tokio::test]
async fn should_return_none_without_a_series() {
    let fx = Fixture::new();

    let result = fx
        .subject
        .parse_special_episode_title(None, RELEASE, 0, 0, Some("tt1"), None)
        .await
        .unwrap();

    assert!(result.is_none());
    assert!(fx
        .series
        .calls
        .all()
        .contains(&SeriesCall::FindByImdbId("tt1".to_string())));
}

#[tokio::test]
async fn release_mapper_maps_with_release_ids_and_augments_languages() {
    let fx = Fixture::new();
    let series = Series {
        original_language: Language::JAPANESE,
        ..series()
    };
    let found = series.clone();
    fx.series
        .find_by_tvdb_id
        .set(move |id| (id == 1).then(|| found.clone()));
    fx.episodes
        .find_episode
        .set(|(_, s, e)| (s == 1 && e == 2).then(|| nbuilder_episode(1)));

    let mapper = ParsingReleaseMapper::new(
        fx.subject.clone(),
        sonarr_core::parsing::RemoteEpisodeAggregator::new(Arc::new(NoIndexers)),
    );
    let release = ReleaseInfo {
        title: "Unknown.Name.S01E02.720p.HDTV-Grp".to_string(),
        tvdb_id: 1,
        ..Default::default()
    };
    let parsed = mapper.parse_title(&release.title).expect("parses");

    let mut remote = mapper.map(&parsed, &release, None).await.unwrap();
    assert_eq!(remote.series.as_ref(), Some(&series));
    assert_eq!(remote.episodes.len(), 1);
    assert_eq!(remote.release, release);

    mapper.augment(&mut remote).await.unwrap();
    assert_eq!(remote.languages, vec![Language::JAPANESE]);

    assert_eq!(
        mapper
            .find_tvdb_id("Unknown Name", &release.title, 1)
            .await
            .unwrap(),
        None
    );
}
