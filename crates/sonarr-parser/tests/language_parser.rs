//! Ported from upstream `NzbDrone.Core.Test/ParserTests/LanguageParserFixture.cs`.
//!
//! Cases that call `Parser.ParseTitle(title).Languages` upstream call
//! `parse_languages` on the full title here.

use sonarr_parser::language::{
    parse_language_tags, parse_languages, parse_subtitle_language,
    parse_subtitle_language_information,
};
use sonarr_parser::Language;

fn assert_contains(cases: &[&str], expected: &[Language]) {
    for title in cases {
        let result = parse_languages(title);
        for language in expected {
            assert!(
                result.contains(language),
                "{title:?}: expected {language} in {result:?}"
            );
        }
    }
}

fn assert_exact(cases: &[&str], expected: &[Language]) {
    for title in cases {
        let result = parse_languages(title);
        assert_eq!(result.len(), expected.len(), "{title:?}: {result:?}");
        for language in expected {
            assert!(
                result.contains(language),
                "{title:?}: expected {language} in {result:?}"
            );
        }
    }
}

fn assert_subtitle(cases: &[&str], expected: Language) {
    for file_name in cases {
        assert_eq!(
            parse_subtitle_language(file_name),
            expected,
            "{file_name:?}"
        );
    }
}

#[test]
fn should_parse_subtitle_language_unknown() {
    assert_subtitle(&["Series Title - S01E01 - Pilot.sub"], Language::UNKNOWN);
}

#[test]
fn should_parse_subtitle_language_english() {
    assert_subtitle(
        &[
            "Series Title - S01E01 - Pilot.en.sub",
            "Series Title - S01E01 - Pilot.EN.sub",
            "Series Title - S01E01 - Pilot.eng.sub",
            "Series Title - S01E01 - Pilot.ENG.sub",
            "Series Title - S01E01 - Pilot.English.sub",
            "Series Title - S01E01 - Pilot.english.sub",
            "Series Title - S01E01 - Pilot.en.cc.sub",
            "Series Title - S01E01 - Pilot.en.sdh.sub",
            "Series Title - S01E01 - Pilot.en.forced.sub",
            "Series Title - S01E01 - Pilot.en.sdh.forced.sub",
            "Series Title - S01E01 - Pilot.eng.sub",
        ],
        Language::ENGLISH,
    );
}

#[test]
fn should_parse_language_unknown() {
    assert_contains(&[
        "Spanish Killroy was Here S02E02 Flodden 720p AMZN WEB-DL DDP5 1 H 264-NTb",
        "Title.the.Spanish.Series.S02E02.1080p.WEB.H264-CAKES",
        "Title.the.Spanish.Series.S02E06.Field.of.Cloth.of.Gold.1080p.AMZN.WEBRip.DDP5.1.x264-NTb",
        "Title.the.Series.2009.S01E14.Germany.HDTV.XviD-LOL",
        "Title.the.Series.2009.S01E14.HDTV.XviD-LOL",
        "Title.the.Italian.Series.S01E01.The.Family.720p.HDTV.x264-FTP",
        "Title.the.Italy.Series.S02E01.720p.HDTV.x264-TLA",
        "Series Title - S01E01 - Pilot.en.sub",
        "Series.Title.S01E01.SUBFRENCH.1080p.WEB.x264-GROUP",
        "[Judas] Series Japanese Name (Series English Name) - S02E10 [1080P][HEVC x256 10bit][Eng-Subs] (Weekly)",
        "Detektiv.Conan.1996.S33E39.Ger.Eng.Sub.AAC.1080p.WEB.H264-WeebPinn",
        "Detektiv.Conan.1996.S33E39.Ger.Eng.Fre.Sub.AAC.1080p.WEB.H264-WeebPinn",
        "Detektiv.Conan.1996.S33E39.Ger.Fre.Eng.Sub.AAC.1080p.WEB.H264-WeebPinn",
        "Detektiv.Conan.1996.S33E39.Ger.Eng.Spa.Sub.AAC.1080p.WEB.H264-WeebPinn",
        "Detektiv.Conan.1996.S33E39.Ger.Spa.Eng.Sub.AAC.1080p.WEB.H264-WeebPinn",
    ], &[Language::UNKNOWN]);
}

#[test]
fn should_parse_language_english() {
    assert_contains(&[
        "Title.the.Series.2009.S01E14.English.HDTV.XviD-LOL",
        "Series Title - S01E01 - Pilot.English.sub",
        "Series Title - S01E01 - Pilot.english.sub",
        "Series S02 (1999–2003)[BDRemux 1080p AVC Esp DD2.0,Ing DTS-HD5.1,Cat DD2.0 Subs][HD-Olimpo][PACK]",
    ], &[Language::ENGLISH]);
}

#[test]
fn should_parse_language_french() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.French.HDTV.XviD-LOL",
            "Title.the.Series.The.1x13.Tueurs.De.Flics.FR.DVDRip.XviD",
            "Title.S01.720p.VF.WEB-DL.AAC2.0.H.264-BTN",
            "Title.S01.720p.VF2.WEB-DL.AAC2.0.H.264-BTN",
            "Title.S01.720p.VFF.WEB-DL.AAC2.0.H.264-BTN",
            "Title.S01.720p.VFQ.WEB-DL.AAC2.0.H.264-BTN",
            "Title.S01.720p.TRUEFRENCH.WEB-DL.AAC2.0.H.264-BTN",
            "Series In The Middle S01 Multi VFI VO 1080p WEB x265 HEVC AAC 5.1-Papaya",
            "Series Title S01 AVC.1080p.Blu-ray HD.VOSTFR.VFF",
            "Series Title S01 Bluray 4k HDR HEVC AC3 VFF",
            "Series Title S01 AVC.1080p.Blu-ray Remux HD.VOSTFR.VFF",
            "Series Title S01 x264.720p.Blu-ray Rip HD.VOSTFR.VFF. ONLY",
            "Series Title S01 HEVC.2160p.Blu-ray 4K.VOSTFR.VFF. JATO",
            "Series_Title_S01_ENG_ITA_FRA_AAC_1080p_WebDL_x264",
            "Series.Title.S01.ENG-ITA-FRA.AAC.1080p.WebDL.x264",
            "Series Title S01 (BDrip 1080p ENG-ITA-FRA) Multisub x264",
            "Series.Title.S01.ENG-ITA-FRE.AAC.1080p.WebDL.x264",
            "Series Title S01 (BDrip 1080p ENG-ITA-FRE) Multisub x264",
        ],
        &[Language::FRENCH],
    );
}

#[test]
fn should_parse_language_french_english() {
    assert_contains(
        &[
            "Series Title S01 1080p Eng Fra [mkvonly]",
            "Series Title S01 Eng Fre Multi Subs 720p [H264 mp4]",
            "Series-Title-S01-[DVDRip]-H264-Fra-Ac3-2-0-Eng-5-1",
            "Series Title S01 1080p FR ENG [mkvonly]",
            "Series Title S01 1080p ENG FR [mkvonly]",
        ],
        &[Language::FRENCH, Language::ENGLISH],
    );
}

#[test]
fn should_parse_language_spanish() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Spanish.HDTV.XviD-LOL",
            "Series Title - Temporada 1 [HDTV 720p][Cap.101][AC3 5.1 Castellano][www.pctnew.ORG]",
            "Series Title - Temporada 2 [HDTV 720p][Cap.206][AC3 5.1 Español Castellano]",
        ],
        &[Language::SPANISH],
    );
}

#[test]
fn should_parse_language_german() {
    assert_contains(&[
        "Title.the.Series.2009.S01E14.German.HDTV.XviD-LOL",
        "Title.the.Series.S04E15.Brotherly.Love.GERMAN.DUBBED.WS.WEBRiP.XviD.REPACK-TVP",
        "The Series Title - S02E16 - Kampfhaehne - mkv - by Videomann",
        "Series.Title.S01E03.Ger.Dub.AAC.1080p.WebDL.x264-TKP21",
        "Series Title S01 Eng Fre Ger Ita Spa Cze Jpn 2160p BluRay Remux DV HDR HEVC Atmos SGF",
        "Series Title.S01.Eng.Fre.Ger.Ita.Por.Spa.2160p.WEBMux.DV.HDR.HEVC.Atmos-SGF",
        "Series.Title.S02E10.Episode.Title.German.DL.BD.x264-TVS",
        "Series Title S01 Eng Fre Ger Ita Por Spa 2160p WEBMux HDR HEVC DDP SGF",
        "Series Title S01 KOREAN ENG FRA GER ITA SPA MULTI 2160p NF WEB DL DDP5 1 DV HDR x265 Atmos MassModz",
        "Series.Title.S02E09.EpisodeName.German.DL.BD.x264-TVS",
        "Series.Title.S01E10.EpisodeName.SwissGerman.WEB-DL.h264-RlsGrp",
    ], &[Language::GERMAN]);
}

#[test]
fn should_parse_language_italian() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Italian.HDTV.XviD-LOL",
            "Title.the.Series.1x19.ita.720p.bdmux.x264-novarip",
            "Title.the.Series.ENG-FRE-ITA.AAC.1080p.WebDL.x264",
            "Title the Series (BDrip 1080p ENG-FRE-ITA) Multisub x264",
        ],
        &[Language::ITALIAN],
    );
}

#[test]
fn should_parse_language_danish() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Danish.HDTV.XviD-LOL"],
        &[Language::DANISH],
    );
}

#[test]
fn should_parse_language_dutch() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Dutch.HDTV.XviD-LOL"],
        &[Language::DUTCH],
    );
}

#[test]
fn should_parse_language_japanese() {
    assert_contains(&[
        "Title.the.Series.2009.S01E14.Japanese.HDTV.XviD-LOL",
        "[Erai-raws] To Be Series - 14 (JA) [1080p CR WEB-DL AVC AAC][MultiSub]",
        "Spicchi di Series [Stagione 1] [COMPLETA] [1080p H265 ITA AAC JAP AC3 SUB ITA ENG] [by oldbelle]",
        "Detective Series - Stagione 1 e01-29 (1996) [COMPLETA] 1080p H265 Ita Ac3 Jap Aac Sub Ita Eng [BDmux by thegatto][T7ST]",
        "7th Series (2024) [Stagione 1] [COMPLETA] [1080p H265 JAP AAC 2.0 SUB ITA-ENG] [By Seregorn]\nand",
        "Solo Series (2025) Stagione 1 [01/24] [IN CORSO] [1080p H265 JPN AAC SUB ITA ENG] [WebRip]",
        "Le Series - Stagione 5 [COMPLETA] 1080p H264 ITA JPN EAC3 AAC SUB ITA JPN - UBI CreW",
    ], &[Language::JAPANESE]);
}

#[test]
fn should_parse_language_icelandic() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Icelandic.HDTV.XviD-LOL",
            "Title.the.Series.S01E03.1080p.WEB-DL.DD5.1.H.264-SbR Icelandic",
        ],
        &[Language::ICELANDIC],
    );
}

#[test]
fn should_parse_language_chinese() {
    assert_contains(&[
        "Title.the.Series.2009.S01E14.Chinese.HDTV.XviD-LOL",
        "Title.the.Series.2009.S01E14.Cantonese.HDTV.XviD-LOL",
        "Title.the.Series.2009.S01E14.Mandarin.HDTV.XviD-LOL",
        "[abc] My Series - 01 [CHS]",
        "[abc] My Series - 01 [CHT]",
        "[abc] My Series - 01 [BIG5]",
        "[abc] My Series - 01 [GB]",
        "[abc] My Series - 01 [繁中]",
        "[abc] My Series - 01 [繁体]",
        "[abc] My Series - 01 [简繁外挂]",
        "[abc] My Series - 01 [简繁内封字幕]",
        "[ABC字幕组] My Series - 01 [HDTV]",
        "[喵萌奶茶屋&LoliHouse] 拳愿阿修罗 / Kengan Ashura - 17 [WebRip 1080p HEVC-10bit AAC][中日双语字幕]",
        "Series.Towards.You.S01.国语音轨.2023.1080p.NF.WEB-DL.H264.DDP2.0-SeeWEB",
    ], &[Language::CHINESE]);
}

#[test]
fn should_parse_language_korean() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Korean.HDTV.XviD-LOL"],
        &[Language::KOREAN],
    );
}

#[test]
fn should_parse_language_latvian() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E08.2160p.WEB-DL.LAV.ENG",
            "Title.the.Series.S01.COMPLETE.2009.1080p.WEB-DL.x264.AVC.AAC.LT.LV.RU",
            "Title.the.Series.S03.1080p.WEB.x264.LAT.ENG",
            "Title.the.Series.S02E02.LATViAN.1080p.WEB.XviD-LOL",
        ],
        &[Language::LATVIAN],
    );
}

#[test]
fn should_parse_language_russian() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Russian.HDTV.XviD-LOL",
            "Title.the.Series.S01E01.1080p.WEB-DL.Rus.Eng.TVKlondike",
            "Title.the.Series.S01.COMPLETE.2009.1080p.WEB-DL.x264.AVC.AAC.LT.LV.RU",
        ],
        &[Language::RUSSIAN],
    );
}

#[test]
fn should_parse_language_polish() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Polish.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.PL.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.PLLEK.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.PL-LEK.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.LEKPL.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.LEK-PL.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.PLDUB.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.PL-DUB.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.DUBPL.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.DUB-PL.HDTV.XviD-LOL",
        ],
        &[Language::POLISH],
    );
}

#[test]
fn should_parse_language_vietnamese() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Vietnamese.HDTV.XviD-LOL"],
        &[Language::VIETNAMESE],
    );
}

#[test]
fn should_parse_language_swedish() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Swedish.HDTV.XviD-LOL"],
        &[Language::SWEDISH],
    );
}

#[test]
fn should_parse_language_norwegian() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Norwegian.HDTV.XviD-LOL"],
        &[Language::NORWEGIAN],
    );
}

#[test]
fn should_parse_language_finnish() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Finnish.HDTV.XviD-LOL"],
        &[Language::FINNISH],
    );
}

#[test]
fn should_parse_language_turkish() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Turkish.HDTV.XviD-LOL"],
        &[Language::TURKISH],
    );
}

#[test]
fn should_parse_language_portuguese() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Portuguese.HDTV.XviD-LOL"],
        &[Language::PORTUGUESE],
    );
}

#[test]
fn should_parse_language_flemish() {
    assert_contains(
        &["Title.the.Series.S01E01.FLEMISH.HDTV.x264-BRiGAND"],
        &[Language::FLEMISH],
    );
}

#[test]
fn should_parse_language_greek() {
    assert_contains(
        &["Title.the.Series.S03E13.Greek.PDTV.XviD-Ouzo"],
        &[Language::GREEK],
    );
}

#[test]
fn should_parse_language_hungarian() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.HDTV.XviD.HUNDUB-LOL",
            "Title.the.Series.2009.S01E14.HDTV.XviD.ENG.HUN-LOL",
            "Title.the.Series.2009.S01E14.HDTV.XviD.HUN-LOL",
        ],
        &[Language::HUNGARIAN],
    );
}

#[test]
fn should_parse_language_hebrew() {
    assert_contains(
        &["Title.the.Series.S01-03.DVDRip.HebDub"],
        &[Language::HEBREW],
    );
}

#[test]
fn should_parse_language_lithuanian() {
    assert_contains(
        &["Title.the.Series.S05E01.WEBRip.x264.AC3.LT.EN-CNN"],
        &[Language::LITHUANIAN],
    );
}

#[test]
fn should_parse_language_czech() {
    assert_contains(
        &["Title.the.Series.\u{200B}S07E11.\u{200B}WEB Rip.\u{200B}XviD.\u{200B}Louige-\u{200B}CZ.\u{200B}EN.\u{200B}5.\u{200B}1"],
        &[Language::CZECH],
    );
}

#[test]
fn should_parse_language_arabic() {
    assert_contains(
        &["Series Title.S01.ARABIC.COMPLETE.720p.NF.WEBRip.x264-PTV"],
        &[Language::ARABIC],
    );
}

#[test]
fn should_parse_language_hindi() {
    assert_contains(
        &[
            "The Shadow Series S01 E01-08 WebRip Dual Audio [Hindi 5.1] 720p x264 AAC ESub",
            "The Final Sonarr (2020) S04 Complete 720p NF WEBRip [Hindi] Dual audio",
        ],
        &[Language::HINDI],
    );
}

#[test]
fn should_parse_language_bulgarian() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Bulgarian.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.BGAUDIO.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.BG.AUDIO.HDTV.XviD-LOL",
        ],
        &[Language::BULGARIAN],
    );
}

#[test]
fn should_parse_language_malayalam() {
    assert_contains(
        &[
            "Series Title S01E01 Malayalam.1080p.WebRip.AVC.5.1-Rjaa",
            "Series Title S01E01 Malayalam DVDRip XviD 5.1 ESub MTR",
            "Series.Title.S01E01.DVDRip.1CD.Malayalam.Xvid.MP3 @Mastitorrents",
        ],
        &[Language::MALAYALAM],
    );
}

#[test]
fn should_parse_language_ukrainian() {
    assert_contains(&[
        "Гало(Сезон 1, серії 1-5) / SeriesTitle(Season 1, episodes 1-5) (2022) WEBRip-AVC Ukr/Eng",
        "Архів 81 (Сезон 1) / Series 81 (Season 1) (2022) WEB-DLRip-AVC Ukr/Eng | Sub Ukr/Eng",
        "Книга Боби Фетта(Сезон 1) / Series Title(Season 1) (2021) WEB-DLRip Ukr/Eng",
    ], &[Language::UKRAINIAN]);
}

#[test]
fn should_parse_language_slovak() {
    assert_contains(
        &[
            "Title.the.Series.2022.S02E22.Slovak.HDTV.XviD-LOL",
            "Title.the.Series.2021.S01E11.HDTV.XviD.ENG.SK-LOL",
        ],
        &[Language::SLOVAK],
    );
}

#[test]
fn should_parse_language_thai() {
    assert_contains(
        &[
            "Thai.Series.Title.S01.THAI.1080p.WEBRip.x265-RARBG",
            "Series.Title.S02.THAI.1080p.NF.WEBRip.DDP2.0.x264-PAAI[rartv]",
            "Series.Title.S01.THAI.1080p.NF.WEBRip.DDP5.1.x264-NTG[rartv]",
        ],
        &[Language::THAI],
    );
}

#[test]
fn should_parse_language_portuguese_brazil() {
    assert_contains(
        &[
            "Title.the.Series.2009.S01E14.Brazilian.HDTV.XviD-LOL",
            "Title.the.Series.2009.S01E14.Dublado.HDTV.XviD-LOL",
        ],
        &[Language::PORTUGUESE_BRAZIL],
    );
}

#[test]
fn should_parse_language_spanish_latino() {
    assert_contains(
        &[
            "Series.Title.S01.2019.720p_Eng-Spa(Latino)_MovieClubMx",
            "Series.Title.1.WEB-DL.720p.Complete.Latino.YG",
            "Series.Title.S08E01.1080p.WEB.H264.Latino.YG",
            "Series Title latino",
            "Series Title (Temporada 11 Completa) Audio Dual Ingles/Latino 1920x1080",
            "series title 7x4 audio latino",
        ],
        &[Language::SPANISH_LATINO],
    );
}

#[test]
fn should_parse_language_romanian() {
    assert_contains(
        &[
            "TV.Series.S01.720p.WEB-DL.RoDubbed-RLSGRP",
            "TV Series S22E36 ROMANIAN 1080p WEB-DL AAC 2.0 H.264-RLSGRP",
        ],
        &[Language::ROMANIAN],
    );
}

#[test]
fn should_parse_language_catalan() {
    assert_contains(&[
        "Series S02 (2009–2013)[BDRemux 1080p AVC Cat.DD2.0,Subs][HD-Olimpo][PACK]",
        "Series S02 (2009–2013)[BDRemux 1080p AVC Esp.DD2.0,Ing.DD2.0,Cat.DD2.0,Subs][HD-Olimpo][PACK]",
        "Series S02 (1999–2003)[BDRemux 1080p AVC Esp DD2.0,Ing DTS-HD5.1,Cat DD2.0 Subs][HD-Olimpo][PACK]",
        "Series S01 [WEB-DL NF 1080p EAC3 2.0 esp cat Subs][HDOlimpo]",
        "Series S02E08 M+ WEBDL 1080p SPA-CAT DD5.1 SUBS x264",
        "Series Title S02 (2021) [WEB-DL 1080p Castellano DD 5.1 - Catalán DD 5.1 Subs] [HDOlimpo]",
    ], &[Language::CATALAN]);
}

#[test]
fn should_parse_hindi_and_english() {
    assert_exact(&[
        "The Shadow Series S01 E01-08 WebRip Dual Audio [Hindi 5.1 + English 5.1] 720p x264 AAC ESub",
        "The Final Sonarr (2020) S04 Complete 720p NF WEBRip [Hindi+English] Dual audio",
    ], &[Language::HINDI, Language::ENGLISH]);
}

#[test]
fn should_parse_spanish_and_catalan() {
    assert_exact(&[
        "Series S01 [WEB-DL NF 1080p EAC3 2.0 esp cat Subs][HDOlimpo]",
        "Series S02E08 M+ WEBDL 1080p SPA-CAT DD5.1 SUBS x264",
        "Series Title S02 (2021) [WEB-DL 1080p Castellano DD 5.1 - Catalán DD 5.1 Subs] [HDOlimpo]",
    ], &[Language::SPANISH, Language::CATALAN]);
}

#[test]
fn should_parse_english_spanish_and_catalan() {
    assert_exact(&[
        "Series S02 (2009–2013)[BDRemux 1080p AVC Esp.DD2.0,Ing.DD2.0,Cat.DD2.0,Subs][HD-Olimpo][PACK]",
        "Series S02 (1999–2003)[BDRemux 1080p AVC Esp DD2.0,Ing DTS-HD5.1,Cat DD2.0 Subs][HD-Olimpo][PACK]",
    ], &[Language::ENGLISH, Language::SPANISH, Language::CATALAN]);
}

#[test]
fn should_add_original_language_to_german_release_with_dl_tag() {
    assert_exact(
        &[
            "Series.Title.S01E01.German.DL.1080p.BluRay.x264-RlsGrp",
            "Series.Title.S01E01.GERMAN.DL.1080P.WEB.H264-RlsGrp",
            "Series.Title.2023.S01E01.German.DL.EAC3.1080p.DSNP.WEB.H264-RlsGrp",
        ],
        &[Language::GERMAN, Language::ORIGINAL],
    );
}

#[test]
fn should_not_add_original_language_to_german_release_when_title_contains_web_dl() {
    assert_exact(
        &[
            "Series.Title.2023.S01E01.GERMAN.1080P.WEB-DL.H264-RlsGrp",
            "Series.Title.2023.S01E01.GERMAN.1080P.WEB.DL.H264-RlsGrp",
            "Series Title 2023 S01E01 GERMAN 1080P WEB DL H264-RlsGrp",
            "Series.Title.2023.S01E01.GERMAN.1080P.WEBDL.H264-RlsGrp",
        ],
        &[Language::GERMAN],
    );
}

#[test]
fn should_add_original_language_and_english_to_german_release_with_ml_tag() {
    assert_exact(
        &["Series.Title.2023.S01.German.ML.EAC3.1080p.NF.WEB.H264-RlsGrp"],
        &[Language::GERMAN, Language::ORIGINAL, Language::ENGLISH],
    );
}

#[test]
fn should_parse_original_title_from_release_name() {
    assert_exact(&[
        "Series.Title.S01E01.Original.1080P.WEB.H264-RlsGrp",
        "Series.Title.S01E01.Orig.1080P.WEB.H264-RlsGrp",
        "Series / S1E1-10 of 10 [2023, HEVC, HDR10, Dolby Vision, WEB-DL 2160p] [Hybrid] 3 XX + Original",
    ], &[Language::ORIGINAL]);
}

#[test]
fn should_parse_english_and_ukranian() {
    assert_exact(&[
        "Остання серія (Сезон 1) / The Last Series (Season 1) (2024) WEB-DLRip-AVC 2xUkr/Eng | Sub Ukr/Eng",
        "Справжня серія (Сезон 1-3) / True Series (Season 1-3) (2014-2019) BDRip-AVC 3xUkr/Eng | Ukr/Eng",
        "Серія (Сезон 1-3) / The Series (Seasons 1-3) (2019-2022) BDRip-AVC 4xUkr/Eng | Sub 2xUkr/Eng",
    ], &[Language::UKRAINIAN, Language::ENGLISH]);
}

#[test]
fn should_parse_turkish_and_ukranian() {
    assert_exact(&[
        "Серія (Сезон 1, серії 01-26 із 51) / Seri (Season 1, episodes 01-26) (2018) WEBRip-AVC 2Ukr/Tur",
    ], &[Language::UKRAINIAN, Language::TURKISH]);
}

#[test]
fn should_parse_azerbaijani() {
    assert_exact(
        &[
            "series.title.s01e01.2023.[Azerbaijan.Dubbed].1080p.WEB-DLRip.TeeWee",
            "Series s02e04 (2023) [Azerbaijani Dubbed] 1080p WEB-DLRip TeeWee",
        ],
        &[Language::AZERBAIJANI],
    );
}

#[test]
fn should_parse_uzbek() {
    assert_exact(
        &[
            "series.title.s01e01.2023.[Uzbekistan.Dubbed].1080p.WEB-DLRip.TeeWee",
            "Sweet.Series.S02E08.2023.[Uzbek.Dubbed].1080p.WEB-DLRip.TeeWee",
        ],
        &[Language::UZBEK],
    );
}

#[test]
fn should_parse_language_urdu() {
    assert_contains(
        &["Title.the.Series.2009.S01E14.Urdu.HDTV.XviD-LOL"],
        &[Language::URDU],
    );
}

#[test]
fn should_parse_language_romansh() {
    assert_contains(
        &[
            "Title.the.Series.2025.S01.Romansh.1080p.WEB-DL.h264-RlsGrp",
            "Title.the.Series.2025.S01.Rumantsch.1080p.WEB.DL.h264-RlsGrp",
            "Title the Series 2025 S01 Romansch 1080p WEB DL h264-RlsGrp",
        ],
        &[Language::ROMANSH],
    );
}

#[test]
fn should_parse_language_georgian() {
    assert_contains(
        &[
            "Title.the.Series.2025.S01.Georgian.1080p.WEB-DL.h264-RlsGrp",
            "Title.the.Series.2025.S01.Geo.1080p.WEB-DL.h264-RlsGrp",
            "Title.the.Series.2025.S01.KA.1080p.WEB-DL.h264-RlsGrp",
        ],
        &[Language::GEORGIAN],
    );
}

#[test]
fn should_parse_language_russian_and_georgian() {
    assert_exact(
        &["Title.the.Series.2025.S01.RU-KA.1080p.WEB-DL.h264-RlsGrp"],
        &[Language::RUSSIAN, Language::GEORGIAN],
    );
}

#[test]
fn should_parse_language_irish() {
    assert_contains(
        &[
            "Title.the.Series.2025.S01.Irish.1080p.WEB-DL.h264-RlsGrp",
            "Title.the.Series.2025.S01.Gaeilge.1080p.WEB-DL.h264-RlsGrp",
            "Title the Series 2025 S01 Irish 1080p WEB DL h264-RlsGrp",
        ],
        &[Language::IRISH],
    );
}

#[test]
fn should_parse_language_english_french_german_italian_portuguese_spanish() {
    assert_exact(
        &["The Boys S02 Eng Fre Ger Ita Por Spa 2160p WEBMux HDR10Plus HDR HEVC DDP SGF"],
        &[
            Language::ENGLISH,
            Language::FRENCH,
            Language::GERMAN,
            Language::ITALIAN,
            Language::PORTUGUESE,
            Language::SPANISH,
        ],
    );
}

#[test]
fn should_parse_title_and_tags() {
    let cases: &[(&str, &[&str], &str, &str)] = &[
        (
            "Name (2020) - S01E20 - [AAC 2.0].testtitle.default.eng.forced.ass",
            &["default", "forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].eng.default.testtitle.forced.ass",
            &["default", "forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].default.eng.testtitle.forced.ass",
            &["default", "forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].testtitle.forced.eng.ass",
            &["forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].eng.forced.testtitle.ass",
            &["forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].forced.eng.testtitle.ass",
            &["forced"],
            "testtitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].testtitle.default.fra.forced.ass",
            &["default", "forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].fra.default.testtitle.forced.ass",
            &["default", "forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].default.fra.testtitle.forced.ass",
            &["default", "forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].testtitle.forced.fra.ass",
            &["forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].fra.forced.testtitle.ass",
            &["forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].forced.fra.testtitle.ass",
            &["forced"],
            "testtitle",
            "French",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].ru-something-else.srt",
            &[],
            "something-else",
            "Russian",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].Full Subtitles.eng.ass",
            &[],
            "Full Subtitles",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].mytitle - 1.en.ass",
            &[],
            "mytitle",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].mytitle 1.en.ass",
            &[],
            "mytitle 1",
            "English",
        ),
        (
            "Name (2020) - S01E20 - [AAC 2.0].mytitle.en.ass",
            &[],
            "mytitle",
            "English",
        ),
    ];
    for (file_name, tags, title, language) in cases {
        let info = parse_subtitle_language_information(file_name);
        let mut actual_tags = info.language_tags.clone();
        actual_tags.sort();
        let mut expected_tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
        expected_tags.sort();
        assert_eq!(actual_tags, expected_tags, "{file_name:?}");
        assert_eq!(info.title.as_deref(), Some(*title), "{file_name:?}");
        assert_eq!(
            Some(info.language),
            Language::find_by_name(language),
            "{file_name:?}"
        );
    }
}

#[test]
fn should_not_parse_false_title() {
    for file_name in [
        "Name (2020) - S01E20 - [AAC 2.0].default.forced.ass",
        "Name (2020) - S01E20 - [AAC 2.0].default.ass",
        "Name (2020) - S01E20 - [AAC 2.0].ass",
        "Name (2020) - S01E20 - [AAC 2.0].testtitle.ass",
    ] {
        let info = parse_subtitle_language_information(file_name);
        assert_eq!(info.language, Language::UNKNOWN, "{file_name:?}");
        assert!(info.language_tags.is_empty(), "{file_name:?}");
        assert_eq!(info.raw_title, None, "{file_name:?}");
    }
}

#[test]
fn should_parse_language_regardless_of_culture() {
    let cases: &[(&str, &str)] = &[
        (
            "Title.the.Series.2009.S01E14.ICELANDIC.HDTV.XviD-LOL",
            "Icelandic",
        ),
        (
            "Title.the.Series.2009.S01E14.FINNISH.HDTV.XviD-LOL",
            "Finnish",
        ),
        (
            "Title.the.Series.2009.S01E14.VIETNAMESE.HDTV.XviD-LOL",
            "Vietnamese",
        ),
        (
            "Title.the.Series.2009.S01E14.Italian.HDTV.XviD-LOL",
            "Italian",
        ),
        (
            "Title.the.Series.S01.Irish.1080p.WEB-DL.h264-RlsGrp",
            "Irish",
        ),
        (
            "Title.the.Series.S01E01.FLEMISH.HDTV.x264-BRiGAND",
            "Flemish",
        ),
    ];
    for (title, name) in cases {
        let expected = Language::all()
            .iter()
            .find(|l| l.name == *name)
            .copied()
            .unwrap();
        assert!(parse_languages(title).contains(&expected), "{title:?}");
    }
}

#[test]
fn should_parse_subtitle_language_regardless_of_culture() {
    assert_eq!(
        parse_subtitle_language("Series Title - S01E01 - Pilot.IT.sub"),
        Language::ITALIAN
    );
}

#[test]
fn parse_language_tags_returns_tags_around_language_code() {
    assert_eq!(
        parse_language_tags("Series Title - S01E01 - Pilot.en.sdh.forced.sub"),
        vec!["sdh", "forced"]
    );
    assert_eq!(
        parse_language_tags("Series Title - S01E01 - Pilot.forced.EN.cc.sub"),
        vec!["forced", "cc"]
    );
    assert!(parse_language_tags("Series Title - S01E01 - Pilot.sub").is_empty());
}
