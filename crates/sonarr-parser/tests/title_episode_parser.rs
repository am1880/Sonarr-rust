//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (MiniSeriesEpisodeParserFixture, MultiEpisodeParserFixture, SingleEpisodeParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `SingleEpisodeParserFixture.should_parse_single_episode`.
const SHOULD_PARSE_SINGLE_EPISODE_PENDING_QUALITY: &[(&str, &str, i32, i32)] = &[(
    "Series-S07E12-31st_Century_Fox-[Bluray-1080p].mkv",
    "Series",
    7,
    12,
)];

#[ignore = "depends on quality parsing (CleanQualityBracketsRegex / quality check), owned by the quality module; passes once parse_quality is ported"]
#[test]
fn should_parse_single_episode_pending_quality() {
    run(
        "SingleEpisodeParserFixture.should_parse_single_episode",
        SHOULD_PARSE_SINGLE_EPISODE_PENDING_QUALITY,
        |(t, title, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `SingleEpisodeParserFixture.should_parse_single_episode`.
const SHOULD_PARSE_SINGLE_EPISODE: &[(&str, &str, i32, i32)] = &[
    ("Series.With.Title.S02E15", "Series With Title", 2, 15),
    ("Series.and.a.Title.103.720p.HDTV.X264-DIMENSION", "Series and a Title", 1, 3),
    ("Series.and.a.Title.113.720p.HDTV.X264-DIMENSION", "Series and a Title", 1, 13),
    ("Series.and.a.Title.1013.720p.HDTV.X264-DIMENSION", "Series and a Title", 10, 13),
    ("Series.Title.4x05.HDTV.XviD-LOL", "Series Title", 4, 5),
    ("Series.Title.S03E06.DVDRip.XviD-WiDE", "Series Title", 3, 6),
    ("Series.Title.S10E27.WS.DSR.XviD-2HD", "Series Title", 10, 27),
    ("Series.Title.2010.S02E14.HDTV.XviD-LOL", "Series Title 2010", 2, 14),
    ("Series Title 0 S01E19 720p WEB DL DD5 1 H 264 NT", "Series Title 0", 1, 19),
    ("The Series Title S01E14 A Message Back 720p WEB DL DD5 1 H264 SURFER", "The Series Title", 1, 14),
    ("Series Title S01E07 WS PDTV XviD FUtV", "Series Title", 1, 7),
    ("Series.Title.S03E19.DVDRip.XviD-OSiTV", "Series Title", 3, 19),
    ("S03E09 WS PDTV XviD FUtV", "", 3, 9),
    ("5x10 WS PDTV XviD FUtV", "", 5, 10),
    ("Series.Title.2009.S01E14.HDTV.XviD-LOL", "Series Title 2009", 1, 14),
    ("Series.Title.1995.S03E20.HDTV.XviD-LOL", "Series Title 1995", 3, 20),
    ("Series.Title.S03E115.DVDRip.XviD-OSiTV", "Series Title", 3, 115),
    ("Series Title - S02E21 - 94 Meetings - 720p TV.mkv", "Series Title", 2, 21),
    ("24-7 Series - Title - Road to the Sonarr - S01E03 - Episode 3.mkv", "24-7 Series - Title - Road to the Sonarr", 1, 3),
    (r#"Series.Title.Inc.S03E19.DVDRip."XviD"-OSiTV"#, "Series Title Inc", 3, 19),
    ("Series Title-0 (2010) - 1x05 - Missing Title", "Series Title-0 (2010)", 1, 5),
    ("Series Title-0 (2010) - 1x05 - Title", "Series Title-0 (2010)", 1, 5),
    ("Series Title - S06E13 - 5 to 9 [DVD]", "Series Title", 6, 13),
    ("Series Title - S02E21 - 18-5-4", "Series Title", 2, 21),
    ("Series.Title.S01E07.21.0.Jump.Street.720p.WEB-DL.DD5.1.h.264-KiNGS", "Series Title", 1, 7),
    ("Series.Title.525", "Series Title", 5, 25),
    ("Series Title - 10x12 - 24 Hour Propane People [SDTV]", "Series Title", 10, 12),
    ("Series Title S01E06 3 Beers For Batali DVDRip XviD SPRiNTER", "Series Title", 1, 6),
    ("24 7 Series-Title - Road to the Sonarr Part01 720p HDTV x264 ORENJI", "24 7 Series-Title - Road to the Sonarr", 1, 1),
    ("24 7 Series-Title - Road to the Sonarr Part 02 720p HDTV x264 ORENJI", "24 7 Series-Title - Road to the Sonarr", 1, 2),
    ("24-7 Series-Title - Road to the Sonarr - S01E01 - Part 1", "24-7 Series-Title - Road to the Sonarr", 1, 1),
    ("S6E02-Unwrapped-(Playing With Food) - [DarkData]", "", 6, 2),
    ("S06E03-Unwrapped-(Number Ones Unwrapped) - [DarkData]", "", 6, 3),
    ("Series Title S02E21 18 5 4 720p WEB DL DD5 1 h 264 EbP", "Series Title", 2, 21),
    ("01x04 - Halloween, Part 1 - 720p WEB-DL", "", 1, 4),
    ("series.s03.e05.ws.dvdrip.xvid-m00tv", "series", 3, 5),
    ("series.2009.416.hdtv-lol", "series 2009", 4, 16),
    ("series.six-0.2010.217.hdtv-lol", "series six-0 2010", 2, 17),
    ("Series Title - S1936E18 - I Love to Singa", "Series Title", 1936, 18),
    ("Series_Title!_-_7x6_-_The_Scarlett_Getter_[SDTV]", "Series Title!", 7, 6),
    ("Series_Title_-_1x1_-_Live_and_Learn_[HDTV-720p]", "Series Title", 1, 1),
    ("Top Series - 07x03 - 2005.11.70", "Top Series", 7, 3),
    ("Series.S04E09.Swan.Song.1080p.WEB-DL.DD5.1.H.264-ECI", "Series", 4, 9),
    ("S08E20 50-50 Carla [DVD]", "", 8, 20),
    ("Series S08E20 50-50 Carla [DVD]", "Series", 8, 20),
    ("S02E10 6-50 to SLC [SDTV]", "", 2, 10),
    ("Developers & Coders S02E10 6-50 to SLC [SDTV]", "Developers & Coders", 2, 10),
    ("The_Big_Series_Title_-_6x12_-_The_Code_Review_Equivalency_[HDTV-720p]", "The Big Series Title", 6, 12),
    ("Series_Title.19x06.720p_HDTV_x264-FoV", "Series Title", 19, 6),
    ("Series.S03E10.Alexandra.720p.WEB-DL.AAC2.0.H.264-CROM.mkv", "Series", 3, 10),
    (r#"(Series of Title s03 e - "Series of Title Season 3 Episode 10""#, "Series of Title", 3, 10),
    ("Series.Hunters.Galatic.S05E607.720p.hdtv.x264", "Series Hunters Galatic", 5, 607),
    ("Series.Time.With.Dev1.And.Dev2.S01E20.720p.BluRay.x264-DEiMOS", "Series Time With Dev1 And Dev2", 1, 20),
    ("Series.S01E04.2-45.PM.[HDTV-720p].mkv", "Series", 1, 4),
    ("S01E04", "", 1, 4),
    ("1x04", "", 1, 4),
    ("10.Lines.You.Know.About.Code.S02E04.Prohibition.HDTV.XviD-AFG", "10 Lines You Know About Code", 2, 4),
    ("30 Series - S01E01 - Pilot.avi", "30 Series", 1, 1),
    ("666 Series Title - S01E01", "666 Series Title", 1, 1),
    ("Series 13 - S01E01", "Series 13", 1, 1),
    ("Don't Ever Trust The B---- in Code 23.S01E01", "Don't Ever Trust The B---- in Code 23", 1, 1),
    ("Warehouse.13.S01E01", "Warehouse 13", 1, 1),
    ("Never.Trust.The.B----.in.Code.23.S01E01", "Never Trust The B---- in Code 23", 1, 1),
    ("42 S01E01", "42", 1, 1),
    ("69.S01E01", "69", 1, 1),
    ("Series - 2x12 - The Choice [HDTV-1080p].mkv", "Series", 2, 12),
    ("Series - 2x4 - New Car Smell [HDTV-1080p].mkv", "Series", 2, 4),
    ("Top Series - 06x11 - 2005.08.07", "Top Series", 6, 11),
    ("The_Series_US_s06e19_04.28.2014_hdtv.x264.Poke.mp4", "The Series US", 6, 19),
    ("the.Series.110.hdtv-lol", "the Series", 1, 10),
    ("2009x09 [SDTV].avi", "", 2009, 9),
    ("S2009E09 [SDTV].avi", "", 2009, 9),
    ("Series Week S2009E09 [SDTV].avi", "Series Week", 2009, 9),
    ("St_Series_209_Aids_And_Comfort", "St Series", 2, 9),
    ("[Impatience] Series - 0x01 [720p][34073169].mkv", "Series", 0, 1),
    ("Series.Title.S15.E06.City.Sushi", "Series Title", 15, 6),
    ("Series Title - S15 E06 - City Code", "Series Title", 15, 6),
    ("Series S1-E1-WEB-DL-1080p-NZBgeek", "Series", 1, 1),
    ("Series S1E1-WEB-DL-1080p-NZBgeek", "Series", 1, 1),
    ("Series.S010E16.720p.HDTV.X264-DIMENSION", "Series", 10, 16),
    ("[ www.Torrenting.com ] - Series.2012.S02E17.720p.HDTV.X264-DIMENSION", "Series 2012", 2, 17),
    ("Series.2012.S02E18.720p.HDTV.X264-DIMENSION.mkv", "Series 2012", 2, 18),
    ("Series - Season 1 - Episode 01 (Resolution).avi", "Series", 1, 1),
    ("5x09 - 100 [720p WEB-DL].mkv", "", 5, 9),
    ("1x03 - 274 [1080p BluRay].mkv", "", 1, 3),
    ("1x03 - The 112th Congress [1080p BluRay].mkv", "", 1, 3),
    ("Series.2012.S02E14.720p.HDTV.X264-DIMENSION [PublicHD].mkv", "Series 2012", 2, 14),
    ("Series.2009.S06E03.720p.HDTV.X264-DIMENSION [PublicHD].mkv", "Series 2009", 6, 3),
    ("20-1.2014.S02E01.720p.HDTV.x264-CROOKS", "20-1 2014", 2, 1),
    ("Series - S01E09 - Debate 109", "Series", 1, 9),
    ("Series - S02E02 - My Maserati Does 185", "Series", 2, 2),
    ("6x13 - The Series Show 100th Episode Special", "", 6, 13),
    ("The Series And the Show - S41 E10478 - 2014-08-15", "The Series And the Show", 41, 10478),
    ("The Series And the Show - S42 E10591 - 2015-01-27", "The Series And the Show", 42, 10591),
    ("Series Title [1x05] Episode Title", "Series Title", 1, 5),
    ("Series Title [S01E05] Episode Title", "Series Title", 1, 5),
    ("Series Title Season 01 Episode 05 720p", "Series Title", 1, 5),
    ("The Series And the Show - S42 E10713 - 2015-07-20.mp4", "The Series And the Show", 42, 10713),
    ("Series.103.hdtv-lol[ettv].mp4", "Series", 1, 3),
    ("Series - 01x02 - The Rooster Prince - [itz_theo]", "Series", 1, 2),
    ("Series (2009) - [06x16] - Room 147.mp4", "Series (2009)", 6, 16),
    ("grp-zoos01e11-1080p", "grp-zoo", 1, 11),
    ("grp-zoo-s01e11-1080p", "grp-zoo", 1, 11),
    ("Series!.S2016E14.2016-01-20.avi", "Series!", 2016, 14),
    ("John.Smith.The.Series.Title.5of9.The.Universe.Of.Development.1990.DVDRip.x264-HANDJOB", "John Smith The Series Title", 1, 5),
    ("Judge Developer 2016 02 25 S20E142", "Judge Developer", 20, 142),
    ("Judge Developer 2016 02 25 S20E143", "Judge Developer", 20, 143),
    ("Red Show - S02 - E06 - Parallel Series", "Red Show", 2, 6),
    ("App.Sonarr.Made.in.Canada.Part.Two.720p.HDTV.x264-2HD", "App Sonarr Made in Canada", 1, 2),
    ("The.100000.Series.Title.2016.S01E05.720p.HDTV.x264-W4F", "The 100000 Series Title 2016", 1, 5),
    ("Series S01E02 (22 October 2016) HDTV 720p [Webrip]", "Series", 1, 2),
    ("this.is.a.show.2015.0308-yestv", "this is a show 2015", 3, 8),
    ("Series - S2016E231", "Series", 2016, 231),
    ("Series - 2016x231", "Series", 2016, 231),
    ("Short.Series.S26E022.HDTV.x264-FiHTV", "Short Series", 26, 22),
    ("Super.Series.S01.Ep06.1080p.BluRay.DTS.x264-MiR", "Super Series", 1, 6),
    ("Series 104 - S01E07 The Developers [SDTV]", "Series 104", 1, 7),
    ("11-02 The Series Reaction (HD).m4v", "", 11, 2),
    ("Plus Series la title - S14E3533 FRENCH WEBRIP H.264 AAC (09.05.2018)", "Plus Series la title", 14, 3533),
    ("The Series - S01E02 - Earth Skills HDTV-1080p AVC DTS [EN+FR+ES+PT+DA+FI+NB+SV]", "The Series", 1, 2),
    ("Series Title - S01E01 - Day 100 [SDTV]", "Series Title", 1, 1),
    ("Series.Title.S01.Ep.01.English.AC3.DL.1080p.BluRay-Sonarr", "Series Title", 1, 1),
    ("Series.Title.S01.E.01.English.AC3.DL.1080p.BluRay-Sonarr", "Series Title", 1, 1),
    ("Series.Title.S01.Ep01.English.AC3.DL.1080p.BluRay-Sonarr", "Series Title", 1, 1),
    ("Series.Title.S01.E01.English.AC3.DL.1080p.BluRay-Sonarr", "Series Title", 1, 1),
    ("Series.Title.S01EP01.English.AC3.DL.1080p.BluRay-Sonarr", "Series Title", 1, 1),
    ("tvs-amgo-dd51-dl-7p-azhd-x264-103", "tvs-amgo-dd51-dl-7p-azhd", 1, 3),
    ("Series Title - S01E01 [AC3 5.1 Castellano][www.descargas2020.org]", "Series Title", 1, 1),
    ("Series Title - [02x01] - Episode 1", "Series Title", 2, 1),
    ("Series.Title.Of.S01E01.xyz", "Series Title Of", 1, 1),
    ("[RlsGrp] Series Title - S01E27 - 24-Hour", "Series Title", 1, 27),
    ("Series Title - S02E01 1920x910", "Series Title", 2, 1),
    ("Anime Title - S2020E1527 [1527] [2020-10-11] - Episode Title", "Anime Title", 2020, 1527),
    ("Anime Title - S2010E994 [0994] [2010-02-28] - Episode Title [x264 720p][AAC 2ch][HS][Shion+GakiDave]", "Anime Title", 2010, 994),
    ("Series Title - Temporada 2 [HDTV 720p][Cap.201][AC3 5.1 Castellano][www.pctnew.com]", "Series Title", 2, 1),
    ("Series Title - Temporada 2 [HDTV 720p][Cap.1901][AC3 5.1 Castellano][www.pctnew.com]", "Series Title", 19, 1),
    ("Series Title 1x1", "Series Title", 1, 1),
    ("1x1", "", 1, 1),
    ("Series Title [2022] [S25E13] [PL] [720p] [WEB-DL-CZRG] [x264] ", "Series Title [2022]", 25, 13),
    ("Series T Se.3 afl.3", "Series T", 3, 3),
    ("[Anime Chap] Anime Title! S01E09 [WEB 1080p] {OP & ED Lyrics} - Episode 9 (The Eminence in Shadow)", "Anime Title!", 1, 9),
    ("[Anime Chap] Anime Title! S01E12 [WEB 1080p] {OP & ED Lyrics} - Episode 12 (The Eminence in Shadow)", "Anime Title!", 1, 12),
    ("SeriesTitle-S16E08-10426008-0.mkv", "SeriesTitle", 16, 8),
    ("TheTitle-S12E13-3_Acts_of_God.mkv", "TheTitle", 12, 13),
    ("Series Title - Temporada 2 [HDTV 720p][Cap.408]", "Series Title", 4, 8),
    ("Series Title [HDTV][Cap.104](website.com).avi", "Series Title", 1, 4),
    ("Series Title [HDTV][Cap.402](website.com).avi", "Series Title", 4, 2),
    ("Series Title [HDTV 720p][Cap.101](website.com).mkv", "Series Title", 1, 1),
    ("Босх: Спадок (S2E1) / Series: Legacy (S2E1) (2023) WEB-DL 1080p Ukr/Eng | sub Eng", "Series: Legacy", 2, 1),
    ("Босх: Спадок / Series: Legacy / S2E1 of 10 (2023) WEB-DL 1080p Ukr/Eng | sub Eng", "Series: Legacy", 2, 1),
    ("Titles.s06e01.1999.BDRip.1080p.Ukr.Eng.AC3.Hurtom.TNU.Tenax555", "Titles", 6, 1),
    ("Titles.s06.01.1999.BDRip.1080p.Ukr.Eng.AC3.Hurtom.TNU.Tenax555", "Titles", 6, 1),
    ("[Judas] Series Title (2024) - S01E14", "Series Title (2024)", 1, 14),
    ("[ReleaseGroup] SeriesTitle S01E1 Webdl 1080p", "SeriesTitle", 1, 1),
    ("[SubsPlus+] Series no Chill - S02E01 (NF WEB 1080p AVC AAC)", "Series no Chill", 2, 1),
    ("[SubsPlus+] Series no Chill - S02E01v2 (NF WEB 1080p AVC AAC)", "Series no Chill", 2, 1),
    ("Series - Temporada 1 - [HDTV 1080p][Cap.101](wolfmax4k.com)", "Series", 1, 1),
    ("Series [HDTV 1080p][Cap.101](wolfmax4k.com)", "Series", 1, 1),
    ("Series [HDTV 1080p][Cap. 101](wolfmax4k.com).mkv", "Series", 1, 1),
    ("Amazing Title (2024/S01E07/DSNP/WEB-DL/1080p/ESP/EAC3 5.1/ING/EAC3 5.1 Atmos/SUBS) SPWEB", "Amazing Title (2024)", 1, 7),
    ("Mini Title (Miniserie) (2024/S01E07/DSNP/WEB-DL/1080p/ESP/EAC3 5.1/ING/EAC3 5.1 Atmos/SUBS) SPWEB", "Mini Title (2024)", 1, 7),
    ("Series.S006E18.Some.Title.Name-Part.1.1080p.WEB-DL.AAC2.0.H.264-Release", "Series", 6, 18),
    ("Series.2006.S006E18.Some.Title.Name-Part.1.1080p.WEB-DL.AAC2.0.H.264-Release", "Series 2006", 6, 18),
    ("我的人间烟火.Fireworks.Series.S01E01.2023.V2.1080p.WEB-DL.H264.AAC-SeeWEB", "Fireworks Series", 1, 1),
    ("Fireworks.Series.S01E01.2023.V2.1080p.WEB-DL.H264.AAC-SeeWEB", "Fireworks Series", 1, 1),
    ("S3E3 - Seventeen Seconds [1080p]", "", 3, 3),
    ("S3E3 - Part 3 Seventeen Seconds [1080p]", "", 3, 3),
    ("S03E03 - Part 3 Seventeen Seconds [1080p]", "", 3, 3),
    ("[VARYG] Series at Age 29 S01E03 Rirui and Anyango 1080p CR WEB-DL AAC2.0 H.264 (29-sai Dokushin Chuuken Boukensha no Nichijou, Multi-Subs)", "Series at Age 29", 1, 3),
    ("Series S093E081 1080p ALL4 WEB-DL AAC2 0 H 264-JJUNAHJAMESON", "Series", 93, 81),
    ("Series S87E136 1080p WEB-DL x264-NGP", "Series", 87, 136),
    ("Series S092E001 1080p ALL4 WEB-DL AAC2 0 H 264-JJunahJameson", "Series", 92, 1),
    ("Series s90 e43 1080p HDTV AAC H264", "Series", 90, 43),
    ("Series - S3E10 - Episode #3.10 - rus 720p WEBDL (LostFilm)", "Series", 3, 10),
    ("Series - S03E10 - Episode #3.10 - rus 720p WEBDL (LostFilm)", "Series", 3, 10),
];

#[test]
fn should_parse_single_episode() {
    run(
        "SingleEpisodeParserFixture.should_parse_single_episode",
        SHOULD_PARSE_SINGLE_EPISODE,
        |(t, title, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `SingleEpisodeParserFixture.should_parse_japanese_variety_show_format`.
const SHOULD_PARSE_JAPANESE_VARIETY_SHOW_FORMAT: &[(&str, &str, i32, i32)] = &[
    (
        "221208 ABC123 Series Title Season 39 ep11.mp4",
        "ABC123 Series Title",
        39,
        11,
    ),
    (
        "221208 ABC123 Series Title ep34[1080p60 H264].mp4",
        "ABC123 Series Title",
        1,
        34,
    ),
    (
        "221205 ABC123 17研究所！ #17.ts",
        "ABC123 17研究所！",
        1,
        17,
    ),
    (
        "221201 Series Title! ABC123 ep219[720p.h264].mp4",
        "Series Title! ABC123",
        1,
        219,
    ),
    (
        "221206 Series Title! ep08(Tanaka Miku).ts",
        "Series Title!",
        1,
        8,
    ),
    (
        "210810 ABC123 Series Title ep05.mp4",
        "ABC123 Series Title",
        1,
        5,
    ),
    ("221204 乃木坂工事中 ep389.mp4", "乃木坂工事中", 1, 389),
];

#[test]
fn should_parse_japanese_variety_show_format() {
    run(
        "SingleEpisodeParserFixture.should_parse_japanese_variety_show_format",
        SHOULD_PARSE_JAPANESE_VARIETY_SHOW_FORMAT,
        |(t, title, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `SingleEpisodeParserFixture.should_parse_decimal_number_as_special`.
const SHOULD_PARSE_DECIMAL_NUMBER_AS_SPECIAL: &[(&str, &str, i32, i32)] = &[(
    "Series Title S01E11.5 [SP]-The Poppies Bloom Red on the Battlefield",
    "Series Title",
    1,
    11,
)];

#[test]
fn should_parse_decimal_number_as_special() {
    run(
        "SingleEpisodeParserFixture.should_parse_decimal_number_as_special",
        SHOULD_PARSE_DECIMAL_NUMBER_AS_SPECIAL,
        |(t, title, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            check!(r.special, true);
            Ok(())
        },
    );
}

/// Upstream `SingleEpisodeParserFixture.should_parse_split_episode`.
const SHOULD_PARSE_SPLIT_EPISODE: &[(&str, &str, i32, i32)] = &[(
    "Series.Title.S06E01b.Fade.Out.Fade.in.Part.2.1080p.DSNP.WEB-DL.AAC2.0.H.264-FLUX",
    "Series Title",
    6,
    1,
)];

#[test]
fn should_parse_split_episode() {
    run(
        "SingleEpisodeParserFixture.should_parse_split_episode",
        SHOULD_PARSE_SPLIT_EPISODE,
        |(t, title, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![*season]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            check!(r.is_split_episode, true);
            Ok(())
        },
    );
}

/// Upstream `MultiEpisodeParserFixture.should_parse_multiple_episodes`.
const SHOULD_PARSE_MULTIPLE_EPISODES: &[(&str, &str, i32, &[i32])] = &[
    ("Series.S03E01-06.DUAL.BDRip.XviD.AC3.-HELLYWOOD", "Series", 3, &[1, 2, 3, 4, 5, 6]),
    ("Series.Title.103.104.720p.HDTV.X264-DIMENSION", "Series Title", 1, &[3, 4]),
    ("Series.S03E01.S03E02.720p.HDTV.X264-DIMENSION", "Series", 3, &[1, 2]),
    ("The Series S01e01 e02 ShoHD On Demand 1080i DD5 1 ALANiS", "The Series", 1, &[1, 2]),
    ("Series.Title.2x04.2x05.720p.BluRay-FUTV", "Series Title", 2, &[4, 5]),
    ("Series.Title.S07E22E23.720p.HDTV.X264-DIMENSION", "Series Title", 7, &[22, 23]),
    ("Series Title - S07E22 - S07E23 - And Lots of Security.. [HDTV-720p].mkv", "Series Title", 7, &[22, 23]),
    ("S03E01.S03E02.720p.HDTV.X264-DIMENSION", "", 3, &[1, 2]),
    ("2x04x05.720p.BluRay-FUTV", "", 2, &[4, 5]),
    ("S02E04E05.720p.BluRay-FUTV", "", 2, &[4, 5]),
    ("S02E03-04-05.720p.BluRay-FUTV", "", 2, &[3, 4, 5]),
    ("Series.Kings.S02E09-E10.HDTV.x264-ASAP", "Series Kings", 2, &[9, 10]),
    ("Series Kings - 2x9-2x10 - Served Code [SDTV] ", "Series Kings", 2, &[9, 10]),
    ("Series Kings - 2x09-2x10 - Served Code [SDTV] ", "Series Kings", 2, &[9, 10]),
    ("Hell on Series S02E09 E10 HDTV x264 EVOLVE", "Hell on Series", 2, &[9, 10]),
    ("Hell.on.Series.S02E09-E10.720p.HDTV.x264-EVOLVE", "Hell on Series", 2, &[9, 10]),
    ("Series's Sonarr - 8x01_02 - Free Falling", "Series's Sonarr", 8, &[1, 2]),
    ("8x01_02 - Free Falling", "", 8, &[1, 2]),
    ("Series.S01E91-E100", "Series", 1, &[91, 92, 93, 94, 95, 96, 97, 98, 99, 100]),
    ("Series.S29E161-E165.PDTV.x264-FQM", "Series", 29, &[161, 162, 163, 164, 165]),
    ("Shortland.Series.S22E5363-E5366.HDTV.x264-FiHTV", "Shortland Series", 22, &[5363, 5364, 5365, 5366]),
    ("the.Series.101.102.hdtv-lol", "the Series", 1, &[1, 2]),
    ("Series.10708.hdtv-lol.mp4", "Series", 1, &[7, 8]),
    ("Series.10910.hdtv-lol.mp4", "Series", 1, &[9, 10]),
    ("E.010910.HDTVx264REPACKLOL.mp4", "E", 1, &[9, 10]),
    ("World Series of Sonarr - 2010x15 - 2010x16 - HD TV.mkv", "World Series of Sonarr", 2010, &[15, 16]),
    ("The Series US S01E01-E02 720p HDTV x264", "The Series US", 1, &[1, 2]),
    ("Series Title Season 01 Episode 05-06 720p", "Series Title", 1, &[5, 6]),
    ("The Series And The Code - S42 Ep10718 - Ep10722", "The Series And The Code", 42, &[10718, 10719, 10720, 10721, 10722]),
    ("The Series And The Code - S42 Ep10688 - Ep10692", "The Series And The Code", 42, &[10688, 10689, 10690, 10691, 10692]),
    ("Series.S01E02E03.1080p.BluRay.x264-DeBTViD", "Series", 1, &[2, 3]),
    ("grp-zoos01e11e12-1080p", "grp-zoo", 1, &[11, 12]),
    ("grp-zoo-s01e11e12-1080p", "grp-zoo", 1, &[11, 12]),
    ("Series Title.S6.E1.E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6E1-E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6E1-S6E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6E1E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6E1-E2-E3.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2, 3]),
    ("Series Title.S6.E1E3.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2, 3]),
    ("Series Title.S6.E1-E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6.E1-S6E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6.E1E2.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2]),
    ("Series Title.S6.E1-E2-E3.Episode Name.1080p.WEB-DL", "Series Title", 6, &[1, 2, 3]),
    ("Series.Title.S05E01-E02.720p.5.1Ch.BluRay", "Series Title", 5, &[1, 2]),
    ("Series.Title.S05E01-02.720p.5.1Ch.BluRay", "Series Title", 5, &[1, 2]),
    ("S01E01-E03 - Episode Title.HDTV-720p", "", 1, &[1, 2, 3]),
    ("1x01-x03 - Episode Title.HDTV-720p", "", 1, &[1, 2, 3]),
    ("Series.Title.E07-E08.180612.1080p-NEXT", "Series Title", 1, &[7, 8]),
    ("Series Title? E11-E12 1080p HDTV AAC H.264-NEXT", "Series Title", 1, &[11, 12]),
    ("The Series Title (2010) - [S01E01-02-03] - Episode Title", "The Series Title (2010)", 1, &[1, 2, 3]),
    ("[AqusiQ-TorrentS.pl]The.Name.of.the.Series.S01E05-06.PL.2160p-Ralf[shogho]", "The Name of the Series", 1, &[5, 6]),
    ("[AgusiQ-TorrentS.pl] The.Name.of.the.Series.S01E05-E06.PL.1080i.Ralf [jans12]", "The Name of the Series", 1, &[5, 6]),
    ("The.Name.of.the.Series.S01E05-6.PL.1080p.WEBRip.x264-666", "The Name of the Series", 1, &[5, 6]),
    ("Series Title - S15E06-07 - City Sushi HDTV-720p", "Series Title", 15, &[6, 7]),
    ("Series Title - S01E01-02-03 - Episode Title HDTV-720p", "Series Title", 1, &[1, 2, 3]),
    ("Series Title - [02x01x02] - Episode 1", "Series Title", 2, &[1, 2]),
    ("Series Title - [02x01-x02] - Episode 1", "Series Title", 2, &[1, 2]),
    ("Series Title - [02x01-02] - Episode 1", "Series Title", 2, &[1, 2]),
    ("Series Title (2011) - S01E23-E24 - ...E i nuovi orizzonti [HDTV 360p] [ITA].mkv", "Series Title (2011)", 1, &[23, 24]),
    ("The Series Title! - S01E01-02-03", "The Series Title!", 1, &[1, 2, 3]),
    ("Series Title! (2013) - S04E44-E45 - Il 200 spettacolare episodio da narcisisti!", "Series Title! (2013)", 4, &[44, 45]),
    ("Series Title! (2013) - S04E44-E45 - Il 200 spettacolare episodio da narcisisti! [NetflixHD 720p HEVC] [ITA+ENG].mkv", "Series Title! (2013)", 4, &[44, 45]),
    ("13 Series Se.1 afl.2-3-4 [VTM]", "13 Series", 1, &[2, 3, 4]),
    ("Series T Se.3 afl.3 en 4", "Series T", 3, &[3, 4]),
    ("Series Title (S15E06-08) City Sushi", "Series Title", 15, &[6, 7, 8]),
    ("Series Title (S05E06-08 of 24) City Sushi", "Series Title", 5, &[6, 7, 8]),
    ("Series Title (S05E06-08_of_24) City Sushi", "Series Title", 5, &[6, 7, 8]),
    ("Series Title (S5E6-8.of.24) City Sushi", "Series Title", 5, &[6, 7, 8]),
    ("Series Title (S5E6-8.of.XX) City Sushi", "Series Title", 5, &[6, 7, 8]),
    ("Босх: Спадок (S2E1-4) / Series: Legacy (S2E1-4) (2023) WEB-DL 1080p Ukr/Eng | sub Eng", "Series: Legacy", 2, &[1, 2, 3, 4]),
    ("Босх: Спадок / Series: Legacy / S2E1-4 of 10 (2023) WEB-DL 1080p Ukr/Eng | sub Eng", "Series: Legacy", 2, &[1, 2, 3, 4]),
    ("Series Title - S26E96-97-98-99-100 - Episode 5931 + Episode 5932 + Episode 5933 + Episode 5934 + Episode 5935", "Series Title", 26, &[96, 97, 98, 99, 100]),
    ("Series falls - Temporada 1 [HDTV][Cap.111_120]", "Series falls", 1, &[11, 12, 13, 14, 15, 16, 17, 18, 19, 20]),
    ("Series.S101E01-E02.Some.Title.Name.1080p.WEB-DL.AAC2.0.H.264-Release", "Series", 101, &[1, 2]),
    ("Series.2006.S101E01-E02.Some.Title.Name.1080p.WEB-DL.AAC2.0.H.264-Release", "Series 2006", 101, &[1, 2]),
    ("[AL] Series.Title.S04E17-28.Part.2.German.DL.DTS.1080p.BluRay.x264-Pudding.GerSub-sama", "Series Title", 4, &[17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28]),
    ("[AL] Series.Title.S04E01-16.German.DL.DTS.1080p.BluRay.x264-Pudding.GerSub-sama", "Series Title", 4, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
];

#[test]
fn should_parse_multiple_episodes() {
    run(
        "MultiEpisodeParserFixture.should_parse_multiple_episodes",
        SHOULD_PARSE_MULTIPLE_EPISODES,
        |(t, title, season, episodes)| {
            let r = parse(t)?;
            check!(r.season_numbers, vec![*season]);
            check!(sorted(&r.episode_numbers), sorted(episodes));
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `MiniSeriesEpisodeParserFixture.should_parse_mini_series_episode`.
const SHOULD_PARSE_MINI_SERIES_EPISODE: &[(&str, &str, i32)] = &[
    (
        "The.Big.Series.Leader.Part.2.DSR.XviD-SYS",
        "The Big Series Leader",
        2,
    ),
    ("kill-roy-was-here-e07-720p", "kill-roy-was-here", 7),
    (
        "Series and Show 2012 Part 1 REPACK 720p HDTV x264 2HD",
        "Series and Show 2012",
        1,
    ),
    (
        "Series Show.2016.E04.Power.720p.WEB-DL.DD5.1.H.264-MARS",
        "Series Show 2016",
        4,
    ),
];

#[test]
fn should_parse_mini_series_episode() {
    run(
        "MiniSeriesEpisodeParserFixture.should_parse_mini_series_episode",
        SHOULD_PARSE_MINI_SERIES_EPISODE,
        |(t, title, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![1]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `MiniSeriesEpisodeParserFixture.should_parse_korean_series_episode`.
const SHOULD_PARSE_KOREAN_SERIES_EPISODE: &[(&str, &str, i32, &str)] = &[
    (
        "It's a Series Title.E56.190121.720p-NEXT.mp4",
        "It's a Series Title",
        56,
        "2019-01-21",
    ),
    (
        "My Only Series Title.E37.190120.1080p-NEXT.mp4",
        "My Only Series Title",
        37,
        "2019-01-20",
    ),
    (
        "Series.E191.190121.720p-NEXT.mp4",
        "Series",
        191,
        "2019-01-21",
    ),
    (
        "The Series Title Challenge.E932.190120.720p-NEXT.mp4",
        "The Series Title Challenge",
        932,
        "2019-01-20",
    ),
    (
        "백번의 추억.E12.251019.1080p-F1RST",
        "백번의 추억",
        12,
        "2025-01-19",
    ),
    (
        "나는 SOLO <나는 솔로>.E223.251015.1080p-F1RST",
        "나는 SOLO 나는 솔로",
        223,
        "2025-10-15",
    ),
    (
        "나는 SOLO 그 후, 사랑은 계속된다(나솔사계).E135.251016.1080p-F1RST",
        "나는 SOLO 그 후, 사랑은 계속된다(나솔사계)",
        135,
        "2025-10-16",
    ),
];

#[test]
fn should_parse_korean_series_episode() {
    run(
        "MiniSeriesEpisodeParserFixture.should_parse_korean_series_episode",
        SHOULD_PARSE_KOREAN_SERIES_EPISODE,
        |(t, title, episode, _airdate)| {
            let r = parse(t)?;
            check!(r.episode_numbers.len(), 1);
            check!(r.season_numbers, vec![1]);
            check!(r.episode_numbers[0], *episode);
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}
