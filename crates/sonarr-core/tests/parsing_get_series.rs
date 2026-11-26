//! Port of upstream `ParserTests/ParsingServiceTests/GetSeriesFixture.cs`.

mod parsing_support;

use parsing_support::*;
use sonarr_core::ids::SeriesId;
use sonarr_core::models::{Series, SeriesMatchType};
use sonarr_parser::title::parse_title;

#[tokio::test]
async fn should_use_passed_in_title_when_it_cannot_be_parsed() {
    let fx = Fixture::new();
    let title = "30 Stone";

    fx.subject.get_series(title).await.unwrap();

    assert_eq!(
        fx.series
            .calls
            .count(|c| *c == SeriesCall::FindAllByTitle(title.to_string())),
        1
    );
}

#[tokio::test]
async fn should_use_parsed_series_title() {
    let fx = Fixture::new();
    let title = "30.Stone.S01E01.720p.hdtv";
    let parsed = parse_title(title).unwrap();

    fx.subject.get_series(title).await.unwrap();

    assert_eq!(
        fx.series
            .calls
            .count(|c| *c == SeriesCall::FindAllByTitle(parsed.series_title.clone())),
        1
    );
}

#[tokio::test]
async fn should_fallback_to_title_without_year_and_year_when_title_lookup_fails() {
    let fx = Fixture::new();
    let title = "Show.2004.S01E01.720p.hdtv";
    let parsed = parse_title(title).unwrap();

    fx.subject.get_series(title).await.unwrap();

    let expected = SeriesCall::FindAllByTitleAndYear(
        parsed.series_title_info.title_without_year.clone(),
        parsed.series_title_info.year,
    );
    assert_eq!(fx.series.calls.count(|c| *c == expected), 1);
}

#[tokio::test]
async fn should_report_ambiguous_series_when_title_matches_multiple_series() {
    let fx = Fixture::new();
    let series = Series {
        id: SeriesId::new(1),
        title: "30 Stone".to_string(),
        tvdb_id: 100,
        ..Default::default()
    };
    let other = Series {
        id: SeriesId::new(2),
        title: "30 Stone".to_string(),
        tvdb_id: 200,
        ..Default::default()
    };
    let both = vec![series.clone(), other.clone()];
    fx.series.find_all_by_title.set(move |t| {
        if t == "30 Stone" {
            both.clone()
        } else {
            Vec::new()
        }
    });

    let result = fx
        .subject
        .get_series_match("30.Stone.S01E01.720p.hdtv")
        .await
        .unwrap();

    assert!(result.series.is_none());
    assert_eq!(result.ambiguous_series, vec![series, other]);
}

#[tokio::test]
async fn should_parse_concatenated_title() {
    let fx = Fixture::new();
    let series = Series {
        tvdb_id: 100,
        ..Default::default()
    };
    fx.series.find_all_by_title.set(move |t| {
        if t == "Welcome" {
            vec![series.clone()]
        } else {
            Vec::new()
        }
    });
    fx.scenes
        .find_tvdb_id
        .set(|(title, _, _)| (title == "Mairimashita").then_some(100));

    let result = fx
        .subject
        .get_series("Welcome (Mairimashita).S01E01.720p.WEB-DL-Viva")
        .await
        .unwrap();

    assert_eq!(result.map(|s| s.tvdb_id), Some(100));
}

#[tokio::test]
async fn should_report_alias_match_type_when_matched_by_scene_mapping() {
    let fx = Fixture::new();
    let series = Series {
        id: SeriesId::new(1),
        tvdb_id: 100,
        ..Default::default()
    };
    fx.scenes
        .find_tvdb_id
        .set(|(title, _, _)| (title == "30 Stone").then_some(100));
    let found = series.clone();
    fx.series
        .find_by_tvdb_id
        .set(move |id| (id == 100).then(|| found.clone()));

    let result = fx
        .subject
        .get_series_match("30.Stone.S01E01.720p.hdtv")
        .await
        .unwrap();

    assert_eq!(result.series, Some(series));
    assert_eq!(result.match_type, SeriesMatchType::Alias);
}

#[tokio::test]
async fn should_report_title_match_type_when_matched_by_title() {
    let fx = Fixture::new();
    let series = Series {
        id: SeriesId::new(1),
        tvdb_id: 100,
        ..Default::default()
    };
    let found = series.clone();
    fx.series.find_all_by_title.set(move |t| {
        if t == "30 Stone" {
            vec![found.clone()]
        } else {
            Vec::new()
        }
    });

    let result = fx
        .subject
        .get_series_match("30.Stone.S01E01.720p.hdtv")
        .await
        .unwrap();

    assert_eq!(result.series, Some(series));
    assert_eq!(result.match_type, SeriesMatchType::Title);
}
