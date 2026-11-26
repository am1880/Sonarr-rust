//! Ports of upstream `OrganizerTests/FileNameBuilderTests/`
//! `ColonReplacementFixture`, `ReservedDeviceNameFixture`,
//! `CustomFormatsFixture`, `OriginalTitleFixture`,
//! `RequiresEpisodeTitleFixture`, `RequiresAbsoluteEpisodeNumberFixture` and
//! `OrganizerTests/CleanFilenameFixture`.

mod naming_common;

use naming_common::*;
use pretty_assertions::assert_eq;
use sonarr_core::models::{ColonReplacementFormat, CustomFormat, EpisodeFile, SeriesType};
use sonarr_core::naming::{clean_file_name, FileNameBuilder};

// --- ColonReplacementFixture ---

fn colon(title: &str, format: ColonReplacementFormat, custom: &str) -> String {
    let mut config = renaming_config();
    config.standard_episode_format = "{Series Title}".into();
    config.colon_replacement_format = format;
    config.custom_colon_replacement_format = custom.into();
    build(
        &config,
        &[nb_episode("What Happens in Vegas", 1, 6, Some(100))],
        &nb_series(title),
        &hdtv720_file(),
    )
}

#[test]
fn should_replace_colon_followed_by_space_with_space_dash_space_by_default() {
    let mut config = renaming_config();
    config.standard_episode_format = "{Series Title}".into();
    assert_eq!(
        build(
            &config,
            &[nb_episode("What Happens in Vegas", 1, 6, Some(100))],
            &nb_series("CSI: Vegas"),
            &hdtv720_file()
        ),
        "CSI - Vegas"
    );
}

#[test]
fn should_replace_colon_followed_by_space_with_expected_result() {
    for (title, format, expected) in [
        ("CSI: Vegas", ColonReplacementFormat::Smart, "CSI - Vegas"),
        ("CSI: Vegas", ColonReplacementFormat::Dash, "CSI- Vegas"),
        ("CSI: Vegas", ColonReplacementFormat::Delete, "CSI Vegas"),
        (
            "CSI: Vegas",
            ColonReplacementFormat::SpaceDash,
            "CSI - Vegas",
        ),
        (
            "CSI: Vegas",
            ColonReplacementFormat::SpaceDashSpace,
            "CSI - Vegas",
        ),
    ] {
        assert_eq!(colon(title, format, ""), expected, "{format:?}");
    }
}

#[test]
fn should_replace_colon_with_expected_result() {
    for (title, format, expected) in [
        (
            "Series:Title",
            ColonReplacementFormat::Smart,
            "Series-Title",
        ),
        ("Series:Title", ColonReplacementFormat::Dash, "Series-Title"),
        (
            "Series:Title",
            ColonReplacementFormat::Delete,
            "SeriesTitle",
        ),
        (
            "Series:Title",
            ColonReplacementFormat::SpaceDash,
            "Series -Title",
        ),
        (
            "Series:Title",
            ColonReplacementFormat::SpaceDashSpace,
            "Series - Title",
        ),
    ] {
        assert_eq!(colon(title, format, ""), expected, "{format:?}");
    }
}

#[test]
fn should_replace_colon_with_custom_format() {
    for (title, custom, expected) in [
        ("Series: Title", "\u{a789}", "Series\u{a789} Title"),
        ("Series: Title", "∶", "Series∶ Title"),
    ] {
        assert_eq!(
            colon(title, ColonReplacementFormat::Custom, custom),
            expected
        );
    }
}

// --- ReservedDeviceNameFixture ---

#[test]
fn should_replace_reserved_device_names() {
    for (title, expected) in [("Con Game", "Con_Game"), ("Com1 Sat", "Com1_Sat")] {
        let mut config = renaming_config();
        config.series_folder_format = "{Series.Title}".into();
        config.season_folder_format = "{Series.Title} - Season {Season:00}".into();
        config.standard_episode_format = "{Series.Title} - S{Season:00}E{Episode:00}".into();
        let series = nb_series(title);
        let builder = FileNameBuilder::new(&config);

        assert_eq!(builder.get_series_folder(&series), expected);
        assert_eq!(
            builder.get_season_folder(&series, 1),
            format!("{expected} - Season 01")
        );
        assert_eq!(
            build(
                &config,
                &[nb_episode("City Sushi", 15, 6, Some(100))],
                &series,
                &hdtv720_file()
            ),
            format!("{expected} - S15E06")
        );
    }
}

// --- CustomFormatsFixture ---

fn custom_formats() -> Vec<CustomFormat> {
    [
        ("INTERNAL", true),
        ("AMZN", true),
        ("NAME WITH SPACES", true),
        ("NotIncludedFormat", false),
    ]
    .iter()
    .map(|(name, include)| CustomFormat {
        name: (*name).into(),
        include_custom_format_when_renaming: *include,
        ..Default::default()
    })
    .collect()
}

fn with_custom_formats(format: &str, formats: &[CustomFormat]) -> String {
    let mut config = renaming_config();
    config.standard_episode_format = format.into();
    build_full(
        &config,
        &[nb_episode("City Sushi", 15, 6, Some(100))],
        &nb_series("South Park"),
        &hdtv720_file(),
        "",
        formats,
    )
}

#[test]
fn should_replace_custom_formats() {
    assert_eq!(
        with_custom_formats("{Custom Formats}", &custom_formats()),
        "INTERNAL AMZN NAME WITH SPACES"
    );
    assert_eq!(with_custom_formats("{Custom Formats}", &[]), "");
}

#[test]
fn should_replace_custom_formats_with_filtered_names() {
    for (format, expected) in [
        ("{Custom Formats:-INTERNAL}", "AMZN NAME WITH SPACES"),
        ("{Custom Formats:-NAME WITH SPACES}", "INTERNAL AMZN"),
        ("{Custom Formats:-INTERNAL,NAME WITH SPACES}", "AMZN"),
        ("{Custom Formats:INTERNAL}", "INTERNAL"),
        ("{Custom Formats:NAME WITH SPACES}", "NAME WITH SPACES"),
        (
            "{Custom Formats:INTERNAL,NAME WITH SPACES}",
            "INTERNAL NAME WITH SPACES",
        ),
    ] {
        assert_eq!(
            with_custom_formats(format, &custom_formats()),
            expected,
            "{format}"
        );
    }
}

#[test]
fn should_not_replace_custom_formats_due_to_invalid_token() {
    for format in ["{Custom Formats:-}", "{Custom Formats:}"] {
        assert_eq!(with_custom_formats(format, &custom_formats()), format);
    }
}

#[test]
fn should_replace_custom_format() {
    for (format, expected) in [
        ("{Custom Format}", ""),
        ("{Custom Format:INTERNAL}", "INTERNAL"),
        ("{Custom Format:AMZN}", "AMZN"),
        ("{Custom Format:NAME WITH SPACES}", "NAME WITH SPACES"),
        ("{Custom Format:DOESNOTEXIST}", ""),
        (
            "{Custom Format:INTERNAL} - {Custom Format:AMZN}",
            "INTERNAL - AMZN",
        ),
        (
            "{Custom Format:AMZN} - {Custom Format:INTERNAL}",
            "AMZN - INTERNAL",
        ),
    ] {
        assert_eq!(
            with_custom_formats(format, &custom_formats()),
            expected,
            "{format}"
        );
    }
}

#[test]
fn should_replace_custom_format_with_no_custom_formats() {
    for format in [
        "{Custom Format}",
        "{Custom Format:INTERNAL}",
        "{Custom Format:AMZN}",
    ] {
        assert_eq!(with_custom_formats(format, &[]), "", "{format}");
    }
}

// --- OriginalTitleFixture ---

struct Original {
    series_type: SeriesType,
    air_date: Option<&'static str>,
    absolute: i32,
    file: EpisodeFile,
    rename: bool,
}

impl Original {
    fn new() -> Self {
        let mut file = hdtv720_file();
        file.id = 5.into();
        Self {
            series_type: SeriesType::Standard,
            air_date: None,
            absolute: 100,
            file,
            rename: true,
        }
    }

    fn build(&self, format: &str) -> String {
        let mut series = nb_series("My Series");
        series.series_type = self.series_type;
        let mut episode = nb_episode("City Sushi", 15, 6, Some(self.absolute));
        if let Some(date) = self.air_date {
            episode.air_date = Some(date.into());
        }
        let mut config = renaming_config();
        config.rename_episodes = self.rename;
        match self.series_type {
            SeriesType::Standard => config.standard_episode_format = format.into(),
            SeriesType::Daily => config.daily_episode_format = format.into(),
            SeriesType::Anime => config.anime_episode_format = format.into(),
        }
        build(&config, &[episode], &series, &self.file)
    }
}

#[test]
fn should_include_original_title_if_not_current_file_name() {
    let mut fx = Original::new();
    fx.file.scene_name = Some("my.series.s15e06".into());
    fx.file.relative_path = "My Series - S15E06 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - S{season:00}E{episode:00} - {Episode Title} {[Original Title]}"),
        "My Series - S15E06 - City Sushi [my.series.s15e06]"
    );
}

#[test]
fn should_include_current_filename_if_not_renaming_files() {
    let mut fx = Original::new();
    fx.file.scene_name = Some("my.series.s15e06".into());
    fx.rename = false;
    assert_eq!(fx.build("{Series Title}"), "my.series.s15e06");
}

#[test]
fn should_include_current_filename_if_not_including_episode_identifier_tokens() {
    let mut fx = Original::new();
    fx.file.relative_path = "My Series - S15E06 - City Sushi".into();
    assert_eq!(
        fx.build("{Original Title} {Quality Title}"),
        "My Series - S15E06 - City Sushi HDTV-720p"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Daily;
    fx.air_date = Some("2022-04-28");
    fx.file.relative_path = "My Series - 2022-04-28 - City Sushi".into();
    assert_eq!(
        fx.build("{Original Title} {Quality Title}"),
        "My Series - 2022-04-28 - City Sushi HDTV-720p"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Anime;
    fx.absolute = 123;
    fx.file.relative_path = "My Series - 123 - City Sushi".into();
    assert_eq!(
        fx.build("{Original Title} {Quality Title}"),
        "My Series - 123 - City Sushi HDTV-720p"
    );
}

#[test]
fn should_not_include_current_filename_if_including_episode_identifier_tokens() {
    let mut fx = Original::new();
    fx.file.relative_path = "My Series - S15E06 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - S{season:00}E{episode:00} {[Original Title]}"),
        "My Series - S15E06"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Daily;
    fx.air_date = Some("2022-04-28");
    fx.file.relative_path = "My Series - 2022-04-28 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - {Air-Date} {[Original Title]}"),
        "My Series - 2022-04-28"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Anime;
    fx.absolute = 123;
    fx.file.relative_path = "My Series - 123 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - {absolute:00} {[Original Title]}"),
        "My Series - 123"
    );
}

#[test]
fn should_include_current_filename_for_new_file_if_including_episode_identifier_tokens() {
    let mut fx = Original::new();
    fx.file.id = 0.into();
    fx.file.relative_path = "My Series - S15E06 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - S{season:00}E{episode:00} {[Original Title]}"),
        "My Series - S15E06 [My Series - S15E06 - City Sushi]"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Daily;
    fx.air_date = Some("2022-04-28");
    fx.file.id = 0.into();
    fx.file.relative_path = "My Series - 2022-04-28 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - {Air-Date} {[Original Title]}"),
        "My Series - 2022-04-28 [My Series - 2022-04-28 - City Sushi]"
    );

    let mut fx = Original::new();
    fx.series_type = SeriesType::Anime;
    fx.absolute = 123;
    fx.file.id = 0.into();
    fx.file.relative_path = "My Series - 123 - City Sushi".into();
    assert_eq!(
        fx.build("{Series Title} - {absolute:00} {[Original Title]}"),
        "My Series - 123 [My Series - 123 - City Sushi]"
    );
}

// --- RequiresEpisodeTitleFixture / RequiresAbsoluteEpisodeNumberFixture ---

#[test]
fn requires_episode_title() {
    let series = nb_series("South Park");
    let episodes = [nb_episode("City Sushi", 15, 6, Some(100))];

    let mut config = renaming_config();
    config.standard_episode_format = "{Series Title} S{season:00}E{episode:00}".into();
    assert!(!FileNameBuilder::new(&config).requires_episode_title(&series, &episodes));

    let mut config = renaming_config();
    config.rename_episodes = false;
    assert!(!FileNameBuilder::new(&config).requires_episode_title(&series, &episodes));

    let config = renaming_config();
    assert!(FileNameBuilder::new(&config).requires_episode_title(&series, &episodes));
}

#[test]
fn requires_absolute_episode_number() {
    let mut config = renaming_config();
    config.anime_episode_format = "{Series Title} S{season:00}E{episode:00}".into();
    assert!(!FileNameBuilder::new(&config).requires_absolute_episode_number());

    config.anime_episode_format = "{Series Title} {absolute:00}".into();
    assert!(FileNameBuilder::new(&config).requires_absolute_episode_number());
}

// --- CleanFilenameFixture ---

#[test]
fn clean_file_name_cases() {
    for (name, expected) in [
        (
            "Law & Order: Criminal Intent - S10E07 - Icarus [HDTV-720p]",
            "Law & Order - Criminal Intent - S10E07 - Icarus [HDTV-720p]",
        ),
        (".hack s01e01", "hack s01e01"),
        (
            " Series Title - S01E01 - Episode Title",
            "Series Title - S01E01 - Episode Title",
        ),
        (
            "Series Title - S01E01 - Episode Title ",
            "Series Title - S01E01 - Episode Title",
        ),
    ] {
        assert_eq!(clean_file_name(name), expected, "{name}");
    }
}
