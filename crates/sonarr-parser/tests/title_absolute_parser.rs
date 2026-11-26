//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (AbsoluteEpisodeNumberParserFixture, AnimeMetadataParserFixture, SubGroupParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_absolute_numbers`.
const SHOULD_PARSE_ABSOLUTE_NUMBERS: &[(&str, &str, i32, i32, i32)] = &[
    ("[SubDESU]_Show_One_07_(1280x720_x264-AAC)_[6B7FD717]", "Show One", 7, 0, 0),
    ("[Chihiro]_Show!!_-_06_[848x480_H.264_AAC][859EEAFA]", "Show!!", 6, 0, 0),
    ("[Commie]_Some_Anime_Show_-_11_[65F220B4]", "Some Anime Show", 11, 0, 0),
    ("[Underwater]_Some_Anime_Show_-_12_(720p)_[5C7BC4F9]", "Some Anime Show", 12, 0, 0),
    ("[Commie]_Some_Anime_Show_-_15_[E76552EA]", "Some Anime Show", 15, 0, 0),
    ("[HorribleSubs]_Some_Anime_Show_-_33_[720p]", "Some Anime Show", 33, 0, 0),
    ("[HorribleSubs]_Some_Anime_Show_-_145_[720p]", "Some Anime Show", 145, 0, 0),
    ("[HorribleSubs] Some Anime Show - 13 [1080p].mkv", "Some Anime Show", 13, 0, 0),
    ("[Doremi].Some.Anime.Show.8.Go!.31.[1280x720].[C65D4B1F].mkv", "Some Anime Show 8 Go!", 31, 0, 0),
    ("[K-F] Some Anime Show 214", "Some Anime Show", 214, 0, 0),
    ("[K-F] Some Anime Show S10E14 214", "Some Anime Show", 214, 10, 14),
    ("[K-F] Some Anime Show 10x14 214", "Some Anime Show", 214, 10, 14),
    ("[K-F] Some Anime Show 214 10x14", "Some Anime Show", 214, 10, 14),
    ("Some Anime Show - 031 - The Resolution to Kill [Lunar].avi", "Some Anime Show", 31, 0, 0),
    ("Some Anime Show - 031 - The Resolution to Kill [Lunar]", "Some Anime Show", 31, 0, 0),
    ("[ACX]Some Anime Show 01 Role Play [Kosaka] [9C57891E].mkv", "Some Anime Show", 1, 0, 0),
    ("[SFW-sage] Some Anime Show S3 - 12 [720p][D07C91FC]", "Some Anime Show S3", 12, 0, 0),
    ("Some_Anime_Show_e66_time_is_money_part_one_marking_time", "Some Anime Show", 66, 0, 0),
    ("[Underwater-FFF] No Series Title No Life - 01 (720p) [27AAA0A0].mkv", "No Series Title No Life", 1, 0, 0),
    ("[FroZen] Series Title - 23 [DVD][7F6170E6]", "Series Title", 23, 0, 0),
    ("[Commie] Series Title - 32 [0BA19D5B]", "Series Title", 32, 0, 0),
    ("[Doki]Series Title - 07 (1280x720 Hi10P AAC) [80AF7DDE]", "Series Title", 7, 0, 0),
    ("[HorribleSubs] Series Title - 32 [480p]", "Series Title", 32, 0, 0),
    ("[CR] Series Title - 004 [480p][48CE2D0F]", "Series Title", 4, 0, 0),
    ("[Chibiki] Series Title!! - 42 [360p][7A4FC77B]", "Series Title!!", 42, 0, 0),
    ("[HorribleSubs] Series Title - 32 [1080p]", "Series Title", 32, 0, 0),
    ("[HorribleSubs] Series Title! S2 - 07 [720p]", "Series Title! S2", 7, 0, 0),
    ("[DeadFish] Series Title - 09v2 [720p][AAC]", "Series Title", 9, 0, 0),
    ("[Underwater-FFF] Series Title - 01 (720p) [27AAA0A0]", "Series Title", 1, 0, 0),
    ("[S-T-D] Series Title! - 06 (1280x720 10bit AAC) [59B3F2EA].mkv", "Series Title!", 6, 0, 0),
    ("Series Title - 010 (720p) [27AAA0A0].mkv", "Series Title", 10, 0, 0),
    ("Initial_Series_Title - 01 DVD - Central Anime", "Initial Series Title", 1, 0, 0),
    ("Initial_Series_Title_-_01(DVD)_-_(Central_Anime)[5AF6F1E4].mkv", "Initial Series Title", 1, 0, 0),
    ("Initial_Series_Title_-_02(DVD)_-_(Central_Anime)[0CA65F00].mkv", "Initial Series Title", 2, 0, 0),
    ("Initial_Series_Title - 03 DVD - Central Anime", "Initial Series Title", 3, 0, 0),
    ("Initial_Series_Title_-_03(DVD)_-_(Central_Anime)[629BD592].mkv", "Initial Series Title", 3, 0, 0),
    ("Initial_Series_Title - 14 DVD - Central Anime", "Initial Series Title", 14, 0, 0),
    ("Initial_Series_Title_-_14(DVD)_-_(Central_Anime)[0183D922].mkv", "Initial Series Title", 14, 0, 0),
    ("[ChihiroDesuYo].Series.Title.-.09.1280x720.10bit.AAC.[24CCE81D]", "Series Title", 9, 0, 0),
    ("Series Title - 001 - Fairy Tail", "Series Title", 1, 0, 0),
    ("Series Title - 049 - The Day of Fated Meeting", "Series Title", 49, 0, 0),
    ("Series Title - 050 - Special Request Watch Out for the Guy You Like!", "Series Title", 50, 0, 0),
    ("Series Title - 099 - Natsu vs. Gildarts", "Series Title", 99, 0, 0),
    ("Series Title - 100 - Mest", "Series Title", 100, 0, 0),
    ("[Exiled-Destiny] Series Title Ep01 (D2201EC5).mkv", "Series Title", 1, 0, 0),
    ("[Commie] Series Title - 23 [5396CA24].mkv", "Series Title", 23, 0, 0),
    ("[FFF] Series Title - 01 [1FB538B5].mkv", "Series Title", 1, 0, 0),
    ("[Hatsuyuki]Series_Title-01[1280x720][122E6EF8]", "Series Title", 1, 0, 0),
    ("[CBM]_Series_Title_-_11_-_511_Kinderheim_[6C70C4E4].mkv", "Series Title", 11, 0, 0),
    ("[HorribleSubs] Series Title 2 - 05 [720p].mkv", "Series Title 2", 5, 0, 0),
    ("[Commie] Series Title 2 - 05 [FCE4D070].mkv", "Series Title 2", 5, 0, 0),
    ("[DRONE]Series.Title.100", "Series Title", 100, 0, 0),
    ("[RlsGrp]Series.Title.2010.S01E01.001.HDTV-720p.x264-DTS", "Series Title 2010", 1, 1, 1),
    ("Series Title - 130 - Found You, Gohan! Harsh Training in the Kaioshin Realm! [Baaro][720p][5A1AD35B].mkv", "Series Title", 130, 0, 0),
    ("Series Title - 131 - A Merged Super-Warrior Is Born, His Name Is Gotenks!! [Baaro][720p][32E03F96].mkv", "Series Title", 131, 0, 0),
    ("[HorribleSubs] Series Title - 01 [1080p]", "Series Title", 1, 0, 0),
    ("[Jumonji-Giri]_[F-B]_Series_Title_Ep04_(0b0e2c10).mkv", "Series Title", 4, 0, 0),
    ("[Jumonji-Giri]_[F-B]_Series_Title_Ep08_(8246e542).mkv", "Series Title", 8, 0, 0),
    ("Knights Series Title - 01 [1080p 10b DTSHD-MA eng sub].mkv", "Knights Series Title", 1, 0, 0),
    ("Series Title (2010) {01} Episode Title (1).hdtv-720p", "Series Title (2010)", 1, 0, 0),
    ("[HorribleSubs] Series Title - 20 [720p].mkv", "Series Title", 20, 0, 0),
    ("[Hatsuyuki] Series Title (2014) - 017 (115) [1280x720][B2CFBC0F]", "Series Title (2014)", 17, 0, 0),
    ("[Hatsuyuki] Series Title (2014) - 018 (116) [1280x720][C4A3B16E]", "Series Title (2014)", 18, 0, 0),
    ("Series Title (2014) - 39 (137) [v2][720p.HDTV][Unison Fansub]", "Series Title (2014)", 39, 0, 0),
    ("[HorribleSubs] Series Title 21 - 101 [480p].mkv", "Series Title 21", 101, 0, 0),
    ("[Cthuyuu].Series.Title.-.03.[720p.H264.AAC][8AD82C3A]", "Series Title", 3, 0, 0),
    ("[Cthuyuu] Series Title - 03 [720p H264 AAC][8AD82C3A]", "Series Title", 3, 0, 0),
    ("Series Title Episode 56 [VOSTFR V2][720p][AAC]-Mystic Z-Team", "Series Title", 56, 0, 0),
    ("[Mystic Z-Team] Series Title Episode 69 [VOSTFR_Finale][1080p][AAC].mp4", "Series Title", 69, 0, 0),
    ("[Shark-Raws] Series Title #957 (NBN 1280x720 x264 AAC).mp4", "Series Title", 957, 0, 0),
    ("Series Title EP06 720p x265 AOZ.mp4", "Series Title", 6, 0, 0),
    ("Series Title 2018 EP06 720p x265 AOZ.mp4", "Series Title 2018", 6, 0, 0),
    ("Series Title 2018 06 720p x265 AOZ.mp4", "Series Title 2018", 6, 0, 0),
    ("Series Title S03 - EP14 VOSTFR [1080p] [HardSub] Yass'Kun", "Series Title S03", 14, 0, 0),
    ("Series Title S3 -  15 VOSTFR [720p]", "Series Title S3", 15, 0, 0),
    ("A Series: RE S2 - Episode 4 VOSTFR (1080p)", "A Series: RE S2", 4, 0, 0),
    ("To Another Series III - Episode 5 VOSTFR (1080p)", "To Another Series III", 5, 0, 0),
    ("[Prout] Show;Title 0 - Episode 5 VOSTFR (BDRip 1920x1080 x264 FLAC)", "Show;Title 0", 5, 0, 0),
    ("[BakedFish] Some Show [Anime] - 01 [720p][AAC].mp4", "Some Show [Anime]", 1, 0, 0),
    ("Abc x Abc (2011) - 141 - Magician [KaiDubs] [1080p]", "Abc x Abc (2011)", 141, 0, 0),
    ("Abc Abc 484 VOSTFR par Abc-Abc (1280*720) - version MQ", "Abc Abc", 484, 0, 0),
    ("Abc - Abc Abc Abc - 107 VOSTFR par Fansub-Miracle Sharingan (1920x1080) - HQ_Draft", "Abc - Abc Abc Abc", 107, 0, 0),
    ("Abc Abc Abc Abc Episode 10 VOSTFR (1920x1080) Miracle Sharingan Fansub.MKV - Team - (� suivre)", "Abc Abc Abc Abc", 10, 0, 0),
    ("[Glenn] Series! 3 - 11 (1080p AAC)[C34B2B3B].mkv", "Series! 3", 11, 0, 0),
    ("SeriesTitle.E1135.Lasst.den.Mond.am.Himmel.stehen.GERMAN.1080p.WEBRip.x264-Group", "SeriesTitle", 1135, 0, 0),
    ("SeriesTitle E1135 Lasst den Mond am Himmel stehen GERMAN 1080p WEBRip x264-Group", "SeriesTitle", 1135, 0, 0),
    ("SeriesTitle.E1206.In.seinen.Augen.2022.GERMAN.1080p.WEB.h264-Group", "SeriesTitle", 1206, 0, 0),
    ("SeriesTitle E1206 In seinen Augen 2022 GERMAN 1080p WEB h264-Group", "SeriesTitle", 1206, 0, 0),
    ("Series.Title.E195.Zurueck.auf.die.Grand.Line.UNCUT.German.Dubbed.1999.ANiME.DVDRiP.XviD-Group", "Series Title", 195, 0, 0),
    ("[HorribleSubs] Series 100 - 07 [1080p].mkv", "Series 100", 7, 0, 0),
    ("[HorribleSubs] Series 100 S2 - 07 [1080p].mkv", "Series 100 S2", 7, 0, 0),
    ("[abc] Adventure Series: 30 [Web][MKV][h264][720p][AAC 2.0][abc]", "Adventure Series:", 30, 0, 0),
    ("[XKsub] Series Title S2 [05][HEVC-10bit 1080p AAC][CHS&CHT&JPN]", "Series Title S2", 5, 0, 0),
    ("[Cheetah-Raws] Super Long Anime - 1000 (YTV 1280x720 x264 AAC)", "Super Long Anime", 1000, 0, 0),
    ("[DameDesuYo] Another Anime With Special Naming (Season 2) - 33 (1280x720 10bit EAC3) [42A12A76].mkv", "Another Anime With Special Naming", 33, 2, 0),
    ("[SubsPlease] Anime Title 300-nen, With Even More Title - 01 (1080p) [8DE44442]", "Anime Title 300-nen, With Even More Title", 1, 0, 0),
    ("[Chihiro] Anime Title 300-nen, With Even More Title 02 [720p Hi10P AAC][031FA533]", "Anime Title 300-nen, With Even More Title", 2, 0, 0),
    ("[BakeSubs] 86 - 01 [1080p][D40A9E55].mkv", "86", 1, 0, 0),
    ("Anime Title the Final - 09 (2021) [SubsPlease] [WEBRip] [HD 1080p]", "Anime Title the Final", 9, 0, 0),
    ("Anime Title S21 999", "Anime Title S21", 999, 0, 0),
    ("Anime Title S21 1000", "Anime Title S21", 1000, 0, 0),
    ("[HatSubs] Anime Title 1004 [E63F2984].mkv", "Anime Title", 1004, 0, 0),
    ("Anime Title 100 S3 - 01 (1080p) [5A493522]", "Anime Title 100 S3", 1, 0, 0),
    ("[SubsPlease] Anime Title 100 S3 - 01 (1080p) [5A493522]", "Anime Title 100 S3", 1, 0, 0),
    ("[CameEsp] Another Anime 100 - Another 100 Anime - 01 [720p][ESP-ENG][mkv]", "Another Anime 100 - Another 100 Anime", 1, 0, 0),
    ("[SubsPlease] Another Anime 100 - Another 100 Anime - 01 (1080p) [4E6B4518].mkv", "Another Anime 100 - Another 100 Anime", 1, 0, 0),
    ("Some show 69. Blm (29.10.2023) 1080p WebDL #turkseed", "Some show", 69, 0, 0),
    ("Soap opera 01 BLM(01.11.2023) 1080p HDTV AC3 x264 TURG", "Soap opera", 1, 0, 0),
    ("Turkish show 60.Bolum (31.01.2023) 720p WebDL AAC H.264 - TURG", "Turkish show", 60, 0, 0),
    ("Different show 1. Bölüm (23.10.2023) 720p WebDL AAC H.264 - TURG", "Different show", 1, 0, 0),
    ("Dubbed show 79.BLM Sezon Finali(25.06.2023) 720p WEB-DL AAC2.0 H.264-TURG", "Dubbed show", 79, 0, 0),
    ("Exclusive BLM Documentary with no false positives EP03.1080p.AAC.x264", "Exclusive BLM Documentary with no false positives", 3, 0, 0),
    ("[SubsPlease] Title de Series S2 - 03 (540p) [63501322]", "Title de Series S2", 3, 0, 0),
    ("[Naruto-Kun.Hu] Dr Series S3 - 21 [1080p]", "Dr Series S3", 21, 0, 0),
    ("[Naruto-Kun.Hu] Series Title - 12 [1080p].mkv", "Series Title", 12, 0, 0),
    ("[Naruto-Kun.Hu] Anime Triangle - 08 [1080p].mkv", "Anime Triangle", 8, 0, 0),
    ("[Mystic Z-Team] Series Title Super - Episode 013 VF - Non-censuré [720p].mp4", "Series Title Super", 13, 0, 0),
    ("Series Title Kai Episodio 13 Audio Latino", "Series Title Kai", 13, 0, 0),
    ("Series_Title_2_[01]_[AniLibria_TV]_[WEBRip_1080p]", "Series Title 2", 1, 0, 0),
    ("[SubsPlease] Series Title - 100 Years Quest - 01 (1080p) [1107F3A9].mkv", "Series Title - 100 Years Quest", 1, 0, 0),
    ("[SubsPlease] Series Title 100 Years Quest - 01 (1080p) [1107F3A9].mkv", "Series Title 100 Years Quest", 1, 0, 0),
    ("[Dae-P9] Anime Series - 05 - S01E05 - Marrying by Contesting (BD 1080p HEVC FLAC AAC) [Dual Audio] [5BCD56B8]", "Anime Series", 5, 1, 5),
    ("[Kaleido-subs] Animation - 12 (S01E12) - (WEB 1080p HEVC x265 10-bit E-AC3 2.0) [1ADD8F6D]", "Animation", 12, 1, 12),
];

#[test]
fn should_parse_absolute_numbers() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_absolute_numbers",
        SHOULD_PARSE_ABSOLUTE_NUMBERS,
        |(t, title, absolute, season, episode)| {
            let r = parse(t)?;
            check!(r.absolute_episode_numbers, vec![*absolute]);
            check!(r.season_numbers, vec![*season]);
            check!(single_or_default(&r.episode_numbers)?, *episode);
            check!(r.series_title, *title);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_absolute_specials`.
const SHOULD_PARSE_ABSOLUTE_SPECIALS: &[(&str, &str, i32)] = &[
    (
        "[DeadFish] Another Anime Show - 01 - Special [BD][720p][AAC]",
        "Another Anime Show",
        1,
    ),
    (
        "[DeadFish] Another Anime Show - 01 - OVA [BD][720p][AAC]",
        "Another Anime Show",
        1,
    ),
    (
        "[DeadFish] Another Anime Show - 01 - OVD [BD][720p][AAC]",
        "Another Anime Show",
        1,
    ),
];

#[test]
fn should_parse_absolute_specials() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_absolute_specials",
        SHOULD_PARSE_ABSOLUTE_SPECIALS,
        |(t, title, absolute)| {
            let r = parse(t)?;
            check!(r.absolute_episode_numbers, vec![*absolute]);
            check!(r.season_numbers, vec![0]);
            check!(single_or_default(&r.episode_numbers)?, 0);
            check!(r.series_title, *title);
            check!(r.full_season, false);
            check!(r.special, true);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_absolute_specials_without_absolute_number`.
const SHOULD_PARSE_ABSOLUTE_SPECIALS_WITHOUT_ABSOLUTE_NUMBER: &[(&str, &str, i32)] = &[
    (
        "[Underwater] Another OVA - The Other -Karma- (BD 1080p) [3A561D0E].mkv",
        "Another",
        0,
    ),
    (
        "[sam] Long Series - NCOP [BD 1080p FLAC] [BBC3BC68].mkv",
        "Long Series",
        0,
    ),
    (
        "[sam] Long Series - NCED [BD 1080p FLAC] [BBC3BC68].mkv",
        "Long Series",
        0,
    ),
];

#[test]
fn should_parse_absolute_specials_without_absolute_number() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_absolute_specials_without_absolute_number",
        SHOULD_PARSE_ABSOLUTE_SPECIALS_WITHOUT_ABSOLUTE_NUMBER,
        |(t, title, _absolute)| {
            let r = parse(t)?;
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.season_numbers, vec![0]);
            check!(r.episode_numbers.is_empty(), true);
            check!(r.series_title, *title);
            check!(r.full_season, false);
            check!(r.special, true);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_multi_episode_absolute_numbers`.
const SHOULD_PARSE_MULTI_EPISODE_ABSOLUTE_NUMBERS: &[(&str, &str, i32, i32)] = &[
    (
        "[ANBU-AonE]_SeriesTitle_26-27_[F224EF26].avi",
        "SeriesTitle",
        26,
        27,
    ),
    (
        "[Doutei] Some Good, Anime Show - 01-12 [BD][720p-AAC]",
        "Some Good, Anime Show",
        1,
        12,
    ),
    (
        "Series Title (2010) - 01-02-03 - Episode Title (1) HDTV-720p",
        "Series Title (2010)",
        1,
        3,
    ),
    (
        "[RlsGrp] Series Title (2010) - S01E01-02-03 - 001-002-003 - Episode Title HDTV-720p v2",
        "Series Title (2010)",
        1,
        3,
    ),
    (
        "[RlsGrp] Series Title (2010) - S01E01-02 - 001-002 - Episode Title HDTV-720p v2",
        "Series Title (2010)",
        1,
        2,
    ),
    (
        "Series Title (2010) - S01E01-02 (001-002) - Episode Title (1) HDTV-720p v2 [RlsGrp]",
        "Series Title (2010)",
        1,
        2,
    ),
    (
        "[HorribleSubs] Some Anime Show!! (01-25) [1080p] (Batch)",
        "Some Anime Show!!",
        1,
        25,
    ),
    (
        "Some Anime Show (2011) Episode 99-100 [1080p] [Dual.Audio] [x265]",
        "Some Anime Show (2011)",
        99,
        100,
    ),
    (
        "Some Anime Show 1-13 (English Dub) [720p]",
        "Some Anime Show",
        1,
        13,
    ),
    (
        "Series.Title.Ep01-12.Complete.English.AC3.DL.1080p.BluRay.x264",
        "Series Title",
        1,
        12,
    ),
    (
        "[Judas] Some Anime Show 091-123 [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs]",
        "Some Anime Show",
        91,
        123,
    ),
    (
        "[Judas] Some Anime Show - 091-123 [1080p][HEVC x265 10bit][Dual-Audio][Multi-Subs]",
        "Some Anime Show",
        91,
        123,
    ),
    (
        "[HorribleSubs] Some Anime Show 01 - 119 [1080p] [Batch]",
        "Some Anime Show",
        1,
        119,
    ),
    (
        "[Erai-raws] Series Title! - 01~10 [1080p][Multiple Subtitle]",
        "Series Title!",
        1,
        10,
    ),
    (
        "[Erai-raws] Series-Title! 2 - 01~10 [1080p][Multiple Subtitle]",
        "Series-Title! 2",
        1,
        10,
    ),
    (
        "[Erai-raws] Series Title! - 01 ~ 10 [1080p][Multiple Subtitle]",
        "Series Title!",
        1,
        10,
    ),
    (
        "[Erai-raws] Series-Title! 2 - 01 ~ 10 [1080p][Multiple Subtitle]",
        "Series-Title! 2",
        1,
        10,
    ),
    (
        "Series_Title_2_[01-05]_[AniLibria_TV]_[WEBRip_1080p]",
        "Series Title 2",
        1,
        5,
    ),
    (
        "[Moxie] One Series - The Country (892-916) (BD Remux 1080p AAC FLAC) [Dual Audio]",
        "One Series - The Country",
        892,
        916,
    ),
    (
        "[HatSubs] One Series (1017-1088) (WEB 1080p)",
        "One Series",
        1017,
        1088,
    ),
    (
        "[HatSubs] One Series 1017-1088 (WEB 1080p)",
        "One Series",
        1017,
        1088,
    ),
    ("[Group] Title S01 - 01-12 [1080p]", "Title S01", 1, 12),
    ("[Group] Title S01 - 01-02 [1080p]", "Title S01", 1, 2),
];

#[test]
fn should_parse_multi_episode_absolute_numbers() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_multi_episode_absolute_numbers",
        SHOULD_PARSE_MULTI_EPISODE_ABSOLUTE_NUMBERS,
        |(t, title, first, last)| {
            let r = parse(t)?;
            check!(
                sorted(&r.absolute_episode_numbers),
                (*first..=*last).collect::<Vec<_>>()
            );
            check!(r.series_title, *title);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_anime_season_packs`.
const SHOULD_PARSE_ANIME_SEASON_PACKS: &[(&str, &str, i32)] = &[
    ("[Vivid] Some Anime Show S01 [Web][MKV][h264 10-bit][1080p][AAC 2.0]", "Some Anime Show", 1),
    ("[Group] Title S01 12 13 [1080p]", "Title", 1),
    ("[Group] Title S03 10 11 [1080p]", "Title", 3),
    ("[Group] Title S1 05 [1080p]", "Title", 1),
    ("Anime, Title? | Japanse Anime, Title? [Season 1 + EXTRA] [BD 1080p x265 HEVC OPUS] [Dual-Audio]", "Anime, Title | Japanse Anime, Title", 1),
    ("[Judas] Japanse Anime, Title (Anime, Title?) (Season 1) [1080p][HEVC x265 10bit][Multi-Subs] (Batch)", "Japanse Anime, Title (Anime, Title)", 1),
    ("[Judas] Japanse Anime, Title (Anime, Title?) (Season 1) [1080p][HEVC x265 10bit][Multi-Subs] (Batch)", "Japanse Anime, Title (Anime, Title)", 1),
];

#[test]
fn should_parse_anime_season_packs() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_anime_season_packs",
        SHOULD_PARSE_ANIME_SEASON_PACKS,
        |(t, title, season)| {
            let r = parse(t)?;
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.series_title, *title);
            check!(r.full_season, true);
            check!(r.season_numbers, vec![*season]);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_handle_anime_recap_numbering`.
const SHOULD_HANDLE_ANIME_RECAP_NUMBERING: &[(&str, &str, f64)] = &[
    (
        "[Anime Time] Series no Mayo - 12.5.mkv",
        "Series no Mayo",
        12.5,
    ),
    (
        "[SubsPlease] Series Title - 26.5.1 (1080p) [29AF1C23].mkv",
        "Series Title",
        26.5,
    ),
    (
        "[HorribleSubs] Show Slayer - 10.5 [1080p].mkv",
        "Show Slayer",
        10.5,
    ),
];

#[test]
fn should_handle_anime_recap_numbering() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_handle_anime_recap_numbering",
        SHOULD_HANDLE_ANIME_RECAP_NUMBERING,
        |(t, title, special)| {
            let r = parse(t)?;
            check!(r.series_title, *title);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.special_absolute_episode_numbers, vec![*special]);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_handle_ambiguously_named_anime_files_in_batch_release`.
const SHOULD_HANDLE_AMBIGUOUSLY_NAMED_ANIME_FILES_IN_BATCH_RELEASE: &[(&str, &str, &str, i32)] =
    &[(
        "Series Title 921-928 [English Dub][1080p][onepiecedubb]",
        "921.mkv",
        "Series Title",
        921,
    )];

#[test]
fn should_handle_ambiguously_named_anime_files_in_batch_release() {
    run("AbsoluteEpisodeNumberParserFixture.should_handle_ambiguously_named_anime_files_in_batch_release", SHOULD_HANDLE_AMBIGUOUSLY_NAMED_ANIME_FILES_IN_BATCH_RELEASE, |(release, file, title, absolute)| {
    let path = format!("/C/Test/{release}/{file}");
    let r = parse_path(&path).ok_or("ParsePath returned None")?;
    check!(r.absolute_episode_numbers, vec![*absolute]);
    check!(r.season_numbers, vec![0]);
    check!(r.episode_numbers.is_empty(), true);
    check!(r.series_title, *title);
    check!(r.full_season, false);
        Ok(())
    });
}

/// Upstream `AbsoluteEpisodeNumberParserFixture.should_parse_absolute_followed_by_standard_as_standard`.
const SHOULD_PARSE_ABSOLUTE_FOLLOWED_BY_STANDARD_AS_STANDARD: &[(&str, &str, f64, i32, i32)] = &[
    ("[Dae-P9] Anime Series - 05.5 - S00E01 - Marrying by Contesting (BD 1080p HEVC FLAC AAC) [Dual Audio] [5BCD56B8]", "Anime Series", 5.5, 0, 1),
    ("[Thighs] Anime Reincarnation - 17.5 (S00E01) (BD 1080p FLAC AAC) [Dual-Audio] [A6E2110E]", "Anime Reincarnation", 17.5, 0, 1),
    ("[sam] Anime - 15.5 (S00E01) [BD 1080p FLAC] [3E8D676D]", "Anime", 15.5, 0, 1),
    ("[Kaleido-subs] Sky Series - 07.5 (S00E01) - (BD 1080p HEVC x265 10-bit Opus 2.0) [A548C980].mkv", "Sky Series", 7.5, 0, 1),
];

#[test]
fn should_parse_absolute_followed_by_standard_as_standard() {
    run(
        "AbsoluteEpisodeNumberParserFixture.should_parse_absolute_followed_by_standard_as_standard",
        SHOULD_PARSE_ABSOLUTE_FOLLOWED_BY_STANDARD_AS_STANDARD,
        |(t, title, special, season, episode)| {
            let r = parse(t)?;
            check!(r.episode_numbers, vec![*episode]);
            check!(r.season_numbers, vec![*season]);
            check!(r.series_title, *title);
            check!(r.special_absolute_episode_numbers, vec![*special]);
            check!(r.absolute_episode_numbers.is_empty(), true);
            check!(r.full_season, false);
            Ok(())
        },
    );
}

/// Upstream `AnimeMetadataParserFixture.should_parse_releasegroup_and_hash`.
const SHOULD_PARSE_RELEASEGROUP_AND_HASH: &[(&str, &str, &str)] = &[
    (
        "[SubDESU]_Show_Title_DxD_07_(1280x720_x264-AAC)_[6B7FD717]",
        "SubDESU",
        "6B7FD717",
    ),
    (
        "[Chihiro]_Show_Title!!_-_06_[848x480_H.264_AAC][859EEAFA]",
        "Chihiro",
        "859EEAFA",
    ),
    (
        "[Underwater]_Show_Title_-_12_(720p)_[5C7BC4F9]",
        "Underwater",
        "5C7BC4F9",
    ),
    ("[HorribleSubs]_Show_Title_-_33_[720p]", "HorribleSubs", ""),
    (
        "[HorribleSubs] Show-Title - 13 [1080p].mkv",
        "HorribleSubs",
        "",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31.[1280x720].[C65D4B1F].mkv",
        "Doremi",
        "C65D4B1F",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31[1280x720].[C65D4B1F]",
        "Doremi",
        "C65D4B1F",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31.[1280x720].mkv",
        "Doremi",
        "",
    ),
    ("[K-F] Series Title 214", "K-F", ""),
    ("[K-F] Series Title S10E14 214", "K-F", ""),
    ("[K-F] Series Title 10x14 214", "K-F", ""),
    ("[K-F] Series Title 214 10x14", "K-F", ""),
    (
        "Series Title - 031 - The Resolution to Kill [Lunar].avi",
        "Lunar",
        "",
    ),
    (
        "[ACX]Series Title 01 Episode Name [Kosaka] [9C57891E].mkv",
        "ACX",
        "9C57891E",
    ),
    (
        "[S-T-D] Series Title! - 06 (1280x720 10bit AAC) [59B3F2EA].mkv",
        "S-T-D",
        "59B3F2EA",
    ),
    (
        "[SubDESU]_Show_Title_DxD_07_(1280x720_x264-AAC)_(6B7FD717)",
        "SubDESU",
        "6B7FD717",
    ),
    (
        "[Chihiro]_Show_Title!!_-_06_[848x480_H.264_AAC](859EEAFA)",
        "Chihiro",
        "859EEAFA",
    ),
    (
        "[Underwater]_Show_Title_-_12_(720p)_(5C7BC4F9)",
        "Underwater",
        "5C7BC4F9",
    ),
    ("[HorribleSubs]_Show_Title_-_33_[720p]", "HorribleSubs", ""),
    (
        "[HorribleSubs] Show-Title - 13 [1080p].mkv",
        "HorribleSubs",
        "",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31.[1280x720].(C65D4B1F).mkv",
        "Doremi",
        "C65D4B1F",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31[1280x720].(C65D4B1F)",
        "Doremi",
        "C65D4B1F",
    ),
    (
        "[Doremi].Show.Title.5.Go.Go!.31.[1280x720].mkv",
        "Doremi",
        "",
    ),
    ("[K-F] Series Title 214", "K-F", ""),
    ("[K-F] Series Title S10E14 214", "K-F", ""),
    ("[K-F] Series Title 10x14 214", "K-F", ""),
    ("[K-F] Series Title 214 10x14", "K-F", ""),
    (
        "Series Title - 031 - The Resolution to Kill [Lunar].avi",
        "Lunar",
        "",
    ),
    (
        "[ACX]Series Title 01 Episode Name [Kosaka] (9C57891E).mkv",
        "ACX",
        "9C57891E",
    ),
    (
        "[S-T-D] Series Title! - 06 (1280x720 10bit AAC) (59B3F2EA).mkv",
        "S-T-D",
        "59B3F2EA",
    ),
];

#[test]
fn should_parse_releasegroup_and_hash() {
    run(
        "AnimeMetadataParserFixture.should_parse_releasegroup_and_hash",
        SHOULD_PARSE_RELEASEGROUP_AND_HASH,
        |(t, group, hash)| {
            let r = parse(t)?;
            check!(r.release_group.as_deref().unwrap_or(""), *group);
            check!(r.release_hash.as_deref().unwrap_or(""), *hash);
            Ok(())
        },
    );
}

/// Upstream `AnimeMetadataParserFixture.should_parse_release_hashes_with_10b_or_8b`.
const SHOULD_PARSE_RELEASE_HASHES_WITH_10B_OR_8B: &[(&str, &str)] = &[
    (
        "[DHD] Series Title! - 08 (1280x720 10bit AAC) [8B00F2EA].mkv",
        "8B00F2EA",
    ),
    (
        "[DHD] Series Title! - 10 (1280x720 10bit AAC) [10BBF2EA].mkv",
        "10BBF2EA",
    ),
    (
        "[DHD] Series Title! - 08 (1280x720 10bit AAC) [008BF28B].mkv",
        "008BF28B",
    ),
    (
        "[DHD] Series Title! - 10 (1280x720 10bit AAC) [000BF10B].mkv",
        "000BF10B",
    ),
    (
        "[DHD] Series Title! - 08 (1280x720 8bit AAC) [8B8BF2EA].mkv",
        "8B8BF2EA",
    ),
    (
        "[DHD] Series Title! - 10 (1280x720 8bit AAC) [10B10BEA].mkv",
        "10B10BEA",
    ),
];

#[test]
fn should_parse_release_hashes_with_10b_or_8b() {
    run(
        "AnimeMetadataParserFixture.should_parse_release_hashes_with_10b_or_8b",
        SHOULD_PARSE_RELEASE_HASHES_WITH_10B_OR_8B,
        |(t, hash)| {
            let r = parse(t)?;
            check!(r.release_hash.as_deref().unwrap_or(""), *hash);
            Ok(())
        },
    );
}

/// Upstream `SubGroupParserFixture.should_parse_sub_group_from_title_as_release_group`.
const SHOULD_PARSE_SUB_GROUP_FROM_TITLE_AS_RELEASE_GROUP: &[(&str, &str)] = &[(
    "[GHOST][1080p] Series - 25 [BD HEVC 10bit Dual Audio AC3][AE0ADDBA]",
    "GHOST",
)];

#[test]
fn should_parse_sub_group_from_title_as_release_group() {
    run(
        "SubGroupParserFixture.should_parse_sub_group_from_title_as_release_group",
        SHOULD_PARSE_SUB_GROUP_FROM_TITLE_AS_RELEASE_GROUP,
        |(t, group)| {
            let r = parse(t)?;
            check!(r.release_group.as_deref(), Some(*group));
            Ok(())
        },
    );
}
