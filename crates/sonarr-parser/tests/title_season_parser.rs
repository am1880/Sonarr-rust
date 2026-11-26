//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (SeasonParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `SeasonParserFixture.should_parse_full_season_release`.
const SHOULD_PARSE_FULL_SEASON_RELEASE: &[(&str, &str, i32)] = &[
    ("30.Series.Season.04.HDTV.XviD-DIMENSION", "30 Series", 4),
    ("Sonarr.and.Series.S02.720p.x264-DIMENSION", "Sonarr and Series", 2),
    ("The.Series.US.S03.720p.x264-DIMENSION", "The Series US", 3),
    (r#"Series.of.Sonarr.S03.720p.BluRay-CLUE\REWARD"#, "Series of Sonarr", 3),
    ("Series Time S02 720p HDTV x264 CRON", "Series Time", 2),
    ("Series.2021.S04.iNTERNAL.DVDRip.XviD-VCDVaULT", "Series 2021", 4),
    ("Series Five 0 S01 720p WEB DL DD5 1 H 264 NT", "Series Five 0", 1),
    ("30 Series S03 WS PDTV XviD FUtV", "30 Series", 3),
    ("The Series Season 4 WS PDTV XviD FUtV", "The Series", 4),
    ("Series Season 1 720p WEB DL DD 5 1 h264 TjHD", "Series", 1),
    ("The Series Season4 WS PDTV XviD FUtV", "The Series", 4),
    ("Series S 01 720p WEB DL DD 5 1 h264 TjHD", "Series", 1),
    ("Series Confidential   Season 3", "Series Confidential", 3),
    ("Series.S01.720p.WEBDL.DD5.1.H.264-NTb", "Series", 1),
    ("Series.Makes.It.Right.S02.720p.HDTV.AAC5.1.x265-NOGRP", "Series Makes It Right", 2),
    ("Series Title S01 4K 2160p WEB-DL x265-GRP", "Series Title", 1),
    ("Series Title S01 S01 4K 2160p WEB-DL x265-GRP", "Series Title", 1),
    ("Series Title S01 2K WEB-DL x265-GRP", "Series Title", 1),
    ("Series 10K Title S01 WEB-DL x265-GRP", "Series 10K Title", 1),
    ("My.Series.S2014.720p.HDTV.x264-ME", "My Series", 2014),
    ("Series.Saison3.VOSTFR.HDTV.XviD-NOTAG", "Series", 3),
    ("Series.SAISON.1.VFQ.PDTV.H264-ACC-ROLLED", "Series", 1),
    ("Series Title - Series 1 (1970) DivX", "Series Title", 1),
    ("SeriesTitle.S03.540p.AMZN.WEB-DL.DD+2.0.x264-RTN", "SeriesTitle", 3),
    ("Series.Title.S01.576p.BluRay.DD5.1.x264-HiSD", "Series Title", 1),
    ("Series.Stagione.3.HDTV.XviD-NOTAG", "Series", 3),
    ("Series.Stagione.3.HDTV.XviD-NOTAG", "Series", 3),
    ("Series No More S01 2023 1080p WEB-DL AVC AC3 2.0 Dual Audio -ZR-", "Series No More", 1),
    ("Series Title / S1E1-8 of 8 [2024, WEB-DL 1080p] + Original + RUS", "Series Title", 1),
    ("Series Title / S2E1-16 of 16 [2022, WEB-DL] RUS", "Series Title", 2),
    ("[hchcsen] Mobile Series 00 S01 [BD Remux Dual Audio 1080p AVC 2xFLAC] (Kidou Senshi Gundam 00 Season 1)", "Mobile Series 00", 1),
    ("[HorribleRips] Mobile Series 00 S1 [1080p]", "Mobile Series 00", 1),
    ("[Zoombie] Series 100: Bucket List S01 [Web][MKV][h265 10-bit][1080p][AC3 2.0][Softsubs (Zoombie)]", "Series 100: Bucket List", 1),
    ("[GROUP] Series: Title (2023) (Season 1) [BDRip] [1080p Dual Audio HEVC 10 bits DDP] (serie) (Batch)", "Series: Title (2023)", 1),
    ("[GROUP] Series: Title (2023) (Season 1) [BDRip] [1080p Dual Audio HEVC 10-bits DDP] (serie) (Batch)", "Series: Title (2023)", 1),
    ("[GROUP] Series: Title (2023) (Season 1) [BDRip] [1080p Dual Audio HEVC 10-bit DDP] (serie) (Batch)", "Series: Title (2023)", 1),
    ("Seriesless (2016/S01/WEB-DL/1080p/AC3 5.1/DUAL/SUB)", "Seriesless (2016)", 1),
    ("Series (1994) - Temporada 10", "Series (1994)", 10),
    ("Series S01 1080p HMAX WEB-DL DD+ 5.1 H.265", "Series", 1),
    ("Series S01 1440p HMAX WEB-DL DD+ 5.1 H.265", "Series", 1),
    ("[Judas] Series E (Series J) (Season 04) [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs] (Batch)", "Series E (Series J)", 4),
    ("1234 [Sezon 3] [1080p] [NF] [WEB-DL] [H264] [DDP5.1.Atmos-K83] [Serial Polski]", "1234", 3),
    ("1234 [Season 3] [1080p] [NF] [WEB-DL] [H264] [DDP5.1.Atmos-K83] [Serial Polski]", "1234", 3),
    ("1234 (2026) (S03) [MULTi] [1080p] [NF] [WEB-DL] [H.264] [DD5.1-RX] [Serial polski]", "1234 (2026)", 3),
];

#[test]
fn should_parse_full_season_release() {
    run(
        "SeasonParserFixture.should_parse_full_season_release",
        SHOULD_PARSE_FULL_SEASON_RELEASE,
        |(t, title, season)| {
            let r = parse(t)?;
            check!(r.season_numbers, vec![*season]);
            check!(r.series_title, *title);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, true);
            Ok(())
        },
    );
}

/// Upstream `SeasonParserFixture.should_parse_season_extras`.
const SHOULD_PARSE_SEASON_EXTRAS: &[(&str, &str, i32)] = &[
    (
        "Acropolis Series S05 EXTRAS DVDRip XviD RUNNER",
        "Acropolis Series",
        5,
    ),
    (
        "Punky Series S01 EXTRAS DVDRip XviD RUNNER",
        "Punky Series",
        1,
    ),
    (
        "Instant Series S03 EXTRAS DVDRip XviD OSiTV",
        "Instant Series",
        3,
    ),
    (
        "The.Series.S03.Extras.01.Deleted.Scenes.720p",
        "The Series",
        3,
    ),
    ("The.Series.S03.Extras.02.720p", "The Series", 3),
];

#[test]
fn should_parse_season_extras() {
    run(
        "SeasonParserFixture.should_parse_season_extras",
        SHOULD_PARSE_SEASON_EXTRAS,
        |(t, title, season)| {
            let r = parse(t)?;
            check!(r.season_numbers, vec![*season]);
            check!(r.series_title, *title);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, true);
            check!(r.is_season_extra, true);
            Ok(())
        },
    );
}

/// Upstream `SeasonParserFixture.should_parse_season_subpack`.
const SHOULD_PARSE_SEASON_SUBPACK: &[(&str, &str, i32)] = &[
    (
        "Series.to.Me.S03.SUBPACK.DVDRip.XviD-REWARD",
        "Series to Me",
        3,
    ),
    ("The.Series.S02.SUBPACK.DVDRip.XviD-REWARD", "The Series", 2),
    ("Series.S11.SUBPACK.DVDRip.XviD-REWARD", "Series", 11),
];

#[test]
fn should_parse_season_subpack() {
    run(
        "SeasonParserFixture.should_parse_season_subpack",
        SHOULD_PARSE_SEASON_SUBPACK,
        |(t, title, season)| {
            let r = parse(t)?;
            check!(r.season_numbers, vec![*season]);
            check!(r.series_title, *title);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, true);
            check!(r.is_season_extra, true);
            Ok(())
        },
    );
}

/// Upstream `SeasonParserFixture.should_parse_partial_season_release`.
const SHOULD_PARSE_PARTIAL_SEASON_RELEASE: &[(&str, &str, i32, i32)] = &[
    (
        "The.Series.2016.S02.Part.1.1080p.NF.WEBRip.DD5.1.x264-NTb",
        "The Series 2016",
        2,
        1,
    ),
    (
        "The.Series.S07.Vol.1.1080p.NF.WEBRip.DD5.1.x264-NTb",
        "The Series",
        7,
        1,
    ),
    (
        "The.Series.S06.P1.1080p.Blu-Ray.10-Bit.Dual-Audio.TrueHD.x265-iAHD",
        "The Series",
        6,
        1,
    ),
    (
        "[Group] Series Title S03 - Vol.02 [BD 1080p FLAC]",
        "Series Title",
        3,
        2,
    ),
    (
        "[Group] Series Title S03 Vol.02 [BD 1080p FLAC]",
        "Series Title",
        3,
        2,
    ),
    (
        "[Group] Series Title S03 Part 2 [1080p]",
        "Series Title",
        3,
        2,
    ),
];

#[test]
fn should_parse_partial_season_release() {
    run(
        "SeasonParserFixture.should_parse_partial_season_release",
        SHOULD_PARSE_PARTIAL_SEASON_RELEASE,
        |(t, title, season, part)| {
            let r = parse(t)?;
            check!(r.season_numbers, vec![*season]);
            check!(r.series_title, *title);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            check!(r.is_partial_season, true);
            check!(r.season_part, *part);
            Ok(())
        },
    );
}

/// Upstream `SeasonParserFixture.should_parse_multi_season_release`.
const SHOULD_PARSE_MULTI_SEASON_RELEASE: &[(&str, &str, &[i32])] = &[
    (
        "The Series S01-05 WS BDRip X264-REWARD-No Rars",
        "The Series",
        &[1, 2, 3, 4, 5],
    ),
    (
        "Series.Title.S01-S09.1080p.AMZN.WEB-DL.DDP2.0.H.264-NTb",
        "Series Title",
        &[1, 2, 3, 4, 5, 6, 7, 8, 9],
    ),
    (
        "Series Title S01 - S07 BluRay 1080p x264 REPACK -SacReD",
        "Series Title",
        &[1, 2, 3, 4, 5, 6, 7],
    ),
    (
        "Series Title Season 01-07 BluRay 1080p x264 REPACK -SacReD",
        "Series Title",
        &[1, 2, 3, 4, 5, 6, 7],
    ),
    (
        "Series Title Season 01 - Season 07 BluRay 1080p x264 REPACK -SacReD",
        "Series Title",
        &[1, 2, 3, 4, 5, 6, 7],
    ),
    (
        "Series Title Complete Series S01 S04 (1080p BluRay x265 HEVC 10bit AAC 5.1 Vyndros)",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    (
        "Series Title S01 S04 (1080p BluRay x265 HEVC 10bit AAC 5.1 Vyndros)",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    (
        "Series Title S01 04 (1080p BluRay x265 HEVC 10bit AAC 5.1 Vyndros)",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    (
        "Series Title S01 S02 S03 S04",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    ("Series Title S01 S03 S04", "Series Title", &[1, 3, 4]),
    ("Series Title S01 S04", "Series Title", &[1, 2, 3, 4]),
    (
        "[Group] Series Title S01-04 (BD 1080p) [Dual Audio]",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    (
        "[Group] Series Title S01-S04 (BD 1080p)",
        "Series Title",
        &[1, 2, 3, 4],
    ),
    (
        "Series Title S01-S03 4K 2160p WEB-DL x265-GRP",
        "Series Title",
        &[1, 2, 3],
    ),
];

#[test]
fn should_parse_multi_season_release() {
    run(
        "SeasonParserFixture.should_parse_multi_season_release",
        SHOULD_PARSE_MULTI_SEASON_RELEASE,
        |(t, title, seasons)| {
            let r = parse(t)?;
            check!(r.series_title, *title);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, true);
            check!(r.is_partial_season, false);
            check!(r.is_multi_season(), true);
            check!(r.season_numbers, seasons.to_vec());
            Ok(())
        },
    );
}

/// Upstream `SeasonParserFixture.should_not_be_multi_season_for_a_single_season_release`.
const SHOULD_NOT_BE_MULTI_SEASON_FOR_A_SINGLE_SEASON_RELEASE: &[(&str, i32)] = &[
    ("30.Series.Season.04.HDTV.XviD-DIMENSION", 4),
    ("Sonarr.and.Series.S02.720p.x264-DIMENSION", 2),
    ("[Group] Series Title S02 [1080p]", 2),
    ("[Group] Series Title 2 S01 [BD 1080p]", 1),
];

#[test]
fn should_not_be_multi_season_for_a_single_season_release() {
    run(
        "SeasonParserFixture.should_not_be_multi_season_for_a_single_season_release",
        SHOULD_NOT_BE_MULTI_SEASON_FOR_A_SINGLE_SEASON_RELEASE,
        |(t, season)| {
            let r = parse(t)?;
            check!(r.is_multi_season(), false);
            check!(r.season_numbers, vec![*season]);
            Ok(())
        },
    );
}
