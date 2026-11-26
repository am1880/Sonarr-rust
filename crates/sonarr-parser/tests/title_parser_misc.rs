//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (IsPossibleSpecialEpisodeFixture, ParserFixture, SceneCheckerFixture, SeasonTitleParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `ParserFixture.should_parse_series_name`.
const SHOULD_PARSE_SERIES_NAME: &[(&str, &str)] = &[
    ("Series Title - 4x05 - Title", "seriestitle"),
    ("Series & Title - 4x05 - Title", "seriestitle"),
    ("Bad Format", "badformat"),
    ("Mad Series - Season 1 [Bluray720p]", "madseries"),
    ("Mad Series - Season 1 [Bluray1080p]", "madseries"),
    ("The Daily Series -", "thedailyseries"),
    ("The Series Bros. (2006)", "theseriesbros2006"),
    ("Series (2011)", "series2011"),
    ("Series Time S02 720p HDTV x264 CRON", "seriestime"),
    ("Series Title 0", "seriestitle0"),
    ("Series of the Day", "seriesday"),
    ("Series of the Day 2", "seriesday2"),
    (
        "[ www.Torrenting.com ] - Series.S03E14.720p.HDTV.X264-DIMENSION",
        "series",
    ),
    (
        "www.Torrenting.com - Series.S03E14.720p.HDTV.X264-DIMENSION",
        "series",
    ),
    ("Series S02E09 HDTV x264-2HD [eztv]-[rarbg.com]", "series"),
    ("Series.911.S01.DVDRip.DD2.0.x264-DEEP", "series 911"),
    (
        "www.Torrenting.org - Series.S03E14.720p.HDTV.X264-DIMENSION",
        "series",
    ),
];

#[test]
fn should_parse_series_name() {
    run(
        "ParserFixture.should_parse_series_name",
        SHOULD_PARSE_SERIES_NAME,
        |(t, title)| {
            check!(
                clean_series_title(&parse_series_name(t)),
                clean_series_title(title)
            );
            Ok(())
        },
    );
}

/// Upstream `ParserFixture.should_parse_series_title_info`.
const SHOULD_PARSE_SERIES_TITLE_INFO: &[(&str, &str, i32)] = &[
    ("Series S03E14 720p HDTV X264-DIMENSION", "Series", 0),
    ("Series.S03E14.720p.HDTV.X264-DIMENSION", "Series", 0),
    ("Series-S03E14-720p-HDTV-X264-DIMENSION", "Series", 0),
    ("Series_S03E14_720p_HDTV_X264-DIMENSION", "Series", 0),
    (
        "Series 2022 S03E14 720p HDTV X264-DIMENSION",
        "Series",
        2022,
    ),
    (
        "Series (2022) S03E14 720p HDTV X264-DIMENSION",
        "Series",
        2022,
    ),
    (
        "Series.2022.S03E14.720p.HDTV.X264-DIMENSION",
        "Series",
        2022,
    ),
    (
        "Series-2022-S03E14-720p-HDTV-X264-DIMENSION",
        "Series",
        2022,
    ),
    (
        "Series_2022_S03E14_720p_HDTV_X264-DIMENSION",
        "Series",
        2022,
    ),
    ("1234 S03E14 720p HDTV X264-DIMENSION", "1234", 0),
    ("1234.S03E14.720p.HDTV.X264-DIMENSION", "1234", 0),
    ("1234-S03E14-720p-HDTV-X264-DIMENSION", "1234", 0),
    ("1234_S03E14_720p_HDTV_X264-DIMENSION", "1234", 0),
    ("1234 2022 S03E14 720p HDTV X264-DIMENSION", "1234", 2022),
    ("1234 (2022) S03E14 720p HDTV X264-DIMENSION", "1234", 2022),
    ("1234.2022.S03E14.720p.HDTV.X264-DIMENSION", "1234", 2022),
    ("1234-2022-S03E14-720p-HDTV-X264-DIMENSION", "1234", 2022),
    ("1234_2022_S03E14_720p_HDTV_X264-DIMENSION", "1234", 2022),
];

#[test]
fn should_parse_series_title_info() {
    run(
        "ParserFixture.should_parse_series_title_info",
        SHOULD_PARSE_SERIES_TITLE_INFO,
        |(t, without_year, year)| {
            let r = parse(t)?;
            check!(r.series_title_info.title_without_year, *without_year);
            check!(r.series_title_info.year, *year);
            Ok(())
        },
    );
}

/// Upstream `ParserFixture.should_clean_up_invalid_path_characters`.
const SHOULD_CLEAN_UP_INVALID_PATH_CHARACTERS: &[&str] =
    &["Sonar TV - Series Title : 02 Road From Code [S04].mp4"];

#[test]
fn should_clean_up_invalid_path_characters() {
    run(
        "ParserFixture.should_clean_up_invalid_path_characters",
        SHOULD_CLEAN_UP_INVALID_PATH_CHARACTERS,
        |t| {
            let _ = parse_title(t);
            Ok(())
        },
    );
}

/// Upstream `ParserFixture.should_remove_request_info_from_title`.
const SHOULD_REMOVE_REQUEST_INFO_FROM_TITLE: &[(&str, &str)] = &[(
    "[scnzbefnet][509103] 2.Developers.Series.S03E18.720p.HDTV.X264-DIMENSION",
    "2 Developers Series",
)];

#[test]
fn should_remove_request_info_from_title() {
    run(
        "ParserFixture.should_remove_request_info_from_title",
        SHOULD_REMOVE_REQUEST_INFO_FROM_TITLE,
        |(t, title)| {
            check!(parse(t)?.series_title, *title);
            Ok(())
        },
    );
}

/// Upstream `ParserFixture.should_parse_releasetitle`.
const SHOULD_PARSE_RELEASETITLE: &[(&str, &str)] = &[(
    "Series.S01E02.Chained.Title.mkv",
    "Series.S01E02.Chained.Title",
)];

#[test]
fn should_parse_releasetitle() {
    run(
        "ParserFixture.should_parse_releasetitle",
        SHOULD_PARSE_RELEASETITLE,
        |(t, title)| {
            check!(parse(t)?.release_title, *title);
            Ok(())
        },
    );
}

/// Upstream `ParserFixture.should_parse_multiple_series_titles`.
const SHOULD_PARSE_MULTIPLE_SERIES_TITLES: &[(&str, &[&str])] = &[
    ("Босх: Спадок (S2E1) / Series: Legacy (S2E1) (2023) WEB-DL 1080p Ukr/Eng | sub Eng", &["Босх: Спадок", "Series: Legacy"]),
    ("Босх: Спадок / Series: Legacy / S2E1-4 of 10 (2023) WEB-DL 1080p Ukr/Eng | sub Eng", &["Босх: Спадок", "Series: Legacy"]),
    ("Босх: Спадок AKA Series: Legacy S02 1080p NF WEB-DL Dual- Audio DD+ 5.1 Atmos H.264-APEX", &["Босх: Спадок", "Series: Legacy"]),
    ("Босх.Спадок.AKA.Series.Legacy.S02.1080p.NF.WEB-DL.DUAL.DDP5.1.Atmos.H.264-APEX", &["Босх Спадок", "Series Legacy"]),
    ("[Judas] Series E (Series J) (Season 04) [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs] (Batch)", &["Series E", "Series J"]),
    ("Serie / Series [S01E02] [MULTI] [1080p] [HMAX] [WEB-DL] [H.264] [DDP5.1.Atmos-K83] [Lektor i Napisy PL]", &["Serie", "Series"]),
];

#[test]
fn should_parse_multiple_series_titles() {
    run(
        "ParserFixture.should_parse_multiple_series_titles",
        SHOULD_PARSE_MULTIPLE_SERIES_TITLES,
        |(t, titles)| {
            let r = parse(t)?;
            check!(
                sorted_str(&r.series_title_info.all_titles),
                sorted_str(titles)
            );
            Ok(())
        },
    );
}

/// Upstream `IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_true`.
const ISPOSSIBLESPECIALEPISODE_SHOULD_BE_TRUE: &[&str] = &[
    "Title.the.Series.S02.Special-Inside.Chesters.Mill.HDTV.x264-BAJSKORV",
    "Title.the.Series.S02.Special-Inside.Chesters.Mill.720p.HDTV.x264-BAJSKORV",
    "Title.the.Series.S05.Special.HDTV.x264-2HD",
];

#[test]
fn ispossiblespecialepisode_should_be_true() {
    run(
        "IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_true",
        ISPOSSIBLESPECIALEPISODE_SHOULD_BE_TRUE,
        |t| {
            check!(parse(t)?.is_possible_special_episode(), true);
            Ok(())
        },
    );
}

/// Upstream `IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_true_if_e00_special`.
const ISPOSSIBLESPECIALEPISODE_SHOULD_BE_TRUE_IF_E00_SPECIAL: &[&str] =
    &["Title.the.Series.S11E00.A.Christmas.Carol.Special.720p.HDTV-FieldOfView"];

#[test]
fn ispossiblespecialepisode_should_be_true_if_e00_special() {
    run(
        "IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_true_if_e00_special",
        ISPOSSIBLESPECIALEPISODE_SHOULD_BE_TRUE_IF_E00_SPECIAL,
        |t| {
            check!(parse(t)?.is_possible_special_episode(), true);
            Ok(())
        },
    );
}

/// Upstream `IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_false_for_Special_in_title`.
const ISPOSSIBLESPECIALEPISODE_SHOULD_BE_FALSE_FOR_SPECIAL_IN_TITLE: &[&str] =
    &["Big.Special.Show.S05.HDTV.x264-2HD"];

#[test]
fn ispossiblespecialepisode_should_be_false_for_special_in_title() {
    run("IsPossibleSpecialEpisodeFixture.IsPossibleSpecialEpisode_should_be_false_for_Special_in_title", ISPOSSIBLESPECIALEPISODE_SHOULD_BE_FALSE_FOR_SPECIAL_IN_TITLE, |t| {
    check!(parse(t)?.is_possible_special_episode(), false);
        Ok(())
    });
}

/// Upstream `SceneCheckerFixture.should_return_true_for_scene_names`.
const SHOULD_RETURN_TRUE_FOR_SCENE_NAMES: &[&str] = &[
    "Series.Title.S04E13.Helen.Keller.The.Musical.720p.WEBRip.AAC2.0.H.264-GC",
    "Series.Title.S07E02.720p.WEB-DL.DD5.1.H.264-pcsyndicate",
    "Series.Title.2009.S05E06.Baby.Shower.720p.WEB-DL.DD5.1.H.264-iT00NZ",
    "Series.Title.S04E17.720p.HDTV.X264-DIMENSION",
    "Series.Title.S04.720p.HDTV.X264-DIMENSION",
];

#[ignore = "depends on quality parsing (CleanQualityBracketsRegex / quality check), owned by the quality module; passes once parse_quality is ported"]
#[test]
fn should_return_true_for_scene_names() {
    run(
        "SceneCheckerFixture.should_return_true_for_scene_names",
        SHOULD_RETURN_TRUE_FOR_SCENE_NAMES,
        |t| {
            check!(is_scene_title(t), true);
            Ok(())
        },
    );
}

/// Upstream `SceneCheckerFixture.should_return_false_for_non_scene_names`.
const SHOULD_RETURN_FALSE_FOR_NON_SCENE_NAMES: &[&str] = &[
    "S08E05 - Virtual In-Stanity [WEBDL-720p]",
    "S08E05 - Virtual In-Stanity.With.Dots [WEBDL-720p]",
    "Something",
    "86de66b7ef385e2fa56a3e41b98481ea1658bfab",
    "Series.Title.S04E17.720p.HDTV.X264",
    "S04E17.720p.HDTV.X264-DIMENSION",
    "Series.Title.S04E17-DIMENSION",
    "Series.Title.720p.HDTV.X264-DIMENSION",
];

#[test]
fn should_return_false_for_non_scene_names() {
    run(
        "SceneCheckerFixture.should_return_false_for_non_scene_names",
        SHOULD_RETURN_FALSE_FOR_NON_SCENE_NAMES,
        |t| {
            check!(is_scene_title(t), false);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_return_the_title_when_there_is_no_season_or_episode`.
const SHOULD_RETURN_THE_TITLE_WHEN_THERE_IS_NO_SEASON_OR_EPISODE: &[(&str, &str)] = &[
    (
        "[Group] Series Title Curse (BS11 1280x720 x264 AAC)",
        "Series Title Curse",
    ),
    (
        "[Group] Series Title Curse (BDRip 1920x1080 x264 FLAC) [ABCD1234]",
        "Series Title Curse",
    ),
    (
        "[Group] Series.Title - Curse (BD, 720p)",
        "Series.Title - Curse",
    ),
    (
        "Series Title Curse [Bluray.1080p.HEVC.AAC.ITA.FLAC.JAP.Sub.Ita]",
        "Series Title Curse",
    ),
    (
        "[Group] Series Title: Curse [Dual Audio 10bit 1080p][HEVC-x265]",
        "Series Title: Curse",
    ),
];

#[test]
fn should_return_the_title_when_there_is_no_season_or_episode() {
    run(
        "SeasonTitleParserFixture.should_return_the_title_when_there_is_no_season_or_episode",
        SHOULD_RETURN_THE_TITLE_WHEN_THERE_IS_NO_SEASON_OR_EPISODE,
        |(t, title)| {
            let r = parse_season_title(t).ok_or("ParseSeasonTitle returned None")?;
            check!(r.series_title, *title);
            check!(r.full_season, true);
            check!(r.is_season_title, true);
            check!(r.season_numbers.is_empty(), true);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_populate_the_fields_the_decision_engine_reads`.
const SHOULD_POPULATE_THE_FIELDS_THE_DECISION_ENGINE_READS: &[&str] = &[
    "[Group] Series Title Curse (BD 1280x720 x264 AAC)",
    "[Group] Series Title: Curse [Dual Audio 10bit 1080p][HEVC-x265]",
];

#[test]
fn should_populate_the_fields_the_decision_engine_reads() {
    run(
        "SeasonTitleParserFixture.should_populate_the_fields_the_decision_engine_reads",
        SHOULD_POPULATE_THE_FIELDS_THE_DECISION_ENGINE_READS,
        |t| {
            let r = parse_season_title(t).ok_or("ParseSeasonTitle returned None")?;
            check!(r.languages.is_empty(), false);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_not_return_a_title_when_stripping_leaves_metadata`.
const SHOULD_NOT_RETURN_A_TITLE_WHEN_STRIPPING_LEAVES_METADATA: &[&str] = &[
    "[Group][Series Title: Curse][BDRip][1080P_x265(10bit)-FLAC][ALL]",
    "[Group][Series Title Curse][1080p][x264]",
    "[Group] Series Title Curse () (1080p)",
];

#[test]
fn should_not_return_a_title_when_stripping_leaves_metadata() {
    run(
        "SeasonTitleParserFixture.should_not_return_a_title_when_stripping_leaves_metadata",
        SHOULD_NOT_RETURN_A_TITLE_WHEN_STRIPPING_LEAVES_METADATA,
        |t| {
            check!(parse_season_title(t).is_none(), true);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_not_return_a_title_for_an_extra`.
const SHOULD_NOT_RETURN_A_TITLE_FOR_AN_EXTRA: &[&str] = &[
    "[Group] Series Title Curse (OVA)",
    "[Group] Series Title Curse [OVA]",
    "[Group] Series Title Curse (Special)",
    "[Group] Series Title Curse (NCOP)",
    "[Group] Series Title Curse (NCED)",
];

#[test]
fn should_not_return_a_title_for_an_extra() {
    run(
        "SeasonTitleParserFixture.should_not_return_a_title_for_an_extra",
        SHOULD_NOT_RETURN_A_TITLE_FOR_AN_EXTRA,
        |t| {
            check!(parse_season_title(t).is_none(), true);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_not_flag_a_release_the_regexes_can_parse`.
const SHOULD_NOT_FLAG_A_RELEASE_THE_REGEXES_CAN_PARSE: &[&str] = &[
    "Series Title S02E05 1080p WEB-DL",
    "[Group] Series Title - 05 (1080p)",
    "Series Title S02 1080p WEB-DL",
];

#[test]
fn should_not_flag_a_release_the_regexes_can_parse() {
    run(
        "SeasonTitleParserFixture.should_not_flag_a_release_the_regexes_can_parse",
        SHOULD_NOT_FLAG_A_RELEASE_THE_REGEXES_CAN_PARSE,
        |t| {
            check!(parse(t)?.is_season_title, false);
            Ok(())
        },
    );
}

/// Upstream `SeasonTitleParserFixture.should_leave_parse_title_rejecting_what_it_rejects_today`.
const SHOULD_LEAVE_PARSE_TITLE_REJECTING_WHAT_IT_REJECTS_TODAY: &[&str] = &[
    "THIS SHOULD NEVER PARSE",
    "Vrq6e1Aba3U amCjuEgV5R2QvdsLEGYF3YQAQkw8",
    "[Group] Series Title Curse (BS11 1280x720 x264 AAC)",
];

#[test]
fn should_leave_parse_title_rejecting_what_it_rejects_today() {
    run(
        "SeasonTitleParserFixture.should_leave_parse_title_rejecting_what_it_rejects_today",
        SHOULD_LEAVE_PARSE_TITLE_REJECTING_WHAT_IT_REJECTS_TODAY,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}
