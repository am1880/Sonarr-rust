//! Ports of upstream `OrganizerTests/FileNameBuilderTests/`
//! `MultiEpisodeFixture`, `AbsoluteEpisodeFormatFixture`,
//! `MultiEpisodeTitleFixture`, `EpisodeTitleCollapseFixture`,
//! `TruncatedEpisodeTitlesFixture` and `TruncatedReleaseGroupFixture`.

mod naming_common;

use naming_common::*;
use pretty_assertions::assert_eq;
use sonarr_core::models::{Episode, MultiEpisodeStyle, NamingConfig, SeriesType};
use sonarr_core::Quality;

fn three_episodes(title: &str) -> Vec<Episode> {
    vec![
        nb_episode(title, 15, 6, Some(100)),
        nb_episode(title, 15, 7, Some(101)),
        nb_episode(title, 15, 8, Some(102)),
    ]
}

fn config(style: MultiEpisodeStyle) -> NamingConfig {
    NamingConfig {
        multi_episode_style: style,
        ..renaming_config()
    }
}

const STANDARD: &str = "{Series Title} - S{season:00}E{episode:00} - {Episode Title}";
const ANIME: &str = "{Series Title} - {absolute:000} - {Episode Title}";

fn standard(style: MultiEpisodeStyle, format: &str, count: usize) -> String {
    let mut config = config(style);
    config.standard_episode_format = format.into();
    let episodes = three_episodes("City Sushi");
    build(
        &config,
        &episodes[..count],
        &nb_series("South Park"),
        &hdtv720_file(),
    )
}

fn anime(style: MultiEpisodeStyle, format: &str, count: usize) -> String {
    let mut config = config(style);
    config.anime_episode_format = format.into();
    let mut series = nb_series("South Park");
    series.series_type = SeriesType::Anime;
    let episodes = three_episodes("City Sushi");
    build(&config, &episodes[..count], &series, &hdtv720_file())
}

// --- MultiEpisodeFixture ---

#[test]
fn should_replace_series_space_title() {
    assert_eq!(
        standard(MultiEpisodeStyle::PrefixedRange, "{Series Title}", 1),
        "South Park"
    );
}

#[test]
fn should_format_standard_multi_episode_styles() {
    for (style, count, expected) in [
        (
            MultiEpisodeStyle::Extend,
            2,
            "South Park - S15E06-07 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Duplicate,
            2,
            "South Park - S15E06 - S15E07 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Repeat,
            2,
            "South Park - S15E06E07 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Scene,
            2,
            "South Park - S15E06-E07 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Range,
            3,
            "South Park - S15E06-08 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Range,
            1,
            "South Park - S15E06 - City Sushi",
        ),
        (
            MultiEpisodeStyle::PrefixedRange,
            3,
            "South Park - S15E06-E08 - City Sushi",
        ),
        (
            MultiEpisodeStyle::PrefixedRange,
            1,
            "South Park - S15E06 - City Sushi",
        ),
    ] {
        assert_eq!(
            standard(style, STANDARD, count),
            expected,
            "{style:?} {count}"
        );
    }
}

#[test]
fn should_format_anime_multi_episode_styles() {
    for (style, count, expected) in [
        (
            MultiEpisodeStyle::PrefixedRange,
            2,
            "South Park - 100-101 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Extend,
            2,
            "South Park - 100-101 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Duplicate,
            3,
            "South Park - 100 - 101 - 102 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Range,
            3,
            "South Park - 100-102 - City Sushi",
        ),
        (
            MultiEpisodeStyle::Repeat,
            3,
            "South Park - 100-101-102 - City Sushi",
        ),
        (MultiEpisodeStyle::Range, 1, "South Park - 100 - City Sushi"),
        (
            MultiEpisodeStyle::PrefixedRange,
            3,
            "South Park - 100-102 - City Sushi",
        ),
        (
            MultiEpisodeStyle::PrefixedRange,
            1,
            "South Park - 100 - City Sushi",
        ),
    ] {
        assert_eq!(anime(style, ANIME, count), expected, "{style:?} {count}");
    }
}

#[test]
fn should_use_dash_as_separator_when_multi_episode_style_is_extend_for_anime() {
    // Upstream leaves the default style (PrefixedRange) here.
    assert_eq!(
        anime(MultiEpisodeStyle::PrefixedRange, ANIME, 2),
        "South Park - 100-101 - City Sushi"
    );
}

#[test]
fn should_get_proper_filename_when_multi_episode_is_duplicated_and_bracket_follows_pattern() {
    assert_eq!(
        standard(
            MultiEpisodeStyle::Duplicate,
            "{Series Title} - S{season:00}E{episode:00} - ({Quality Title}, {MediaInfo Full}, {Release Group}) - {Episode Title}",
            2
        ),
        "South Park - S15E06 - S15E07 - (HDTV-720p, , SonarrTest) - City Sushi"
    );
}

#[test]
fn should_default_to_dash_when_separator_is_not_set_for_absolute_number() {
    assert_eq!(
        anime(
            MultiEpisodeStyle::Duplicate,
            "{Series Title} - {season}x{episode:00} - [{absolute:000}] - {Episode Title} - {Quality Title}",
            2
        ),
        "South Park - 15x06 - 15x07 - [100-101] - City Sushi - HDTV-720p"
    );
}

#[test]
fn should_format_prefixed_range_multi_episode_using_episode_separator() {
    assert_eq!(
        standard(
            MultiEpisodeStyle::PrefixedRange,
            "{Series Title} - {season:0}x{episode:00} - {Episode Title}",
            3
        ),
        "South Park - 15x06-x08 - City Sushi"
    );
}

#[test]
fn should_format_range_multi_episode_wrapped_in_brackets() {
    assert_eq!(
        standard(
            MultiEpisodeStyle::Range,
            "{Series Title} (S{season:00}E{episode:00}) {Episode Title}",
            3
        ),
        "South Park (S15E06-08) City Sushi"
    );
}

// --- AbsoluteEpisodeFormatFixture ---

fn absolute_fixture(absolute: Option<i32>, standard: &str, anime: &str) -> String {
    let mut series = nb_series("Anime Series");
    series.series_type = SeriesType::Anime;
    let episode = nb_episode("City Sushi", 15, 6, absolute);
    let mut file = hdtv720_file();
    file.id = 5.into();
    let mut config = renaming_config();
    config.standard_episode_format = standard.into();
    config.anime_episode_format = anime.into();
    build(&config, &[episode], &series, &file)
}

#[test]
fn absolute_episode_format_selection() {
    assert_eq!(
        absolute_fixture(
            None,
            "{Series Title} S{season:00}E{episode:00}",
            "{Series Title} {absolute:00} [{ReleaseGroup}]"
        ),
        "Anime Series S15E06"
    );
    assert_eq!(
        absolute_fixture(
            Some(100),
            "{Series Title} S{season:00}E{episode:00}",
            "{Series Title} {absolute:00} [{ReleaseGroup}]"
        ),
        "Anime Series 100 [SonarrTest]"
    );
    assert_eq!(
        absolute_fixture(
            Some(100),
            "{Series Title} S{season:00}E{episode:00}",
            "{Series Title} S{season:00}E{episode:00} [{ReleaseGroup}]"
        ),
        "Anime Series S15E06 [SonarrTest]"
    );
    assert_eq!(
        absolute_fixture(
            None,
            "{Series Title} S{season:00}E{episode:00} - {absolute:00}",
            "{Series Title} {absolute:00} [{ReleaseGroup}]"
        ),
        "Anime Series S15E06"
    );
}

// --- MultiEpisodeTitleFixture ---

#[test]
fn should_collapse_multi_part_titles_with_quality() {
    for (first, second) in [
        ("Episode Title (1)", "Episode Title (2)"),
        ("Episode Title Part 1", "Episode Title Part 2"),
        ("Episode Title", "Episode Title: Part 2"),
    ] {
        let mut config = renaming_config();
        config.standard_episode_format = "{Episode Title} {Quality Full}".into();
        let episodes = [
            nb_episode(first, 15, 6, Some(100)),
            nb_episode(second, 15, 7, Some(101)),
        ];
        assert_eq!(
            build(
                &config,
                &episodes,
                &nb_series("South Park"),
                &hdtv720_file()
            ),
            "Episode Title HDTV-720p",
            "{first} / {second}"
        );
    }
}

// --- EpisodeTitleCollapseFixture ---

fn two_titles(format: &str, style: MultiEpisodeStyle, first: &str, second: &str) -> String {
    let mut config = config(style);
    config.standard_episode_format = format.into();
    let episodes = [
        nb_episode(first, 15, 6, Some(100)),
        nb_episode(second, 15, 7, Some(101)),
    ];
    build(
        &config,
        &episodes,
        &nb_series("South Park"),
        &hdtv720_file(),
    )
}

#[test]
fn should_collapse_episode_titles_when_episode_titles_are_the_same() {
    for (first, second, expected) in [
        (
            "Hey, Baby, What's Wrong (1)",
            "Hey, Baby, What's Wrong (2)",
            "Hey, Baby, What's Wrong",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 Part 1",
            "Meet the Guys and Girls of Cycle 20 Part 2",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 Part1",
            "Meet the Guys and Girls of Cycle 20 Part2",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 Part01",
            "Meet the Guys and Girls of Cycle 20 Part02",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 Part 01",
            "Meet the Guys and Girls of Cycle 20 Part 02",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 part 1",
            "Meet the Guys and Girls of Cycle 20 part 2",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 pt 1",
            "Meet the Guys and Girls of Cycle 20 pt 2",
            "Meet the Guys and Girls of Cycle 20",
        ),
        (
            "Meet the Guys and Girls of Cycle 20 pt. 1",
            "Meet the Guys and Girls of Cycle 20 pt. 2",
            "Meet the Guys and Girls of Cycle 20",
        ),
    ] {
        assert_eq!(
            two_titles(
                "{Episode Title}",
                MultiEpisodeStyle::PrefixedRange,
                first,
                second
            ),
            expected
        );
    }
}

#[test]
fn should_not_collapse_episode_titles_when_episode_titles_are_not_the_same() {
    assert_eq!(
        two_titles(STANDARD, MultiEpisodeStyle::Scene, "Hello", "World"),
        "South Park - S15E06-E07 - Hello + World"
    );
}

#[test]
fn should_not_collapse_when_result_is_empty() {
    assert_eq!(
        two_titles(
            "{Episode Title}",
            MultiEpisodeStyle::PrefixedRange,
            "Part 1",
            "Part 2"
        ),
        "Part 1 + Part 2"
    );
}

// --- TruncatedEpisodeTitlesFixture ---

fn truncation_episodes() -> Vec<Episode> {
    [
        "Episode Title 1",
        "Another Episode Title",
        "Yet Another Episode Title",
        "Yet Another Episode Title Take 2",
        "Yet Another Episode Title Take 3",
        "Yet Another Episode Title Take 4",
        "A Really Really Really Really Long Episode Title",
    ]
    .iter()
    .enumerate()
    .map(|(i, title)| {
        let number = i32::try_from(i).expect("small index") + 1;
        nb_episode(title, 1, number, Some(1))
    })
    .collect()
}

fn truncation_config() -> NamingConfig {
    let mut config = config(MultiEpisodeStyle::Extend);
    config.standard_episode_format =
        "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}".into();
    config
}

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit Maecenas et magna sem Morbi vitae volutpat quam, id porta arcu Orci varius natoque penatibus et magnis dis parturient montes";
const LOREM_LONG: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit Maecenas et magna sem Morbi vitae volutpat quam, id porta arcu Orci varius natoque penatibus et magnis dis parturient montes nascetur ridiculus musu Cras vestibulum";

#[test]
fn should_truncate_with_extension() {
    let mut episodes = truncation_episodes();
    episodes.truncate(1);
    episodes[0].season_number = 2;
    episodes[0].episode_number = 18;
    episodes[0].title = "This title has to be 197 characters in length, combined with the series title, quality and episode number it becomes 254ish and the extension puts it above the 255 limit and triggers the truncation".into();
    let mut file = hdtv720_file();
    file.quality.quality = Quality::BLURAY_1080P;

    let result = build_full(
        &truncation_config(),
        &episodes,
        &nb_series("The Fantastic Life of Mr. Sisko"),
        &file,
        ".mkv",
        &[],
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        "The Fantastic Life of Mr. Sisko - S02E18 - This title has to be 197 characters in length, combined with the series title, quality and episode number it becomes 254ish and the extension puts it above the 255 limit and triggers the trunc... Bluray-1080p.mkv"
    );
}

#[test]
fn should_truncate_with_ellipsis_between_first_and_last_episode_titles() {
    let result = build(
        &truncation_config(),
        &truncation_episodes(),
        &nb_series("Series Title"),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        "Series Title - S01E01-02-03-04-05-06-07 - Episode Title 1...A Really Really Really Really Long Episode Title HDTV-720p"
    );
}

#[test]
fn should_truncate_with_ellipsis_if_only_first_episode_title_fits() {
    let result = build(
        &truncation_config(),
        &truncation_episodes(),
        &nb_series(LOREM),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        format!("{LOREM} - S01E01-02-03-04-05-06-07 - Episode Title 1... HDTV-720p")
    );
}

#[test]
fn should_truncate_first_episode_title_with_ellipsis_if_only_partially_fits() {
    let episodes = truncation_episodes();
    let result = build(
        &truncation_config(),
        &episodes[..1],
        &nb_series(LOREM_LONG),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        format!("{LOREM_LONG} - S01E01 - Episode Ti... HDTV-720p")
    );
}

#[test]
fn should_truncate_titles_measuring_series_title_bytes() {
    let title = LOREM_LONG.replacen("Lorem", "Lor\u{00E9}m", 1);
    let episodes = truncation_episodes();
    let result = build(
        &truncation_config(),
        &episodes[..1],
        &nb_series(&title),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(result, format!("{title} - S01E01 - Episode T... HDTV-720p"));
}

#[test]
fn should_truncate_titles_measuring_episode_title_bytes() {
    let mut episodes = truncation_episodes();
    episodes[0].title = "Episod\u{00E9} Title".into();
    let result = build(
        &truncation_config(),
        &episodes[..1],
        &nb_series(LOREM_LONG),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        format!("{LOREM_LONG} - S01E01 - Episod\u{00E9} T... HDTV-720p")
    );
}

#[test]
fn should_truncate_titles_measuring_episode_title_bytes_middle() {
    let mut episodes = truncation_episodes();
    episodes[0].title = "Episode T\u{00E9}tle".into();
    let result = build(
        &truncation_config(),
        &episodes[..1],
        &nb_series(LOREM_LONG),
        &hdtv720_file(),
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        format!("{LOREM_LONG} - S01E01 - Episode T... HDTV-720p")
    );
}

// --- TruncatedReleaseGroupFixture ---

const LONG_GROUP: &str = "IWishIWasALittleBitTallerIWishIWasABallerIWishIHadAGirlWhoLookedGoodIWouldCallHerIWishIHadARabbitInAHatWithABatAndASixFourImpala";

fn truncated_group(format: &str) -> String {
    let mut config = config(MultiEpisodeStyle::Extend);
    config.standard_episode_format = format.into();
    let mut file = hdtv720_file();
    file.quality.quality = Quality::BLURAY_1080P;
    file.release_group = Some(LONG_GROUP.into());
    build_full(
        &config,
        &[nb_episode("Episode Title 1", 1, 1, None)],
        &nb_series("The Fantastic Life of Mr. Sisko"),
        &file,
        ".mkv",
        &[],
    )
}

#[test]
fn should_truncate_release_group_from_beginning() {
    let result = truncated_group(
        "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}-{ReleaseGroup:12}",
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        "The Fantastic Life of Mr. Sisko - S01E01 - Episode Title 1 Bluray-1080p-IWishIWas....mkv"
    );
}

#[test]
fn should_truncate_release_group_from_end() {
    let result = truncated_group(
        "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}-{ReleaseGroup:-17}",
    );
    assert!(result.len() <= 255);
    assert_eq!(
        result,
        "The Fantastic Life of Mr. Sisko - S01E01 - Episode Title 1 Bluray-1080p-...ASixFourImpala.mkv"
    );
}
