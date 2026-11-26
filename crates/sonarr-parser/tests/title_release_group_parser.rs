//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests` (ReleaseGroupParserFixture).
//! Case tables are converted mechanically from the NUnit `[TestCase]`s.

#[macro_use]
mod title_support;

#[allow(unused_imports)]
use chrono::{Duration, Local};
#[allow(unused_imports)]
use sonarr_parser::title::*;
#[allow(unused_imports)]
use title_support::*;

/// Upstream `ReleaseGroupParserFixture.should_parse_release_group`.
const SHOULD_PARSE_RELEASE_GROUP: &[(&str, Option<&str>)] = &[
    ("Series.2009.S01E14.English.HDTV.XviD-LOL", Some("LOL")),
    ("Series 2009 S01E14 English HDTV XviD LOL", None),
    ("Series Now S05 EXTRAS DVDRip XviD RUNNER", None),
    ("Series.Title.S01.EXTRAS.DVDRip.XviD-RUNNER", Some("RUNNER")),
    ("2020.Series.2011.12.02.PDTV.XviD-C4TV", Some("C4TV")),
    ("The.Series.S03E115.DVDRip.XviD-OSiTV", Some("OSiTV")),
    ("Series Title - S01E01 - Pilot [HTDV-480p]", None),
    ("Series Title - S01E01 - Pilot [HTDV-720p]", None),
    ("Series Title - S01E01 - Pilot [HTDV-1080p]", None),
    ("The.Series.Title.S04E13.720p.WEB-DL.AAC2.0.H.264-Cyphanix", Some("Cyphanix")),
    ("Series.S02E01.720p.WEB-DL.DD5.1.H.264.mkv", None),
    ("Series Title S01E01 Episode Title", None),
    ("The Series Title - 2014-06-02 - Thomas Piketty.mkv", None),
    ("The Series Title S12E17 May 23, 2014.mp4", None),
    ("Reizen Waes - S01E08 - Transistrië, Zuid-Ossetië en Abchazië SDTV.avi", None),
    ("The Series Title 10x11 - Wild Devs Cant Be Broken [rl].avi", Some("rl")),
    ("[ www.Torrenting.com ] - Series.S03E14.720p.HDTV.X264-DIMENSION", Some("DIMENSION")),
    ("Series S02E09 HDTV x264-2HD [eztv]-[rarbg.com]", Some("2HD")),
    ("7s-Series-s02e01-720p.mkv", None),
    ("The.Series.S09E13.720p.HEVC.x265-MeGusta-Pre", Some("MeGusta")),
    ("Series Title - S01E01 - Episode Title [RlsGroup]", Some("RlsGroup")),
    ("Red Series S01 E01-E02 1080p AMZN WEBRip DDP5.1 x264 monkee", None),
    ("Series.Title.S01E05.The-Aniversary.WEBDL-1080p.mkv", None),
    ("Series.Title.S01E05.The-Aniversary.HDTV-1080p.mkv", None),
    ("Series US (2010) S04 (1080p BDRip x265 10bit DTS-HD MA 5 1 - WEM)[TAoE]", Some("TAoE")),
    ("The.Series.S03E04.2160p.Amazon.WEBRip.DTS-HD.MA.5.1.x264", None),
    ("SomeShow.S20E13.1080p.BluRay.DTS-X.MA.5.1.x264", None),
    ("SomeShow.S20E13.1080p.BluRay.DTS-MA.5.1.x264", None),
    ("SomeShow.S20E13.1080p.BluRay.DTS-ES.5.1.x264", None),
    ("SomeShow.S20E13.1080p.Blu-Ray.DTS-ES.5.1.x264", None),
    ("SomeShow.S20E13.1080p.Blu-Ray.DTS-ES.5.1.x264-ROUGH [PublicHD]", Some("ROUGH")),
    ("SomeShow S01E168 1080p WEB-DL AAC 2.0 x264-Erai-raws", Some("Erai-raws")),
    ("The.Good.Series.S05E03.Series.of.Intelligence.1080p.10bit.AMZN.WEB-DL.DDP5.1.HEVC-Vyndros", Some("Vyndros")),
    ("[Tenrai-Sensei] Series [BD][1080p][HEVC 10bit x265][Dual Audio]", Some("Tenrai-Sensei")),
    ("[Erai-raws] Series - 0955 ~ 1005 [1080p]", Some("Erai-raws")),
    ("[Exiled-Destiny] Series Title", Some("Exiled-Destiny")),
    ("Series.Title.S01E09.1080p.DSNP.WEB-DL.DDP2.0.H.264-VARYG", Some("VARYG")),
    ("Series (1997) - S01E01-02 - Children of the Gods (Showtime) (1080p.BD.DD5.1.x265-TheSickle[TAoE])", Some("TAoE")),
    ("Series Title S01 [2160p REMUX] [HEVC DV HYBRID HDR10+ Dolby TrueHD Atmos 7 1 24-bit Audio English] [Data Lass]", None),
    ("Series Title S01 [2160p REMUX] [HEVC DV HYBRID HDR10+ Dolby TrueHD Atmos 7 1 24-bit Audio English]-DataLass", Some("DataLass")),
    ("Series Title S01 REMUX Dual Audio AVC 1080p 8-Bit-ZR-", Some("ZR")),
    ("Show.Name.2009.S01.1080p.BluRay.DTS5.1.x264-D-Z0N3", Some("D-Z0N3")),
    ("Series Stampede S01 MULTi 1080p BD x265 Opus AAC -Báleygr", Some("Báleygr")),
    ("Series S01E01 VOSTFR 1080p WEB x265 EAC3 -Hveðrungr", Some("Hveðrungr")),
    ("Series.S01E06.1080p.AMZN.WEB-DL.JPN.DDP2.0.H.264-ToonsHub.mkv-[N-Z-B]-xpost", Some("ToonsHub")),
];

#[test]
fn should_parse_release_group() {
    run(
        "ReleaseGroupParserFixture.should_parse_release_group",
        SHOULD_PARSE_RELEASE_GROUP,
        |(t, expected)| {
            check!(parse_release_group(t).as_deref(), *expected);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_parse_exception_release_group`.
const SHOULD_PARSE_EXCEPTION_RELEASE_GROUP: &[(&str, Option<&str>)] = &[
    ("Show.Name.S01E01.1080p.WEB-DL.H264.Fight-BB.mkv", Some("Fight-BB")),
    ("Show Name (2021) Season 1 S01 (1080p BluRay x265 HEVC 10bit AAC 5.1 Tigole) [QxR]", Some("QxR")),
    ("Show Name (2021) Season 1 S01 (1080p BluRay x265 HEVC 10bit AAC 2.0 afm72) [QxR]", Some("QxR")),
    ("Show Name (2021) Season 1 S01 (1080p DSNP WEB-DL x265 HEVC 10bit EAC3 5.1 Silence) [QxR]", Some("QxR")),
    ("Show Name (2021) Season 1 S01 (1080p BluRay x265 HEVC 10bit AAC 2.0 Panda) [QxR]", Some("QxR")),
    ("Show Name (2020) Season 1 S01 (1080p AMZN WEB-DL x265 HEVC 10bit EAC3 2.0 Ghost) [QxR]", Some("QxR")),
    ("Show Name (2020) Season 1 S01 (1080p WEB-DL x265 HEVC 10bit AC3 5.1 MONOLITH) [QxR]", Some("QxR")),
    ("The Show S08E09 The Series.1080p.AMZN.WEB-DL.x265.10bit.EAC3.6.0-Qman[UTR]", Some("UTR")),
    ("The Show S03E07 Fire and Series[1080p x265 10bit S87 Joy]", Some("Joy")),
    ("The Show (2016) - S02E01 - Soul Series #1 (1080p NF WEBRip x265 ImE)", Some("ImE")),
    ("The Show (2020) - S02E03 - Fighting His Series(1080p ATVP WEB-DL x265 t3nzin)", Some("t3nzin")),
    ("[Anime Time] A Show [BD][Dual Audio][1080p][HEVC 10bit x265][AAC][Eng Sub] [Batch] Title)", Some("Anime Time")),
    ("[Project Angel] Anime Series [DVD 480p] [10-bit x265 HEVC | Opus]", Some("Project Angel")),
    ("[Hakata Ramen] Show Title - Season 2 - Revival of The Commandments", Some("Hakata Ramen")),
    ("Show Name (2022) S01 (2160p DSNP WEB-DL H265 DV HDR DDP Atmos 5.1 English - HONE)", Some("HONE")),
    ("Show Title (2021) S01 (2160p ATVP WEB-DL Hybrid H265 DV HDR10+ DDP Atmos 5.1 English - HONE)", Some("HONE")),
    ("Series.Title.S01E09.1080p.DSNP.WEB-DL.DDP2.0.H.264-VARYG (Blue Lock, Multi-Subs)", Some("VARYG")),
    ("Series.Title (2014) S09E10 (1080p AMZN WEB-DL x265 HEVC 10bit DDP 5.1 Vyndros)", Some("Vyndros")),
    ("Series Title S02E03 Title 4k to 1080p DSNP WEBrip x265 DDP 5 1 Releaser[SEV]", Some("SEV")),
    ("Series Title Season 01 S01 1080p AMZN UHD WebRip x265 DDP 5.1 Atmos Releaser-SEV", Some("SEV")),
    ("Series Title - S01.E06 - Title 1080p AMZN WebRip x265 DDP 5.1 Atmos Releaser [SEV]", Some("SEV")),
    ("Series Title (2005) - S01E01 - A Hard Day's Night (1080p DSNP WEB-DL x265 Garshasp).mkv", Some("Garshasp")),
    ("Series Title (2015) - S02E04 - Smoke & Mirrors (1080p BluRay x265 Kappa).mkv", Some("Kappa")),
    ("Series Title (2020) - S02E03 - A Great Odyssey (1080p BluRay x265 Kappa).mkv", Some("Kappa")),
    ("Series Title (2019) - S01E01 - Episode 1 (1080p WEB-DL x265 Natty).mkv", Some("Natty")),
    ("Series Title (1999) - S03E01-E02 - Mermaid Man and Barnacle Boy IV & Doing Time (1080p AMZN WEB-DL x265 RCVR).mkv", Some("RCVR")),
    ("Series Title (2021) - S01E02 - Here Goes Nothing (1080p WEB-DL x265 SAMPA).mkv", Some("SAMPA")),
    ("Series Title (2021) - S01E01 - Aftermath (1080p DSNP WEB-DL x265 YOGI).mkv", Some("YOGI")),
    ("Series Title (2012) - S01E01 - Episode 1 (1080p BluRay x265 r00t).mkv", Some("r00t")),
    ("Series Title - S01E01 - Girls Gone Wild Exposed (720p x265 EDGE2020).mkv", Some("EDGE2020")),
    ("Series.Title.S01E02.1080p.BluRay.Remux.AVC.FLAC.2.0-E.N.D", Some("E.N.D")),
    ("Show Name (2016) Season 1 S01 (1080p AMZN WEB-DL x265 HEVC 10bit EAC3 5 1 RZeroX) QxR", Some("QxR")),
    ("Series Title S01 1080p Blu-ray Remux AVC FLAC 2.0 - KRaLiMaRKo", Some("KRaLiMaRKo")),
    ("Series Title S01 1080p Blu-ray Remux AVC DTS-HD MA 2.0 - BluDragon", Some("BluDragon")),
    ("Example (2013) S01E01 (1080p iP WEBRip x265 SDR AAC 2.0 English - DarQ)", Some("DarQ")),
    ("Series.Title.S08E03.720p.WEB.DL.AAC2.0.H.264.KCRT", Some("KCRT")),
    ("Series Title S02E05 2160p WEB-DL DV HDR ENG DDP5.1 Atmos H265 MP4-BEN THE MEN", Some("BEN THE MEN")),
    ("Series Title S02E05 2160p AMZN WEB-DL DV HDR10 PLUS DDP5 1 Atmos H265 MKV-BEN THE MEN-xpost", Some("BEN THE MEN")),
    ("Series.S01E05.1080p.WEB-DL.DDP5.1.H264-BEN.THE.MEN", Some("BEN.THE.MEN")),
    ("Series (2022) S01 (1080p BluRay x265 SDR DDP 5.1 English - JBENT TAoE)", Some("TAoE")),
    ("Series (2005) S21E12 (1080p AMZN WEB-DL x265 SDR DDP 5.1 English - Goki TAoE)", Some("TAoE")),
    ("Series (2022) S03E12 (1080p AMZN Webrip x265 10 bit EAC3 5 1 - Ainz)[TAoE]", Some("TAoE")),
    ("Series Things (2016) S04 Part 1 (1080p Webrip NF x265 10bit EAC3 5 1 - AJJMIN) [TAoE]", Some("TAoE")),
    ("Series Soup (2024) S01 (1080p NF Webrip x265 10bit EAC3 5 1 Multi - ANONAZ)[TAoE]", Some("TAoE")),
    ("Series (2022) S01 (1080p NF Webrip x265 10bit EAC3 5 1 Atmos - ArcX)[TAoE]", Some("TAoE")),
    ("Series - King of Titles (2021) S01 (1080p HMAX Webrip x265 10bit AC3 5 1 - bccornfo) [TAoE]", Some("TAoE")),
    ("Welcome to Series (2022) S04 (1080p AMZN Webrip x265 10bit EAC3 5 1 - DNU)[TAoE]", Some("TAoE")),
    ("Series Who (2005) S01 (1080p BDRip x265 10bit AC3 5 1 - DrainedDay)[TAoE]", Some("TAoE")),
    ("Series Down (2019) (1080p AMZN Webrip x265 10bit EAC3 5 1 - DUHiT)[TAoE]", Some("TAoE")),
    ("Series (2016) S09 (1080p CRAV Webrip x265 10bit EAC3 5 1 - Erie) [TAoE]", Some("TAoE")),
    ("Common Series Effects (2025) S01 (1080p AMZN Webrip x265 10bit EAC3 2 0 - Frys) [TAoE]", Some("TAoE")),
    ("Murderbot (2025) S01 (2160p HDR10 DV Hybrid ATVP Webrip x265 10bit EAC3 5 1 Atmos - Goki)[TAoE]", Some("TAoE")),
    ("Series In Real Life (2019) S01 REPACK (1080p DSNP Webrip x265 10bit AAC 2 0 - HxD)[TAoE]", Some("TAoE")),
    ("Series Discovery (2017) S02 (1080p BDRip x265 10bit DTS-HD MA 5 1 - jb2049) [TAoE]", Some("TAoE")),
    ("Series (2021) S03 (1080p DS4K NF Webrip x265 10bit EAC3 5 1 Atmos English - JBENT)[TAoE]", Some("TAoE")),
    ("SuSeriespergirl (2015) S04 (1080p BDRip x265 10bit AC3 5 1 - Nostradamus)[TAoE]", Some("TAoE")),
    ("Series (2019) S02 (4Kto1080p ATVP Webrip x265 10bit AC3 5 1 - r0b0t) [TAoE]", Some("TAoE")),
    ("v (1970) S01 (2160p AIUS HDR10 DV Hybrid BDRip x265 10bit DTS-HD MA 5 1 - Species180) [TAoE]", Some("TAoE")),
    ("Series (2024) S02 (1080p ATVP Webrip x265 10bit EAC3 5 1 - TheSickle)[TAoE]", Some("TAoE")),
    ("Series (2016) S05 Part 02 (1080p NF Webrip x265 10bit EAC3 5 1 - xtrem3x) [TAoE]", Some("TAoE")),
    ("Series (2013) S01 (1080p BDRip x265 10bit DTS-HD MA 5 1 - WEM)[TAoE]", Some("TAoE")),
    ("The.Series.1989.S00E65.1080p.DSNP.Webrip.x265.10bit.EAC3.5.1.Goki.TAoE", Some("TAoE")),
    ("Series (2008) S05E01 (1080p BDRip DDP2.0 x265) - Vialle", Some("Vialle")),
    ("The Series (2023) S03E01 (1080p DS4K NF Webrip DV HDR DDP5.1 x265) - Vialle.mkv", Some("Vialle")),
    ("The Show (2020) - S02E03 - Fighting His Series(1080p ATVP WEB-DL x265 t3nzinFAKE)", None),
    ("The Series (2023) S03E01 (1080p DS4K NF Webrip DV HDR DDP5.1 x265) - VialleFAKE.mkv", None),
    ("The Series (2025) S03E01 (1080p AMZN WEB-DL x265 SDR DDP 5.1 English - Celdra QxR)", Some("QxR")),
    ("The Series (2025) - S03E01 - We're Already Here (1080p AMZN WEB-DL x265 Celdra)", Some("Celdra")),
];

#[test]
fn should_parse_exception_release_group() {
    run(
        "ReleaseGroupParserFixture.should_parse_exception_release_group",
        SHOULD_PARSE_EXCEPTION_RELEASE_GROUP,
        |(t, expected)| {
            check!(parse_release_group(t).as_deref(), *expected);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_not_include_language_in_release_group`.
const SHOULD_NOT_INCLUDE_LANGUAGE_IN_RELEASE_GROUP: &[(&str, Option<&str>)] = &[
    (
        "Series.Title.S02E04.720p.WEBRip.x264-SKGTV English",
        Some("SKGTV"),
    ),
    (
        "Series.Title.S02E04.720p.WEBRip.x264-SKGTV_English",
        Some("SKGTV"),
    ),
    (
        "Series.Title.S02E04.720p.WEBRip.x264-SKGTV.English",
        Some("SKGTV"),
    ),
];

#[test]
fn should_not_include_language_in_release_group() {
    run(
        "ReleaseGroupParserFixture.should_not_include_language_in_release_group",
        SHOULD_NOT_INCLUDE_LANGUAGE_IN_RELEASE_GROUP,
        |(t, expected)| {
            check!(parse_release_group(t).as_deref(), *expected);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_not_include_repost_in_release_group`.
const SHOULD_NOT_INCLUDE_REPOST_IN_RELEASE_GROUP: &[(&str, Option<&str>)] = &[
    ("Series.Title.S02E04.720p.WEB-DL.AAC2.0.H.264-EVL-RP", Some("EVL")),
    ("Series.Title.S02E04.720p.WEB-DL.AAC2.0.H.264-EVL-RP-RP", Some("EVL")),
    ("Series.Title.S02E04.720p.WEB-DL.AAC2.0.H.264-EVL-Obfuscated", Some("EVL")),
    ("Series.Title.S04E04.720p.BluRay.x264-xHD-NZBgeek", Some("xHD")),
    ("Series.Title.S05E11.720p.HDTV.X264-DIMENSION-NZBgeek", Some("DIMENSION")),
    ("Series.Title.S04E04.720p.BluRay.x264-xHD-1", Some("xHD")),
    ("Series.Title.S05E11.720p.HDTV.X264-DIMENSION-1", Some("DIMENSION")),
    ("series.title.s40e11.kevin.hart_sia.720p.hdtv.x264-w4f-sample.mkv", Some("w4f")),
    ("The.Series.2017.S05E02.1080p.WEB-DL.DD5.1.H264-EVL-Scrambled", Some("EVL")),
    ("Series.S01E08.Haunted.Hayride.720p.AMZN.WEBRip.DDP5.1.x264-NTb-postbot", Some("NTb")),
    ("Series.S01E08.Haunted.Hayride.720p.AMZN.WEBRip.DDP5.1.x264-NTb-xpost", Some("NTb")),
    ("Series.Title.S08E05.The.Forgotten.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb-Rakuv", Some("NTb")),
    ("The.Series.S30E01.Devs.Not.Dead.1080p.AMZN.WEB-DL.DDP5.1.H264-QOQ-Rakuv02", Some("QOQ")),
    ("Lie.To.Developers.S01E13.720p.BluRay.x264-SiNNERS-Rakuvfinhel", Some("SiNNERS")),
    ("Who.is.Sonarr.S01E01.INTERNAL.720p.HDTV.x264-aAF-RakuvUS-Obfuscated", Some("aAF")),
    ("Deadly.Development.S01E10.Sink.With.Code.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTG-WhiteRev", Some("NTG")),
    ("The.Sonarr.Series.S09E12.Developers.REPACK.1080p.AMZN.WEB-DL.DD.5.1.H.264-CasStudio-BUYMORE", Some("CasStudio")),
    ("2.Tired.Developers.S02E24.1080p.AMZN.WEBRip.DD5.1.x264-CasStudio-AsRequested", Some("CasStudio")),
    ("Series.S04E11.Lines.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb-AlternativeToRequested", Some("NTb")),
    ("Series.S16E04.Third.Wheel.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb-GEROV", Some("NTb")),
    ("Series.and.Title.S10E06.Dev.n.Play.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb-Z0iDS3N", Some("NTb")),
    ("Absolute.Series.S02E06.The.House.of.Sonarr.DVDRip.x264-MaG-Chamele0n", Some("MaG")),
    ("The.Series.Title.S08E08.1080p.BluRay.x264-ROVERS-4P", Some("ROVERS")),
    ("Series.Title.S01E02.720p.BluRay.X264-REWARD-4Planet", Some("REWARD")),
    ("Series.S01E01.Rites.of.Passage.1080p.BluRay.x264-DON-AlteZachen", Some("DON")),
    ("Series.Title.S04E06.Episode.Name.720p.WEB-DL.DD5.1.H.264-HarrHD-RePACKPOST", Some("HarrHD")),
];

#[test]
fn should_not_include_repost_in_release_group() {
    run(
        "ReleaseGroupParserFixture.should_not_include_repost_in_release_group",
        SHOULD_NOT_INCLUDE_REPOST_IN_RELEASE_GROUP,
        |(t, expected)| {
            check!(parse_release_group(t).as_deref(), *expected);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_parse_anime_release_groups`.
const SHOULD_PARSE_ANIME_RELEASE_GROUPS: &[(&str, Option<&str>)] = &[
    (
        "[FFF] Series Title!! - S01E11 - Someday, With Sonarr",
        Some("FFF"),
    ),
    (
        "[HorribleSubs] Series Title!! - S01E12 - Sonarr Going Well!!",
        Some("HorribleSubs"),
    ),
    (
        "[Anime-Koi] Series Title - S01E06 - Guys From Sonarr",
        Some("Anime-Koi"),
    ),
    (
        "[Anime-Koi] Series Title - S01E07 - A High-Grade Sonarr",
        Some("Anime-Koi"),
    ),
    (
        "[Anime-Koi] Series Title 2 - 01 [h264-720p][28D54E2C]",
        Some("Anime-Koi"),
    ),
];

#[test]
fn should_parse_anime_release_groups() {
    run(
        "ReleaseGroupParserFixture.should_parse_anime_release_groups",
        SHOULD_PARSE_ANIME_RELEASE_GROUPS,
        |(t, expected)| {
            check!(parse_release_group(t).as_deref(), *expected);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_not_parse_anime_hash_as_release_group`.
const SHOULD_NOT_PARSE_ANIME_HASH_AS_RELEASE_GROUP: &[&str] =
    &["Terrible.Anime.Title.001.DBOX.480p.x264-iKaos [v3] [6AFFEF6B]"];

#[test]
fn should_not_parse_anime_hash_as_release_group() {
    run(
        "ReleaseGroupParserFixture.should_not_parse_anime_hash_as_release_group",
        SHOULD_NOT_PARSE_ANIME_HASH_AS_RELEASE_GROUP,
        |t| {
            check!(parse_release_group(t), None::<String>);
            Ok(())
        },
    );
}

/// Upstream `ReleaseGroupParserFixture.should_not_parse_episode_title_as_release_group`.
const SHOULD_NOT_PARSE_EPISODE_TITLE_AS_RELEASE_GROUP: &[&str] = &[
    "Some TV (1979) - S02E10 - Hart-Shaped Murder [SDTV][AAC 2.0][x264]",
    "Some TV (1979) - S02E10 - Hart-Shaped Murder [HDTV-480p][AAC 2.0][x264]",
    "Some TV (1979) - S02E10 - Hart-Shaped Murder [480p-HDTV][AAC 2.0][x264]",
];

#[test]
fn should_not_parse_episode_title_as_release_group() {
    run(
        "ReleaseGroupParserFixture.should_not_parse_episode_title_as_release_group",
        SHOULD_NOT_PARSE_EPISODE_TITLE_AS_RELEASE_GROUP,
        |t| {
            check!(parse_release_group(t), None::<String>);
            Ok(())
        },
    );
}
