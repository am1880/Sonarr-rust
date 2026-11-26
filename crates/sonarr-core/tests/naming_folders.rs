//! Ports of upstream `OrganizerTests/GetSeasonFolderFixture`,
//! `GetSeriesFolderFixture` and `BuildFilePathFixture`.

mod naming_common;

use naming_common::*;
use pretty_assertions::assert_eq;
use sonarr_core::models::{EpisodeFile, NamingConfig, Season, Series, SeriesType};
use sonarr_core::naming::{FileNameBuilder, NamingError};

fn series_with_season(title: &str, season_number: i32, season_title: Option<String>) -> Series {
    Series {
        title: title.into(),
        seasons: vec![Season {
            season_number,
            title: season_title,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn season_folder(format: &str, series: &Series, season_number: i32) -> String {
    let config = NamingConfig {
        season_folder_format: format.into(),
        ..Default::default()
    };
    FileNameBuilder::new(&config).get_season_folder(series, season_number)
}

#[test]
fn should_use_season_folder_format_to_build_folder_name() {
    for (title, season, format, expected) in [
        (
            "Venture Bros.",
            1,
            "{Series.Title}.{season:00}",
            "Venture.Bros.01",
        ),
        (
            "Venture Bros.",
            1,
            "{Series Title} Season {season:00}",
            "Venture Bros. Season 01",
        ),
        (
            "Series Title?",
            1,
            "{Series Title} Season {season:00}",
            "Series Title! Season 01",
        ),
        (
            "Series Title?",
            1,
            "Season {season:00} - {Season Title}",
            "Season 01 - Part 1!",
        ),
        (
            "Series Title?",
            1,
            "Season {season:00} - {Season CleanTitle}",
            "Season 01 - Part 1",
        ),
    ] {
        let series = series_with_season(title, season, Some(format!("Part {season}?")));
        assert_eq!(season_folder(format, &series, season), expected, "{format}");
    }
}

#[test]
fn should_conditionally_add_title() {
    let series = series_with_season("Series Title", 1, None);
    assert_eq!(
        season_folder("Season {season:00}{ - SeasonTitle}", &series, 1),
        "Season 01"
    );
}

#[test]
fn should_not_throw_when_season_has_no_title() {
    let series = series_with_season("Series Title", 1, None);
    for format in [
        "Season {season:00} - {Season Title}",
        "Season {season:00} - {Season CleanTitle}",
    ] {
        assert_eq!(season_folder(format, &series, 1), "Season 01", "{format}");
    }
}

#[test]
fn should_truncate_season_title() {
    let series = series_with_season("Series Title", 1, Some("Partial Title".into()));
    assert_eq!(
        season_folder("Season {season:00}{ - SeasonTitle:10}", &series, 1),
        "Season 01 - Partial..."
    );
    assert_eq!(
        season_folder("Season {season:00}{ - SeasonTitle:-8}", &series, 1),
        "Season 01 - ...Title"
    );
}

#[test]
fn should_use_series_folder_format_to_build_folder_name() {
    for (title, format, expected) in [
        ("30 Rock", "{Series Title}", "30 Rock"),
        ("30 Rock", "{Series.Title}", "30.Rock"),
        (
            "24/7 Road to the NHL Winter Classic",
            "{Series Title}",
            "24+7 Road to the NHL Winter Classic",
        ),
        ("Venture Bros.", "{Series.Title}", "Venture.Bros"),
        (".hack", "{Series.Title}", "hack"),
        ("30 Rock", ".{Series.Title}.", "30.Rock"),
    ] {
        let config = NamingConfig {
            series_folder_format: format.into(),
            ..Default::default()
        };
        assert_eq!(
            FileNameBuilder::new(&config).get_series_folder(&plain_series(title)),
            expected,
            "{title} {format}"
        );
    }
}

/// `Builder<EpisodeFile>.CreateNew().With(s => s.SceneName = name)`.
fn nb_episode_file(scene_name: &str) -> EpisodeFile {
    EpisodeFile {
        id: 1.into(),
        series_id: 1.into(),
        season_number: 1,
        relative_path: "RelativePath1".into(),
        path: Some("Path1".into()),
        size: 1,
        scene_name: Some(scene_name.into()),
        release_group: Some("ReleaseGroup1".into()),
        release_hash: Some("ReleaseHash1".into()),
        ..Default::default()
    }
}

fn file_path_series(title: &str, path: &str, season_folder: bool) -> Series {
    let mut series = nb_series(title);
    series.path = path.into();
    series.season_folder = season_folder;
    series.series_type = SeriesType::Standard;
    series
}

#[test]
fn calculate_file_path_season_folder_single_number() {
    for (filename, season, use_season_folder, format, expected) in [
        (
            "30 Rock - S01E05 - Episode Title",
            1,
            true,
            "Season {season:00}",
            "/C/Test/30 Rock/Season 01/30 Rock - S01E05 - Episode Title.mkv",
        ),
        (
            "30 Rock - S01E05 - Episode Title",
            1,
            true,
            "Season {season}",
            "/C/Test/30 Rock/Season 1/30 Rock - S01E05 - Episode Title.mkv",
        ),
        (
            "30 Rock - S01E05 - Episode Title",
            1,
            false,
            "Season {season:00}",
            "/C/Test/30 Rock/30 Rock - S01E05 - Episode Title.mkv",
        ),
        (
            "30 Rock - S01E05 - Episode Title",
            1,
            false,
            "Season {season}",
            "/C/Test/30 Rock/30 Rock - S01E05 - Episode Title.mkv",
        ),
        (
            "30 Rock - S01E05 - Episode Title",
            1,
            true,
            "ReallyUglySeasonFolder {season}",
            "/C/Test/30 Rock/ReallyUglySeasonFolder 1/30 Rock - S01E05 - Episode Title.mkv",
        ),
        (
            "30 Rock - S00E05 - Episode Title",
            0,
            true,
            "Season {season}",
            "/C/Test/30 Rock/MySpecials/30 Rock - S00E05 - Episode Title.mkv",
        ),
    ] {
        let episodes = [nb_episode("Episode Title", season, 5, Some(1))];
        let series = file_path_series("30 Rock", "/C/Test/30 Rock", use_season_folder);
        let config = NamingConfig {
            season_folder_format: format.into(),
            specials_folder_format: "MySpecials".into(),
            ..Default::default()
        };
        let path = FileNameBuilder::new(&config)
            .build_file_path(&episodes, &series, &nb_episode_file(filename), ".mkv", &[])
            .expect("path builds");
        assert_eq!(path, expected, "{format} {use_season_folder}");
    }
}

#[test]
fn should_clean_season_folder_when_it_contains_illegal_characters_in_series_title() {
    let episodes = [nb_episode("Episode Title", 1, 5, Some(1))];
    let series = file_path_series("NCIS: Los Angeles", "/C/Test/NCIS - Los Angeles", true);
    let config = NamingConfig {
        season_folder_format: "{Series Title} Season {season:0}".into(),
        ..Default::default()
    };
    let path = FileNameBuilder::new(&config)
        .build_file_path(
            &episodes,
            &series,
            &nb_episode_file("S01E05 - Episode Title"),
            ".mkv",
            &[],
        )
        .expect("path builds");
    assert_eq!(
        path,
        "/C/Test/NCIS - Los Angeles/NCIS - Los Angeles Season 1/S01E05 - Episode Title.mkv"
    );
}

#[test]
fn build_file_path_requires_an_extension() {
    let config = NamingConfig::default();
    let result = FileNameBuilder::new(&config).build_file_path(
        &[nb_episode("Episode Title", 1, 5, None)],
        &nb_series("30 Rock"),
        &nb_episode_file("x"),
        " ",
        &[],
    );
    assert_eq!(result, Err(NamingError::EmptyExtension));
}

#[test]
fn build_file_name_reports_empty_formats_and_missing_episodes() {
    let mut config = renaming_config();
    config.standard_episode_format = " ".into();
    let builder = FileNameBuilder::new(&config);
    assert_eq!(
        builder.build_file_name(
            &[nb_episode("t", 1, 1, None)],
            &nb_series("S"),
            &hdtv720_file(),
            "",
            &[]
        ),
        Err(NamingError::Format(
            "Standard episode format cannot be empty".into()
        ))
    );

    let config = renaming_config();
    assert_eq!(
        FileNameBuilder::new(&config).build_file_name(
            &[],
            &nb_series("S"),
            &hdtv720_file(),
            "",
            &[]
        ),
        Err(NamingError::NoEpisodes)
    );
}
