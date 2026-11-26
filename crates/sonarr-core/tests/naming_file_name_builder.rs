//! Port of upstream `OrganizerTests/FileNameBuilderTests/FileNameBuilderFixture.cs`.

mod naming_common;

use std::cell::Cell;

use naming_common::*;
use pretty_assertions::assert_eq;
use sonarr_core::models::{
    ColonReplacementFormat, Episode, EpisodeFile, HdrFormat, MediaInfo, MediaInfoAudioStream,
    MediaInfoSubtitleStream, MultiEpisodeStyle, NamingConfig, Series, SeriesType,
};
use sonarr_core::naming::{FileNameBuilder, MediaInfoUpdater};

struct Fx {
    series: Series,
    episode1: Episode,
    file: EpisodeFile,
    config: NamingConfig,
}

impl Fx {
    fn new() -> Self {
        Self {
            series: nb_series("South Park"),
            episode1: nb_episode("City Sushi", 15, 6, Some(100)),
            file: hdtv720_file(),
            config: renaming_config(),
        }
    }

    fn standard(format: &str) -> Self {
        let mut fx = Self::new();
        fx.config.standard_episode_format = format.into();
        fx
    }

    fn build(&self) -> String {
        build(
            &self.config,
            std::slice::from_ref(&self.episode1),
            &self.series,
            &self.file,
        )
    }

    fn proper(&mut self) {
        self.file.quality.revision.version = 2;
    }

    fn real(&mut self) {
        self.file.quality.revision.real = 1;
    }

    fn media_info(
        &mut self,
        audio_languages: &str,
        subtitles: &str,
        hdr: HdrFormat,
        revision: i32,
    ) {
        self.file.media_info = Some(MediaInfo {
            video_format: Some("h264".into()),
            audio_streams: audio_languages
                .split('/')
                .map(|l| MediaInfoAudioStream {
                    format: Some("dts".into()),
                    channels: 6,
                    language: Some(l.into()),
                    ..Default::default()
                })
                .collect(),
            subtitle_streams: subtitles
                .split('/')
                .map(|l| MediaInfoSubtitleStream {
                    language: Some(l.into()),
                    ..Default::default()
                })
                .collect(),
            video_bit_depth: 8,
            video_hdr_format: hdr,
            schema_revision: revision,
            ..Default::default()
        });
    }
}

fn audio(format: &str, language: &str, channels: i32) -> MediaInfoAudioStream {
    MediaInfoAudioStream {
        format: Some(format.into()),
        language: Some(language.into()),
        channels,
        ..Default::default()
    }
}

fn subs(languages: &[&str]) -> Vec<MediaInfoSubtitleStream> {
    languages
        .iter()
        .map(|l| MediaInfoSubtitleStream {
            language: Some((*l).into()),
            ..Default::default()
        })
        .collect()
}

#[test]
fn should_replace_series_title_with_separators_and_casing() {
    for (format, expected) in [
        ("{Series Title}", "South Park"),
        ("{Series_Title}", "South_Park"),
        ("{Series.Title}", "South.Park"),
        ("{Series-Title}", "South-Park"),
        ("{SERIES TITLE}", "SOUTH PARK"),
        ("{sErIES-tItLE}", "South-Park"),
        ("{series title}", "south park"),
    ] {
        assert_eq!(Fx::standard(format).build(), expected, "{format}");
    }
}

#[test]
fn should_cleanup_series_title() {
    let mut fx = Fx::standard("{Series.CleanTitle}");
    fx.series.title = "South Park (1997)".into();
    assert_eq!(fx.build(), "South.Park.1997");
}

#[test]
fn should_replace_episode_title() {
    assert_eq!(Fx::standard("{Episode Title}").build(), "City Sushi");
    assert_eq!(Fx::standard("{ePisOde-TitLe}").build(), "City-Sushi");
}

#[test]
fn should_replace_season_and_episode_numbers() {
    for (format, expected) in [
        ("{season}x{episode}", "1x6"),
        ("{season:00}x{episode}", "01x6"),
        ("{season}x{episode:00}", "1x06"),
    ] {
        let mut fx = Fx::standard(format);
        fx.episode1.season_number = 1;
        assert_eq!(fx.build(), expected, "{format}");
    }
}

#[test]
fn should_replace_quality_tokens() {
    assert_eq!(Fx::standard("{Quality Title}").build(), "HDTV-720p");

    let mut fx = Fx::standard("{Quality Proper}");
    fx.proper();
    assert_eq!(fx.build(), "Proper");

    let mut fx = Fx::standard("{Quality Real}");
    fx.real();
    assert_eq!(fx.build(), "REAL");
}

#[test]
fn should_replace_all_contents_in_pattern() {
    let fx = Fx::standard(
        "{Series Title} - S{season:00}E{episode:00} - {Episode Title} [{Quality Title}]",
    );
    assert_eq!(fx.build(), "South Park - S15E06 - City Sushi [HDTV-720p]");
}

#[test]
fn should_escape_token_in_format() {
    for (format, expected) in [
        ("Some Escaped {{ String", "Some Escaped { String"),
        ("Some Escaped }} String", "Some Escaped } String"),
        (
            "Some Escaped {{Series Title}} String",
            "Some Escaped {Series Title} String",
        ),
        (
            "Some Escaped {{{Series Title}}} String",
            "Some Escaped {South Park} String",
        ),
    ] {
        assert_eq!(Fx::standard(format).build(), expected, "{format}");
    }
}

#[test]
fn should_escape_token_in_title() {
    let mut fx = Fx::standard("Some Unescaped {Series Title} String");
    fx.series.title = "My {Quality Full} Title".into();
    assert_eq!(fx.build(), "Some Unescaped My {Quality Full} Title String");
}

#[test]
fn use_file_name_when_scene_name_is_null() {
    let mut fx = Fx::new();
    fx.config.rename_episodes = false;
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30 Rock - S01E01 - Test");
}

#[test]
fn use_path_when_scene_name_and_relative_path_are_null() {
    let mut fx = Fx::new();
    fx.config.rename_episodes = false;
    fx.file.relative_path = String::new();
    fx.file.path = Some("/C/Test/Unsorted/Series - S01E01 - Test".into());
    assert_eq!(fx.build(), "Series - S01E01 - Test");
}

#[test]
fn use_file_name_when_scene_name_is_not_null() {
    let mut fx = Fx::new();
    fx.config.rename_episodes = false;
    fx.file.scene_name = Some("30.Rock.S01E01.xvid-LOL".into());
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30.Rock.S01E01.xvid-LOL");
}

#[test]
fn should_replace_illegal_characters_when_renaming_is_disabled() {
    let mut fx = Fx::new();
    fx.config.rename_episodes = false;
    fx.config.replace_illegal_characters = true;
    fx.config.colon_replacement_format = ColonReplacementFormat::Smart;
    fx.file.scene_name = Some("30.Rock.S01E01.xvid:LOL".into());
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30.Rock.S01E01.xvid-LOL");
}

#[test]
fn should_use_air_date_if_series_is_daily_and_not_a_special() {
    let mut fx = Fx::new();
    fx.config.daily_episode_format = "{Series Title} - {air-date} - {Episode Title}".into();
    fx.series.title = "The Daily Show with Jon Stewart".into();
    fx.series.series_type = SeriesType::Daily;
    fx.episode1.air_date = Some("2012-12-13".into());
    fx.episode1.title = "Kristen Stewart".into();
    fx.episode1.season_number = 1;
    fx.episode1.episode_number = 5;
    fx.file.season_number = 1;
    assert_eq!(
        fx.build(),
        "The Daily Show with Jon Stewart - 2012-12-13 - Kristen Stewart"
    );
}

#[test]
fn should_use_standard_if_series_is_daily_special() {
    let mut fx = Fx::standard("{Series Title} - S{season:00}E{episode:00} - {Episode Title}");
    fx.series.title = "The Daily Show with Jon Stewart".into();
    fx.series.series_type = SeriesType::Daily;
    fx.episode1.air_date = Some("2012-12-13".into());
    fx.episode1.title = "Kristen Stewart".into();
    fx.episode1.season_number = 0;
    fx.episode1.episode_number = 5;
    fx.file.season_number = 0;
    assert_eq!(
        fx.build(),
        "The Daily Show with Jon Stewart - S00E05 - Kristen Stewart"
    );
}

#[test]
fn should_set_airdate_to_unknown_if_not_available() {
    let mut fx = Fx::new();
    fx.config.daily_episode_format = "{Series Title} - {Air-Date} - {Episode Title}".into();
    fx.series.title = "The Daily Show with Jon Stewart".into();
    fx.series.series_type = SeriesType::Daily;
    fx.episode1.air_date = None;
    fx.episode1.title = "Kristen Stewart".into();
    fx.episode1.season_number = 1;
    fx.episode1.episode_number = 5;
    fx.file.season_number = 1;
    assert_eq!(
        fx.build(),
        "The Daily Show with Jon Stewart - Unknown - Kristen Stewart"
    );
}

#[test]
fn should_not_clean_episode_title_if_there_is_only_one() {
    let mut fx = Fx::standard("{Episode Title}");
    fx.episode1.title = "City Sushi (1)".into();
    assert_eq!(fx.build(), "City Sushi (1)");
}

#[test]
fn should_replace_release_group() {
    assert_eq!(Fx::standard("{Release Group}").build(), "SonarrTest");
}

#[test]
fn should_be_able_to_use_original_title() {
    let mut fx = Fx::standard("{Series Title} - {Original Title}");
    fx.series.title = "30 Rock".into();
    fx.file.scene_name = Some("30.Rock.S01E01.xvid-LOL".into());
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30 Rock - 30.Rock.S01E01.xvid-LOL");
}

#[test]
fn should_trim_periods_and_question_marks_from_end_of_episode_title() {
    for title in ["Part 1.", "Part 1?"] {
        let mut config = renaming_config();
        config.standard_episode_format =
            "{Series Title} - S{season:00}E{episode:00} - {Episode Title}".into();
        config.multi_episode_style = MultiEpisodeStyle::Scene;
        let episode = nb_episode(title, 6, 6, None);
        assert_eq!(
            build(
                &config,
                &[episode],
                &plain_series("30 Rock"),
                &hdtv720_file()
            ),
            "30 Rock - S06E06 - Part 1",
            "{title}"
        );
    }
}

#[test]
fn should_replace_double_and_triple_period_with_single_period() {
    for series_title in ["Chicago P.D.", "Chicago P.D.."] {
        let mut config = renaming_config();
        config.standard_episode_format =
            "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}".into();
        let episode = nb_episode("Part 1", 6, 6, None);
        assert_eq!(
            build(
                &config,
                &[episode],
                &plain_series(series_title),
                &hdtv720_file()
            ),
            "Chicago.P.D.S06E06.Part.1",
            "{series_title}"
        );
    }
}

#[test]
fn should_not_replace_absolute_numbering_when_series_is_not_anime() {
    let fx = Fx::standard("{Series.Title}.S{season:00}E{episode:00}.{absolute:00}.{Episode.Title}");
    assert_eq!(fx.build(), "South.Park.S15E06.City.Sushi");
}

#[test]
fn should_replace_anime_numbering() {
    for (format, expected) in [
        (
            "{Series.Title}.S{season:00}E{episode:00}.{absolute:00}.{Episode.Title}",
            "South.Park.S15E06.100.City.Sushi",
        ),
        (
            "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}",
            "South.Park.S15E06.City.Sushi",
        ),
        (
            "{Series.Title}.{absolute:00}.{Episode.Title}",
            "South.Park.100.City.Sushi",
        ),
        (
            "{Series.Title}.{season}x{episode:00}.{absolute:000}\\{Series.Title}.S{season:00}E{episode:00}.{absolute:00}.{Episode.Title}",
            "South.Park.15x06.100/South.Park.S15E06.100.City.Sushi",
        ),
        (
            "{Series Title} Season {season:0000} Episode {episode:0000}\\{Series.Title}.S{season:00}E{episode:00}.{absolute:00}.{Episode.Title}",
            "South Park Season 0015 Episode 0006/South.Park.S15E06.100.City.Sushi",
        ),
    ] {
        let mut fx = Fx::new();
        fx.series.series_type = SeriesType::Anime;
        fx.config.anime_episode_format = format.into();
        assert_eq!(fx.build(), expected, "{format}");
    }
}

#[test]
fn should_use_standard_naming_when_anime_episode_has_no_absolute_number() {
    let mut fx = Fx::new();
    fx.series.series_type = SeriesType::Anime;
    fx.episode1.absolute_episode_number = None;
    fx.config.standard_episode_format =
        "{Series Title} - {season:0}x{episode:00} - {Episode Title}".into();
    fx.config.anime_episode_format = "{Series Title} - {absolute:000} - {Episode Title}".into();
    assert_eq!(fx.build(), "South Park - 15x06 - City Sushi");
}

#[test]
fn should_include_affixes_if_value_not_empty() {
    let fx =
        Fx::standard("{Series.Title}.S{season:00}E{episode:00}{_Episode.Title_}{Quality.Title}");
    assert_eq!(fx.build(), "South.Park.S15E06_City.Sushi_HDTV-720p");
}

#[test]
fn should_not_include_affixes_if_value_empty() {
    let mut fx = Fx::standard("{Series.Title}.S{season:00}E{episode:00}{_Episode.Title_}");
    fx.episode1.title = String::new();
    assert_eq!(fx.build(), "South.Park.S15E06");
}

#[test]
fn should_format_mediainfo_properly() {
    let mut fx =
        Fx::standard("{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MEDIAINFO.FULL}");
    fx.file.media_info = Some(MediaInfo {
        video_format: Some("h264".into()),
        audio_streams: vec![audio("dts", "eng", 0), audio("dts", "spa", 0)],
        subtitle_streams: subs(&["eng", "spa", "ita"]),
        ..Default::default()
    });
    assert_eq!(
        fx.build(),
        "South.Park.S15E06.City.Sushi.H264.DTS[EN+ES].[EN+ES+IT]"
    );
}

#[test]
fn should_format_languagecodes_properly() {
    for (language, code) in [
        ("nob", "NB"),
        ("swe", "SV"),
        ("zho", "ZH"),
        ("chi", "ZH"),
        ("fre", "FR"),
        ("rum", "RO"),
        ("per", "FA"),
        ("ger", "DE"),
        ("gsw", "DE"),
        ("cze", "CS"),
        ("ice", "IS"),
        ("dut", "NL"),
        ("nor", "NO"),
        ("geo", "KA"),
        ("kat", "KA"),
        ("gle", "GA"),
    ] {
        let mut fx = Fx::standard(
            "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MEDIAINFO.FULL}",
        );
        fx.file.media_info = Some(MediaInfo {
            video_format: Some("h264".into()),
            audio_streams: vec![audio("dts", "eng", 6)],
            subtitle_streams: subs(&[language]),
            schema_revision: 3,
            ..Default::default()
        });
        assert_eq!(
            fx.build(),
            format!("South.Park.S15E06.City.Sushi.H264.DTS.[{code}]"),
            "{language}"
        );
    }
}

#[test]
fn should_exclude_english_in_mediainfo_audio_language() {
    let mut fx =
        Fx::standard("{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MEDIAINFO.FULL}");
    fx.file.media_info = Some(MediaInfo {
        video_format: Some("h264".into()),
        audio_streams: vec![audio("dts", "eng", 0)],
        subtitle_streams: subs(&["eng", "spa", "ita"]),
        ..Default::default()
    });
    assert_eq!(
        fx.build(),
        "South.Park.S15E06.City.Sushi.H264.DTS.[EN+ES+IT]"
    );
}

#[test]
#[ignore = "not currently supported (ignored upstream too)"]
fn should_remove_duplicate_non_word_characters() {
    let mut fx = Fx::standard("{Series.Title}.{season}x{episode:00}");
    fx.series.title = "Venture Bros.".into();
    assert_eq!(fx.build(), "Venture.Bros.15x06");
}

#[test]
fn should_use_existing_filename_when_scene_name_is_not_available() {
    let mut fx = Fx::standard("{Original Title}");
    fx.file.scene_name = None;
    fx.file.relative_path = "existing.file.mkv".into();
    assert_eq!(fx.build(), "existing.file");
}

#[test]
fn should_be_able_to_use_only_original_title() {
    let mut fx = Fx::standard("{Original Title}");
    fx.series.title = "30 Rock".into();
    fx.file.scene_name = Some("30.Rock.S01E01.xvid-LOL".into());
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30.Rock.S01E01.xvid-LOL");
}

#[test]
fn should_allow_separator_between_season_and_episode() {
    assert_eq!(
        Fx::standard("{Series.Title}.S{season:00}.E{episode:00}.{Episode.Title}").build(),
        "South.Park.S15.E06.City.Sushi"
    );
    assert_eq!(
        Fx::standard("{Series Title} - S{season:00} E{episode:00} - {Episode Title}").build(),
        "South Park - S15 E06 - City Sushi"
    );
}

#[test]
fn should_replace_quality_proper_with_v2_for_anime_v2() {
    let mut fx = Fx::new();
    fx.series.series_type = SeriesType::Anime;
    fx.config.anime_episode_format = "{Quality Proper}".into();
    fx.proper();
    assert_eq!(fx.build(), "v2");
}

#[test]
fn should_not_include_quality_proper_when_release_is_not_a_proper() {
    assert_eq!(
        Fx::standard("{Quality Title} {Quality Proper}").build(),
        "HDTV-720p"
    );
}

#[test]
fn should_wrap_proper_in_square_brackets() {
    let format = "{Series Title} - S{season:00}E{episode:00} [{Quality Title}] {[Quality Proper]}";
    let mut fx = Fx::standard(format);
    fx.proper();
    assert_eq!(fx.build(), "South Park - S15E06 [HDTV-720p] [Proper]");

    assert_eq!(
        Fx::standard(format).build(),
        "South Park - S15E06 [HDTV-720p]"
    );
}

#[test]
fn should_replace_quality_full() {
    let format = "{Series Title} - S{season:00}E{episode:00} [{Quality Full}]";
    assert_eq!(
        Fx::standard(format).build(),
        "South Park - S15E06 [HDTV-720p]"
    );

    let mut fx = Fx::standard(format);
    fx.proper();
    assert_eq!(fx.build(), "South Park - S15E06 [HDTV-720p Proper]");

    let mut fx = Fx::standard(format);
    fx.real();
    assert_eq!(fx.build(), "South Park - S15E06 [HDTV-720p REAL]");
}

#[test]
fn should_trim_extra_separators_from_end_when_quality_proper_is_not_included() {
    for sep in [' ', '-', '.', '_'] {
        let format = format!("{{Quality{sep}Title}}{sep}{{Quality{sep}Proper}}");
        assert_eq!(Fx::standard(&format).build(), "HDTV-720p", "{format}");
    }
}

#[test]
fn should_trim_extra_separators_from_middle_when_quality_proper_is_not_included() {
    for sep in [' ', '-', '.', '_'] {
        let format =
            format!("{{Quality{sep}Title}}{sep}{{Quality{sep}Proper}}{sep}{{Episode{sep}Title}}");
        assert_eq!(
            Fx::standard(&format).build(),
            format!("HDTV-720p{sep}City{sep}Sushi"),
            "{format}"
        );
    }
}

#[test]
fn should_not_require_a_separator_between_tokens() {
    let mut fx = Fx::new();
    fx.series.series_type = SeriesType::Anime;
    fx.config.anime_episode_format = "[{Release Group}]{Series.CleanTitle}.{absolute:000}".into();
    assert_eq!(fx.build(), "[SonarrTest]South.Park.100");
}

#[test]
fn should_be_able_to_use_original_filename_only() {
    let mut fx = Fx::standard("{Original Filename}");
    fx.series.title = "30 Rock".into();
    fx.file.scene_name = Some("30.Rock.S01E01.xvid-LOL".into());
    fx.file.relative_path = "30 Rock - S01E01 - Test".into();
    assert_eq!(fx.build(), "30 Rock - S01E01 - Test");
}

#[test]
fn should_use_sonarr_as_release_group_when_not_available() {
    let mut fx = Fx::standard("{Release Group}");
    fx.file.release_group = None;
    assert_eq!(fx.build(), "Sonarr");
}

#[test]
fn should_not_use_sonarr_as_release_group_if_pattern_has_separator() {
    for pattern in [
        "{Episode Title}{-Release Group}",
        "{Episode Title}{ Release Group}",
        "{Episode Title}{ [Release Group]}",
    ] {
        let mut fx = Fx::standard(pattern);
        fx.file.release_group = None;
        assert_eq!(fx.build(), "City Sushi", "{pattern}");
    }
}

#[test]
fn should_use_existing_casing_for_release_group() {
    for group in ["0SEC", "2HD", "IMMERSE"] {
        let mut fx = Fx::standard("{Release Group}");
        fx.file.release_group = Some(group.into());
        assert_eq!(fx.build(), group);
    }
}

#[test]
fn should_replace_all_tokens_for_different_cultures() {
    // Upstream switches the thread culture (en-US, fr-FR, az, tr-TR); Rust
    // formatting is culture-invariant, so one run covers all of them.
    let mut fx = Fx::standard("{MediaInfo AudioLanguages}");
    fx.file.release_group = None;
    fx.media_info("eng/deu", "eng/spa/ita", HdrFormat::None, 5);
    assert_eq!(fx.build(), "[EN+DE]");
}

#[test]
fn should_format_audio_languages() {
    for (languages, expected) in [("eng", ""), ("eng/deu", "[EN+DE]")] {
        let mut fx = Fx::standard("{MediaInfo AudioLanguages}");
        fx.file.release_group = None;
        fx.media_info(languages, "eng/spa/ita", HdrFormat::None, 5);
        assert_eq!(fx.build(), expected, "{languages}");
    }
}

#[test]
fn should_format_audio_languages_all() {
    for (languages, expected) in [("eng", "[EN]"), ("eng/deu", "[EN+DE]")] {
        let mut fx = Fx::standard("{MediaInfo AudioLanguagesAll}");
        fx.file.release_group = None;
        fx.media_info(languages, "eng/spa/ita", HdrFormat::None, 5);
        assert_eq!(fx.build(), expected, "{languages}");
    }
}

#[test]
fn should_format_subtitle_languages_all() {
    for (subtitles, format, expected) in [
        ("eng/deu", "", "[EN+DE]"),
        ("eng/nld/deu", "", "[EN+NL+DE]"),
        ("eng/deu", ":DE", "[DE]"),
        ("eng/nld/deu", ":EN+NL", "[EN+NL]"),
        ("eng/nld/deu", ":NL+EN", "[NL+EN]"),
        ("eng/nld/deu", ":-NL", "[EN+DE]"),
        ("eng/nld/deu", ":DE+", "[DE+-]"),
        ("eng/nld/deu", ":DE+NO.", "[DE]."),
        ("eng/nld/deu", ":-EN-", "[NL+DE]-"),
    ] {
        let mut fx = Fx::standard(&format!("{{MediaInfo SubtitleLanguages{format}}}End"));
        fx.file.release_group = None;
        fx.media_info("eng", subtitles, HdrFormat::None, 5);
        assert_eq!(fx.build(), format!("{expected}End"), "{subtitles} {format}");
    }
}

#[test]
fn should_include_hdr_for_mediainfo_videodynamicrange_with_valid_properties() {
    for (hdr, expected) in [
        (HdrFormat::None, "South.Park.S15E06.City.Sushi"),
        (HdrFormat::Hlg10, "South.Park.S15E06.City.Sushi.HDR"),
        (HdrFormat::Hdr10, "South.Park.S15E06.City.Sushi.HDR"),
    ] {
        let mut fx = Fx::standard(
            "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MediaInfo VideoDynamicRange}",
        );
        fx.media_info("eng", "eng/spa/ita", hdr, 5);
        assert_eq!(fx.build(), expected, "{hdr:?}");
    }
}

/// Builds with a counting media-info updater; returns (name, update calls).
fn build_counting_updates(fx: &Fx, result: Option<MediaInfo>) -> (String, usize) {
    let calls = Cell::new(0usize);
    let updater = |_: &EpisodeFile, _: &Series| {
        calls.set(calls.get() + 1);
        result.clone()
    };
    let updater: MediaInfoUpdater<'_> = &updater;
    let name = FileNameBuilder::new(&fx.config)
        .with_media_info_updater(updater)
        .build_file_name(
            std::slice::from_ref(&fx.episode1),
            &fx.series,
            &fx.file,
            "",
            &[],
        )
        .expect("file name builds");
    (name, calls.get())
}

const DYNAMIC_RANGE_FORMAT: &str =
    "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MediaInfo VideoDynamicRange}";

#[test]
fn should_update_media_info_if_token_configured_and_revision_is_old() {
    let mut fx = Fx::standard(DYNAMIC_RANGE_FORMAT);
    fx.media_info("eng", "eng/spa/ita", HdrFormat::None, 3);
    assert_eq!(build_counting_updates(&fx, None).1, 1);
}

#[test]
fn should_not_update_media_info_if_no_series_path_available() {
    let mut fx = Fx::standard(DYNAMIC_RANGE_FORMAT);
    fx.media_info("eng", "eng/spa/ita", HdrFormat::None, 3);
    fx.series.path = String::new();
    assert_eq!(build_counting_updates(&fx, None).1, 0);
}

#[test]
fn should_not_update_media_info_if_token_not_configured_and_revision_is_old() {
    let mut fx = Fx::standard("{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}");
    fx.media_info("eng", "eng/spa/ita", HdrFormat::None, 3);
    assert_eq!(build_counting_updates(&fx, None).1, 0);
}

#[test]
fn should_not_update_media_info_if_token_configured_and_revision_is_current_or_newer() {
    for revision in [5, 8] {
        let mut fx = Fx::standard(DYNAMIC_RANGE_FORMAT);
        fx.media_info("eng", "eng/spa/ita", HdrFormat::None, revision);
        assert_eq!(build_counting_updates(&fx, None).1, 0, "{revision}");
    }
}

#[test]
fn should_use_updated_media_info_if_token_configured_and_revision_is_old() {
    for format in [
        "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MediaInfo VideoDynamicRange}",
        "{Series.Title}.S{season:00}E{episode:00}.{Episode.Title}.{MediaInfo.VideoDynamicRange}",
    ] {
        let mut fx = Fx::standard(format);
        fx.media_info("eng", "eng/spa/ita", HdrFormat::None, 3);
        let updated = MediaInfo {
            video_format: Some("AVC".into()),
            audio_streams: vec![audio("dts", "eng", 6)],
            subtitle_streams: subs(&["eng", "esp", "ita"]),
            video_bit_depth: 10,
            video_colour_primaries: Some("bt2020".into()),
            video_transfer_characteristics: Some("PQ".into()),
            video_hdr_format: HdrFormat::Pq10,
            schema_revision: 5,
            ..Default::default()
        };
        let (name, calls) = build_counting_updates(&fx, Some(updated));
        assert_eq!(calls, 1, "{format}");
        assert!(name.ends_with("HDR"), "{format}: {name}");
    }
}

#[test]
fn should_replace_release_hash() {
    let mut fx = Fx::standard("{Release Hash}");
    fx.file.release_hash = Some("ABCDEFGH".into());
    assert_eq!(fx.build(), "ABCDEFGH");

    let mut fx = Fx::standard("{Release Hash}");
    fx.file.release_hash = None;
    assert_eq!(fx.build(), "");
}

#[test]
fn should_maintain_ellipsis_in_naming_format() {
    let fx = Fx::standard("{Series.Title}.S{season:00}.E{episode:00}...{Episode.CleanTitle}");
    assert_eq!(fx.build(), "South.Park.S15.E06...City.Sushi");
}
