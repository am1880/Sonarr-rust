//! Tests for the naming-format validators (`FileNameValidation.cs`), the
//! sample-name validation (`FileNameValidationService.cs`) and the sample
//! names (`FileNameSampleService.cs`). Upstream has no fixtures for these;
//! the cases follow upstream's rules.

use pretty_assertions::assert_eq;
use sonarr_core::models::NamingConfig;
use sonarr_core::models::ParsedEpisodeInfo;
use sonarr_core::naming::validation::{
    is_valid_anime_episode_format, is_valid_daily_episode_format, is_valid_standard_episode_format,
    validate_anime_parsed, validate_daily_parsed, validate_format, validate_standard_parsed,
    FormatKind, INVALID_FILE_NAMES_MESSAGE,
};
use sonarr_core::naming::FileNameSampleService;

#[test]
fn episode_format_validators() {
    assert!(is_valid_standard_episode_format(
        "{Series Title} - S{season:00}E{episode:00}"
    ));
    assert!(is_valid_standard_episode_format(
        "{Series Title} - Season {season} Episode {episode}"
    ));
    assert!(is_valid_standard_episode_format("{Original Title}"));
    assert!(is_valid_standard_episode_format("{Original.Filename}"));
    assert!(!is_valid_standard_episode_format(
        "{Series Title} - {Episode Title}"
    ));
    assert!(!is_valid_standard_episode_format(
        "{Series Title} - {Air-Date}"
    ));

    assert!(is_valid_daily_episode_format("{Series Title} - {Air-Date}"));
    assert!(is_valid_daily_episode_format("{Series Title} - {Air Date}"));
    assert!(!is_valid_daily_episode_format("{Series Title}"));

    assert!(is_valid_anime_episode_format(
        "{Series Title} - {absolute:000}"
    ));
    assert!(is_valid_anime_episode_format(
        "{Series Title} - S{season:00}E{episode:00}"
    ));
    assert!(!is_valid_anime_episode_format("{Series Title}"));
}

#[test]
fn validate_format_messages() {
    let defaults = NamingConfig::default();
    for (kind, value) in [
        (
            FormatKind::StandardEpisode,
            defaults.standard_episode_format.as_str(),
        ),
        (
            FormatKind::DailyEpisode,
            defaults.daily_episode_format.as_str(),
        ),
        (
            FormatKind::AnimeEpisode,
            defaults.anime_episode_format.as_str(),
        ),
        (
            FormatKind::SeriesFolder,
            defaults.series_folder_format.as_str(),
        ),
        (
            FormatKind::SeasonFolder,
            defaults.season_folder_format.as_str(),
        ),
        (
            FormatKind::SpecialsFolder,
            defaults.specials_folder_format.as_str(),
        ),
        (FormatKind::CustomColonReplacement, ""),
        (FormatKind::CustomColonReplacement, "∶"),
    ] {
        assert_eq!(
            validate_format(kind, value),
            Vec::<String>::new(),
            "{kind:?}"
        );
    }

    assert_eq!(
        validate_format(FormatKind::StandardEpisode, ""),
        vec![
            "Must not be empty".to_string(),
            "Must contain season and episode numbers OR Original Title".to_string()
        ]
    );
    assert_eq!(
        validate_format(FormatKind::SeriesFolder, "Folder"),
        vec!["Must contain series title".to_string()]
    );
    assert!(validate_format(FormatKind::SeriesFolder, "{Series.CleanTitleYear}").is_empty());
    assert_eq!(
        validate_format(FormatKind::SeasonFolder, "Season"),
        vec!["Must contain season number".to_string()]
    );
    assert_eq!(
        validate_format(FormatKind::SpecialsFolder, "Extras"),
        vec!["Matches excluded subfolder pattern: Extras".to_string()]
    );
    assert_eq!(
        validate_format(FormatKind::SpecialsFolder, ".hidden"),
        vec!["Matches excluded subfolder pattern: .hidden".to_string()]
    );
    assert_eq!(
        validate_format(FormatKind::CustomColonReplacement, ":"),
        vec!["Contains illegal characters: :".to_string()]
    );
    assert_eq!(
        validate_format(FormatKind::StandardEpisode, "S{season}E{episode}\0"),
        vec!["Contains illegal characters: \0".to_string()]
    );
}

fn parsed(
    seasons: &[i32],
    episodes: &[i32],
    absolute: &[i32],
    air_date: Option<&str>,
) -> ParsedEpisodeInfo {
    ParsedEpisodeInfo {
        season_numbers: seasons.to_vec(),
        episode_numbers: episodes.to_vec(),
        absolute_episode_numbers: absolute.to_vec(),
        air_date: air_date.map(str::to_string),
        ..Default::default()
    }
}

fn renaming() -> NamingConfig {
    NamingConfig {
        rename_episodes: true,
        ..Default::default()
    }
}

#[test]
fn validates_sample_file_names_against_parsed_info() {
    let samples = FileNameSampleService::new();
    let config = renaming();

    let standard = samples.standard_sample(&config);
    assert_eq!(
        validate_standard_parsed(&standard, Some(&parsed(&[1], &[1], &[], None))),
        None
    );
    let failure = validate_standard_parsed(&standard, Some(&parsed(&[1], &[2], &[], None)))
        .expect("mismatch fails");
    assert_eq!(failure.property_name, "StandardEpisodeFormat");
    assert_eq!(failure.error_message, INVALID_FILE_NAMES_MESSAGE);
    assert!(validate_standard_parsed(&standard, None).is_some());

    let multi = samples.multi_episode_sample(&config);
    assert_eq!(
        validate_standard_parsed(&multi, Some(&parsed(&[1], &[3, 2, 1], &[], None))),
        None
    );

    let daily = samples.daily_sample(&config);
    assert_eq!(
        validate_daily_parsed(&daily, Some(&parsed(&[], &[], &[], Some("2013-10-30")))),
        None
    );
    assert!(
        validate_daily_parsed(&daily, Some(&parsed(&[], &[], &[], Some("2013-10-31")))).is_some()
    );

    let anime = samples.anime_sample(&config);
    assert_eq!(
        validate_anime_parsed(&anime, Some(&parsed(&[], &[], &[1], None))),
        None
    );
    assert!(validate_anime_parsed(&anime, Some(&parsed(&[], &[], &[2], None))).is_some());
    assert_eq!(
        validate_anime_parsed(&anime, Some(&parsed(&[1], &[1], &[], None))),
        None
    );
}

#[test]
fn sample_names() {
    let samples = FileNameSampleService::new();
    let config = renaming();

    assert_eq!(
        samples.standard_sample(&config).file_name,
        "The Series Title's! - S01E01 - Episode Title (1) WEBDL-1080p Proper"
    );
    assert_eq!(
        samples.multi_episode_sample(&config).file_name,
        "The Series Title's! - S01E01-E03 - Episode Title WEBDL-1080p Proper"
    );
    assert_eq!(
        samples.daily_sample(&config).file_name,
        "The Series Title's! - 2013-10-30 - Episode Title (1) WEBDL-1080p Proper"
    );
    assert_eq!(
        samples.anime_sample(&config).file_name,
        "The Series Title's! - S01E01 - Episode Title (1) WEBDL-1080p v2"
    );
    assert_eq!(samples.series_folder_sample(&config), "The Series Title's!");
    assert_eq!(samples.season_folder_sample(&config), "Season 1");
    assert_eq!(samples.specials_folder_sample(&config), "Specials");

    let mut media = renaming();
    media.standard_episode_format =
        "{Series.CleanTitle}.S{season:00}E{episode:00}.{MediaInfo VideoCodec}.{MediaInfo AudioCodec}.{MediaInfo AudioChannels}{.MediaInfo AudioLanguages}.{MediaInfo VideoDynamicRangeType}-{Release Group} {Custom Formats}".into();
    assert_eq!(
        samples.standard_sample(&media).file_name,
        "The.Series.Title's!.S01E01.AVC.DTS.5.1.[DE].-RlsGrp Surround Sound x264"
    );

    let mut empty = renaming();
    empty.standard_episode_format = String::new();
    assert_eq!(samples.standard_sample(&empty).file_name, "");
}
