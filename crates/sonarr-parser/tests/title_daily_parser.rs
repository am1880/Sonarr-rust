//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (DailyEpisodeParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `DailyEpisodeParserFixture.should_parse_daily_episode`.
const SHOULD_PARSE_DAILY_EPISODE: &[(&str, &str, i32, i32, i32)] = &[
    (
        "Series Title 2011 04 18 Emma Roberts HDTV XviD BFF",
        "Series Title",
        2011,
        4,
        18,
    ),
    (
        "A Late Talk Show 2011 04 15 1080i HDTV DD5 1 MPEG2 TrollHD",
        "A Late Talk Show",
        2011,
        4,
        15,
    ),
    (
        "A.Late.Talk.Show.2010.10.11.Johnny.Knoxville.iTouch-MW",
        "A Late Talk Show",
        2010,
        10,
        11,
    ),
    (
        "A Late Talk Show - 2011-04-12 - Gov. Deval Patrick",
        "A Late Talk Show",
        2011,
        4,
        12,
    ),
    ("2011.01.10 - A Late Talk Show- HD TV.mkv", "", 2011, 1, 10),
    ("2011.03.13 - A Late Talk Show - HD TV.mkv", "", 2011, 3, 13),
    (
        r#"A Late Talk Show - 2011-06-16 - Larry David, "Bachelorette" Ashley Hebert, Pitbull with Ne-Yo"#,
        "A Late Talk Show",
        2011,
        6,
        16,
    ),
    (
        "2020.A.Late.Talk.Show.2012.16.02.PDTV.XviD-C4TV",
        "2020 A Late Talk Show",
        2012,
        2,
        16,
    ),
    (
        "2020.A.Late.Talk.Show.2012.13.02.PDTV.XviD-C4TV",
        "2020 A Late Talk Show",
        2012,
        2,
        13,
    ),
    (
        "2020.A.Late.Talk.Show.2011.12.02.PDTV.XviD-C4TV",
        "2020 A Late Talk Show",
        2011,
        12,
        2,
    ),
    (
        "Series Title - 2013-10-30 - Episode Title (1) [HDTV-720p]",
        "Series Title",
        2013,
        10,
        30,
    ),
    (
        "The_Series_US_04.28.2014_hdtv.x264.Poke.mp4",
        "The Series US",
        2014,
        4,
        28,
    ),
    (
        "A.Late.Talk.Show.140722.720p.HDTV.x264-YesTV",
        "A Late Talk Show",
        2014,
        7,
        22,
    ),
    (
        "A_Late_Talk_Show_140722_720p_HDTV_x264-YesTV",
        "A Late Talk Show",
        2014,
        7,
        22,
    ),
    (
        "The Show Series 2015 02 09 WEBRIP s01e13",
        "The Show Series",
        2015,
        2,
        9,
    ),
    (
        "Tree_Series_2018_06_22_Seth_Meyers_720p_HEVC_x265-MeGusta",
        "Tree Series",
        2018,
        6,
        22,
    ),
    ("20161024- Exotic Payback.21x41_720.mkv", "", 2016, 10, 24),
    ("2018-11-14.1080.all.mp4", "", 2018, 11, 14),
    ("2019_08_20_1080_all.mp4", "", 2019, 8, 20),
    (
        "Series and Title 20201013 Ep7432 [720p WebRip (x264)] [SUBS]",
        "Series and Title",
        2020,
        10,
        13,
    ),
    (
        "Series Title (1955) - 1954-01-23 05 00 00 - Cottage for Sale.ts",
        "Series Title (1955)",
        1954,
        1,
        23,
    ),
    (
        "Series Title - 30-04-2024 HDTV 1080p H264 AAC",
        "Series Title",
        2024,
        4,
        30,
    ),
    (
        "Series On TitleClub E76 2024 08 08 1080p WEB H264-RnB96 [TJET]",
        "Series On TitleClub",
        2024,
        8,
        8,
    ),
    (
        "Series.Title.13.02.2025.1080i.HDTV.MPA2.0.H.264",
        "Series Title",
        2025,
        2,
        13,
    ),
    (
        "Series.2025.09.01.The.170.Million.Pound.Diamond.Scam.1080p.HDTV.H264-DEADPOOL'",
        "Series",
        2025,
        9,
        1,
    ),
    (
        "Series.2025.09.01.The.Million.Pound.Diamond.Scam.1080p.HDTV.H264-DEADPOOL'",
        "Series",
        2025,
        9,
        1,
    ),
    (
        "Series Title - 2026-07-03 - Episode Title 2026 [WEBDL-1080p]-RlsGrp",
        "Series Title",
        2026,
        7,
        3,
    ),
    (
        "Series Title - 2026-07-03 - Friday July 3 2026 [AMZN][WEBDL-1080p][EAC3 2.0][h264]-RlsGrp",
        "Series Title",
        2026,
        7,
        3,
    ),
    (
        "Series Title - 2026-07-03 - Recap 2025 Part 2 [WEBDL-1080p]-RlsGrp",
        "Series Title",
        2026,
        7,
        3,
    ),
    (
        "Series Title - 2026-07-03 - Look Back At 2025 Part.1",
        "Series Title",
        2026,
        7,
        3,
    ),
];

#[test]
fn should_parse_daily_episode() {
    run(
        "DailyEpisodeParserFixture.should_parse_daily_episode",
        SHOULD_PARSE_DAILY_EPISODE,
        |(t, title, year, month, day)| {
            let r = parse(t)?;
            check!(r.series_title, *title);
            check!(r.air_date, Some(format!("{year:04}-{month:02}-{day:02}")));
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_parse_daily_episode_with_multiple_parts`.
const SHOULD_PARSE_DAILY_EPISODE_WITH_MULTIPLE_PARTS: &[(&str, &str, i32, i32, i32, i32)] = &[
    (
        "Series.Title.2015.09.07.Part1.720p.HULU.WEBRip.AAC2.0.H.264-Sonarr",
        "Series Title",
        2015,
        9,
        7,
        1,
    ),
    (
        "Series.Title.2015.09.07.Part2.720p.HULU.WEBRip.AAC2.0.H.264-Sonarr",
        "Series Title",
        2015,
        9,
        7,
        2,
    ),
    (
        "Series.Title.2015.09.07.Part.1.720p.HULU.WEBRip.AAC2.0.H.264-Sonarr",
        "Series Title",
        2015,
        9,
        7,
        1,
    ),
    (
        "Series.Title.2015.09.07.Part.2.720p.HULU.WEBRip.AAC2.0.H.264-Sonarr",
        "Series Title",
        2015,
        9,
        7,
        2,
    ),
];

#[test]
fn should_parse_daily_episode_with_multiple_parts() {
    run(
        "DailyEpisodeParserFixture.should_parse_daily_episode_with_multiple_parts",
        SHOULD_PARSE_DAILY_EPISODE_WITH_MULTIPLE_PARTS,
        |(t, title, year, month, day, part)| {
            let r = parse(t)?;
            check!(r.series_title, *title);
            check!(r.air_date, Some(format!("{year:04}-{month:02}-{day:02}")));
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            check!(r.daily_part, Some(*part));
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_parse_daily_episode_using_short_month_format`.
const SHOULD_PARSE_DAILY_EPISODE_USING_SHORT_MONTH_FORMAT: &[(&str, &str, i32, i32, i32)] = &[
    ("Series 5th Mar 2025 1080 (Deep61)", "Series", 2025, 3, 5),
    ("Series 31st Jan 2025 1080 (Deep61)", "Series", 2025, 1, 31),
    ("Series 23rd Feb 2024 (Deep61)", "Series", 2024, 2, 23),
];

#[test]
fn should_parse_daily_episode_using_short_month_format() {
    run(
        "DailyEpisodeParserFixture.should_parse_daily_episode_using_short_month_format",
        SHOULD_PARSE_DAILY_EPISODE_USING_SHORT_MONTH_FORMAT,
        |(t, title, year, month, day)| {
            let r = parse(t)?;
            check!(r.series_title, *title);
            check!(r.air_date, Some(format!("{year:04}-{month:02}-{day:02}")));
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_not_accept_ancient_daily_series`.
const SHOULD_NOT_ACCEPT_ANCIENT_DAILY_SERIES: &[&str] = &[
    "A Late Talk Show {year} {month} {day} Emma Roberts HDTV XviD BFF",
    "A Late Talk Show {year} {month} {day} 1080i HDTV DD5 1 MPEG2 TrollHD",
    "A.Late.Talk.Show.{year}.{month}.{day}.Johnny.Knoxville.iTouch-MW",
    "A Late Talk Show - {year}-{month}-{day} - Gov. Deval Patrick",
    "{year}.{month}.{day} - A Late Talk Show  - HD TV.mkv",
    r#"A Late Talk Show - {year}-{month}-{day} - Larry David, "Bachelorette" Ashley Hebert, Pitbull with Ne-Yo"#,
    "2020.NZ.{year}.{month}.{day}.PDTV.XviD-C4TV",
];

#[test]
fn should_not_accept_ancient_daily_series() {
    run(
        "DailyEpisodeParserFixture.should_not_accept_ancient_daily_series",
        SHOULD_NOT_ACCEPT_ANCIENT_DAILY_SERIES,
        |t| {
            let t = expand_date(t, "1950", "10", "14");
            check_none(&t)?;
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_accept_dates_within_future_limit`.
const SHOULD_ACCEPT_DATES_WITHIN_FUTURE_LIMIT: &[&str] = &[
    "A Late Talk Show {year} {month} {day} Emma Roberts HDTV XviD BFF",
    "A Late Talk Show {year} {month} {day} 1080i HDTV DD5 1 MPEG2 TrollHD",
    "A.Late.Talk.Show.{year}.{month}.{day}.Johnny.Knoxville.iTouch-MW",
    "A Late Talk Show  - {year}-{month}-{day} - Gov. Deval Patrick",
    "{year}.{month}.{day} - A Late Talk Show  - HD TV.mkv",
    r#"A Late Talk Show - {year}-{month}-{day} - Larry David, "Bachelorette" Ashley Hebert, Pitbull with Ne-Yo"#,
    "2020.NZ.{year}.{month}.{day}.PDTV.XviD-C4TV",
];

#[test]
fn should_accept_dates_within_future_limit() {
    run(
        "DailyEpisodeParserFixture.should_accept_dates_within_future_limit",
        SHOULD_ACCEPT_DATES_WITHIN_FUTURE_LIMIT,
        |t| {
            let d = Local::now().date_naive() + Duration::days(2);
            let t = expand_date(
                t,
                &d.format("%Y").to_string(),
                &d.format("%m").to_string(),
                &d.format("%d").to_string(),
            );
            let r = parse(&t)?;
            check!(r.air_date, Some(d.format("%Y-%m-%d").to_string()));
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_parse_episodes_released_before_their_air_date`.
const SHOULD_PARSE_EPISODES_RELEASED_BEFORE_THEIR_AIR_DATE: &[i64] = &[7, 14];

#[test]
fn should_parse_episodes_released_before_their_air_date() {
    run(
        "DailyEpisodeParserFixture.should_parse_episodes_released_before_their_air_date",
        SHOULD_PARSE_EPISODES_RELEASED_BEFORE_THEIR_AIR_DATE,
        |days| {
            let d = Local::now().date_naive() + Duration::days(*days);
            let t = format!(
                "A.Talk.Show.{}.1080p.WEB-DL.H264-Sonarr",
                d.format("%Y.%m.%d")
            );
            let r = parse(&t)?;
            check!(r.air_date, Some(d.format("%Y-%m-%d").to_string()));
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_not_parse_dates_beyond_future_limit`.
const SHOULD_NOT_PARSE_DATES_BEYOND_FUTURE_LIMIT: &[i64] = &[15, 366];

#[test]
fn should_not_parse_dates_beyond_future_limit() {
    run(
        "DailyEpisodeParserFixture.should_not_parse_dates_beyond_future_limit",
        SHOULD_NOT_PARSE_DATES_BEYOND_FUTURE_LIMIT,
        |days| {
            let d = Local::now().date_naive() + Duration::days(*days);
            let t = format!(
                "A.Talk.Show.{}.1080p.WEB-DL.H264-Sonarr",
                d.format("%Y.%m.%d")
            );
            check_none(&t)?;
            Ok(())
        },
    );
}

/// Upstream `DailyEpisodeParserFixture.should_not_parse_ambiguous_daily_episode`.
const SHOULD_NOT_PARSE_AMBIGUOUS_DAILY_EPISODE: &[&str] = &[
    "Tmc - Quotidien - 05-06-2024 HDTV 1080p H264 AAC",
    "Series.Title.12.02.2025.1080i.HDTV.MPA2.0.H.264",
];

#[test]
fn should_not_parse_ambiguous_daily_episode() {
    run(
        "DailyEpisodeParserFixture.should_not_parse_ambiguous_daily_episode",
        SHOULD_NOT_PARSE_AMBIGUOUS_DAILY_EPISODE,
        |t| {
            check_none(t)?;
            Ok(())
        },
    );
}
