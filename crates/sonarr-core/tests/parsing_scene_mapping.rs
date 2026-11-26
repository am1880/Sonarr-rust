//! Port of the lookup cases of upstream
//! `DataAugmentation/Scene/SceneMappingServiceFixture.cs` (the provider /
//! repository update cases are not part of the pure lookups).

use sonarr_core::models::SceneMapping;
use sonarr_core::parsing::scene_mapping::{
    find_scene_mappings, find_tvdb_id, get_scene_names, get_scene_season_number,
    InvalidSceneMapping,
};
use sonarr_core::parsing::{InMemorySceneMappings, SceneMappingSource};

fn mapping(
    title: &str,
    parse_term: &str,
    tvdb_id: i32,
    season_number: Option<i32>,
    scene_season_number: Option<i32>,
) -> SceneMapping {
    SceneMapping {
        title: title.to_string(),
        parse_term: parse_term.to_string(),
        search_term: Some(title.to_string()),
        tvdb_id,
        season_number,
        scene_season_number,
        ..Default::default()
    }
}

fn should_return_single_match(parse_title: &str, expected_season_number: i32) {
    let mappings = vec![
        mapping("Working!!", "working", 100, None, Some(1)),
        mapping("Working`!!", "working", 100, None, Some(2)),
        mapping("Working!!!", "working", 100, None, Some(3)),
    ];

    assert_eq!(find_tvdb_id(&mappings, parse_title, "", -1), Ok(Some(100)));
    assert_eq!(
        get_scene_season_number(&mappings, parse_title, ""),
        Ok(Some(expected_season_number))
    );
}

#[test]
fn should_return_single_match_working() {
    should_return_single_match("Working!!", 1);
}

#[test]
fn should_return_single_match_working_backtick() {
    should_return_single_match("Working`!!", 2);
}

#[test]
fn should_return_single_match_working_three() {
    should_return_single_match("Working!!!", 3);
}

#[test]
fn should_return_single_match_working_four() {
    should_return_single_match("Working!!!!", 3);
}

#[test]
fn should_return_single_match_working_with_space() {
    should_return_single_match("Working !!", 1);
}

fn fudanshi(season_number: Option<i32>, scene_season_number: Option<i32>) -> Vec<SceneMapping> {
    vec![mapping(
        "Fudanshi Koukou Seikatsu",
        "fudanshikoukouseikatsu",
        100,
        season_number,
        scene_season_number,
    )]
}

#[test]
fn should_return_alternate_title_for_global_season() {
    let mappings = vec![
        mapping(
            "Fudanshi Koukou Seikatsu 1",
            "fudanshikoukouseikatsu1",
            100,
            None,
            None,
        ),
        mapping(
            "Fudanshi Koukou Seikatsu 2",
            "fudanshikoukouseikatsu2",
            100,
            Some(-1),
            None,
        ),
        mapping(
            "Fudanshi Koukou Seikatsu 3",
            "fudanshikoukouseikatsu3",
            100,
            None,
            Some(-1),
        ),
        mapping(
            "Fudanshi Koukou Seikatsu 4",
            "fudanshikoukouseikatsu4",
            100,
            Some(-1),
            Some(-1),
        ),
    ];

    assert_eq!(get_scene_names(&mappings, 100, &[10], &[10]).len(), 4);
}

#[test]
fn should_return_alternate_title_for_season() {
    let mappings = fudanshi(Some(1), None);
    assert_eq!(get_scene_names(&mappings, 100, &[1], &[10]).len(), 1);
}

#[test]
fn should_not_return_alternate_title_for_season() {
    let mappings = fudanshi(Some(1), None);
    assert!(get_scene_names(&mappings, 100, &[2], &[10]).is_empty());
}

#[test]
fn should_return_alternate_title_for_sceneseason() {
    let mappings = fudanshi(None, Some(1));
    assert_eq!(get_scene_names(&mappings, 100, &[10], &[1]).len(), 1);
}

#[test]
fn should_not_return_alternate_title_for_sceneseason() {
    let mappings = fudanshi(None, Some(1));
    assert!(get_scene_names(&mappings, 100, &[10], &[2]).is_empty());
}

#[test]
fn should_return_alternate_title_for_fairy_tail() {
    let mappings = vec![mapping("Fairy Tail S2", "fairytails2", 100, None, Some(2))];
    let names = |seasons: &[i32], scene_seasons: &[i32]| {
        get_scene_names(&mappings, 100, seasons, scene_seasons)
    };

    assert!(names(&[4], &[20]).is_empty());
    assert!(names(&[5], &[20]).is_empty());
    assert!(names(&[6], &[20]).is_empty());
    assert!(names(&[7], &[20]).is_empty());

    assert!(names(&[20], &[1]).is_empty());
    assert!(!names(&[20], &[2]).is_empty());
    assert!(names(&[20], &[3]).is_empty());
    assert!(names(&[20], &[4]).is_empty());
}

#[test]
fn should_return_alternate_title_for_fudanshi() {
    let mappings = fudanshi(None, Some(1));
    let names = |seasons: &[i32], scene_seasons: &[i32]| {
        get_scene_names(&mappings, 100, seasons, scene_seasons)
    };

    assert!(names(&[1], &[20]).is_empty());
    assert!(names(&[2], &[20]).is_empty());
    assert!(names(&[3], &[20]).is_empty());
    assert!(names(&[4], &[20]).is_empty());

    assert!(!names(&[1], &[1]).is_empty());
    assert!(names(&[2], &[2]).is_empty());
    assert!(names(&[3], &[3]).is_empty());
    assert!(names(&[4], &[4]).is_empty());
}

#[test]
fn should_filter_by_regex() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, None, None),
        SceneMapping {
            filter_regex: Some("-Viva$".to_string()),
            ..mapping("Amareto", "amareto", 101, None, None)
        },
    ];

    assert_eq!(
        find_tvdb_id(&mappings, "Amareto", "Amareto.S01E01.720p.WEB-DL-Viva", -1),
        Ok(Some(101))
    );
    assert_eq!(
        find_tvdb_id(&mappings, "Amareto", "Amareto.S01E01.720p.WEB-DL-DMO", -1),
        Ok(Some(100))
    );
}

#[test]
fn should_throw_if_multiple_mappings() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, None, None),
        mapping("Amareto", "amareto", 101, None, None),
    ];

    let result = find_tvdb_id(&mappings, "Amareto", "Amareto.S01E01.720p.WEB-DL-Viva", -1);

    assert_eq!(
        result,
        Err(InvalidSceneMapping {
            tvdb_ids: vec![100, 101],
            release_title: "Amareto.S01E01.720p.WEB-DL-Viva".to_string(),
        })
    );
}

#[tokio::test]
async fn should_report_multiple_mappings_as_port_error() {
    let source = InMemorySceneMappings::new(vec![
        mapping("Amareto", "amareto", 100, None, None),
        mapping("Amareto", "amareto", 101, None, None),
    ]);

    let result = source
        .find_tvdb_id("Amareto", "Amareto.S01E01.720p.WEB-DL-Viva", -1)
        .await;

    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        message.contains("conflict for tvdbids 100,101"),
        "{message}"
    );
}

#[test]
fn should_not_throw_if_multiple_mappings_with_same_tvdbid() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, None, None),
        mapping("Amareto", "amareto", 100, None, None),
    ];

    assert_eq!(
        find_tvdb_id(&mappings, "Amareto", "Amareto.S01E01.720p.WEB-DL-Viva", -1),
        Ok(Some(100))
    );
}

#[test]
fn should_pick_best_season() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, Some(3), Some(2)),
        mapping("Amareto", "amareto", 101, Some(3), Some(3)),
    ];

    assert_eq!(
        find_tvdb_id(&mappings, "Amareto", "Amareto.S01E01.720p.WEB-DL-Viva", 4),
        Ok(Some(101))
    );
}

#[test]
fn should_find_scene_mapping_for_each_season_of_series() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, Some(1), Some(1)),
        mapping("Amareto", "amareto", 100, Some(4), Some(2)),
    ];

    let result = find_scene_mappings(
        &mappings,
        "Amareto",
        "Amareto.S01-S03.720p.WEB-DL-Viva",
        100,
        &[1, 2, 3],
    );

    assert_eq!(result.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(result[&1].season_number, Some(1));
    assert_eq!(result[&2].season_number, Some(4));
    assert_eq!(result[&3].season_number, Some(4));
}

#[test]
fn should_ignore_scene_mappings_for_other_series_when_finding_mapping_for_each_season() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, None, None),
        mapping("Amareto", "amareto", 101, Some(1), Some(3)),
    ];

    let result = find_scene_mappings(
        &mappings,
        "Amareto",
        "Amareto.S01-S03.720p.WEB-DL-Viva",
        100,
        &[1, 2, 3],
    );

    assert!(result.values().all(|m| m.tvdb_id == 100));
}

#[test]
fn should_not_throw_if_multiple_series_share_title_when_finding_mapping_for_each_season() {
    let mappings = vec![
        mapping("Amareto", "amareto", 100, None, None),
        mapping("Amareto", "amareto", 101, None, None),
    ];

    let result = find_scene_mappings(
        &mappings,
        "Amareto",
        "Amareto.S01-S02.720p.WEB-DL-Viva",
        101,
        &[1, 2],
    );

    assert!(result.values().all(|m| m.tvdb_id == 101));
}

// Not in upstream's fixture: the in-memory source answers like the pure
// functions, and an unknown title finds nothing.
#[tokio::test]
async fn in_memory_source_matches_pure_lookups() {
    let source = InMemorySceneMappings::new(vec![
        mapping("Amareto", "amareto", 100, Some(1), Some(1)),
        mapping("Amareto", "amareto", 100, Some(4), Some(2)),
    ]);

    assert_eq!(
        source.find_tvdb_id("Amareto", "", 3).await.ok().flatten(),
        Some(100)
    );
    assert_eq!(
        source
            .find_scene_mapping("Amareto", "", 3)
            .await
            .ok()
            .flatten()
            .and_then(|m| m.season_number),
        Some(4)
    );
    assert_eq!(
        source.find_tvdb_id("Unknown", "", -1).await.ok().flatten(),
        None
    );
    assert_eq!(source.find_tvdb_id("", "", -1).await.ok().flatten(), None);
    assert_eq!(
        source
            .find_scene_mappings("Amareto", "", 100, &[1, 2])
            .await
            .map(|m| m.len())
            .ok(),
        Some(2)
    );
}
