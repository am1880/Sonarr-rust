//! Ported from upstream `src/NzbDrone.Core.Test/ParserTests`: the `[Test]`
//! (non-table) cases and `[TestCaseSource]` tables of SeasonParserFixture,
//! DailyEpisodeParserFixture, CrapParserFixture, ReleaseGroupParserFixture,
//! SeriesTitleInfoFixture, IsPossibleSpecialEpisodeFixture, ParserFixture and
//! HashedReleaseFixture.

#[macro_use]
mod title_support;

use sonarr_parser::title::*;
use sonarr_parser::ParsedEpisodeInfo;
use title_support::*;

#[test]
fn season_parser_should_not_parse_season_folders() {
    assert!(parse_title("Season 3").is_none());
}

#[test]
fn daily_should_parse_daily_episode_into_season_zero() {
    let r = parse_title("A.Late.Talk.Show.2010.10.11.Johnny.Knoxville.iTouch-MW").expect("parse");
    assert_eq!(r.season_numbers, vec![0]);
}

#[test]
fn crap_should_not_parse_md5() {
    let mut hash = "CRAPPY TEST SEED".to_string();
    for _ in 0..100 {
        let digest = md5(hash.as_bytes());
        hash = digest.iter().map(|b| format!("{b:02X}")).collect();
        assert!(parse_title(&hash).is_none(), "parsed {hash}");
    }
}

#[test]
fn release_group_should_not_include_extension_in_release_group() {
    let path = os_agnostic(r"C:\Test\Doctor.Series.2005.s01e01.internal.bdrip.x264-archivist.mkv");
    let r = parse_path(&path).expect("parse");
    assert_eq!(r.release_group.as_deref(), Some("archivist"));
}

const SERIES_TITLE_NO_YEAR: &str = "Series.Title.S01E01.pilot.720p.hdtv";
const SERIES_TITLE_YEAR: &str = "Series.Title.2004.S01E01.pilot.720p.hdtv";

#[test]
fn series_title_info_should_have_year_zero_when_title_doesnt_have_a_year() {
    let info = parse_title(SERIES_TITLE_NO_YEAR)
        .expect("parse")
        .series_title_info;
    assert_eq!(info.year, 0);
}

#[test]
fn series_title_info_same_title_and_title_without_year_without_year() {
    let info = parse_title(SERIES_TITLE_NO_YEAR)
        .expect("parse")
        .series_title_info;
    assert_eq!(info.title, info.title_without_year);
}

#[test]
fn series_title_info_should_have_year_when_title_has_a_year() {
    let info = parse_title(SERIES_TITLE_YEAR)
        .expect("parse")
        .series_title_info;
    assert_eq!(info.year, 2004);
}

#[test]
fn series_title_info_should_have_year_in_title_when_title_has_a_year() {
    let info = parse_title(SERIES_TITLE_YEAR)
        .expect("parse")
        .series_title_info;
    assert_eq!(info.title, "Series Title 2004");
}

#[test]
fn series_title_info_title_without_year_should_not_contain_year() {
    let info = parse_title(SERIES_TITLE_YEAR)
        .expect("parse")
        .series_title_info;
    assert_eq!(info.title_without_year, "Series Title");
}

#[test]
fn is_possible_special_should_not_treat_files_without_a_series_title_as_a_special() {
    let info = ParsedEpisodeInfo {
        episode_numbers: vec![7],
        season_numbers: vec![1],
        series_title: String::new(),
        ..Default::default()
    };
    assert!(!info.is_possible_special_episode());
}

#[test]
fn is_possible_special_should_return_true_when_episode_numbers_is_empty() {
    let info = ParsedEpisodeInfo {
        season_numbers: vec![1],
        series_title: String::new(),
        ..Default::default()
    };
    assert!(info.is_possible_special_episode());
}

#[test]
fn normalize_should_remove_a_from_middle_of_title() {
    for dirty in ["word.a.word", "word a word", "word-a-word"] {
        assert_eq!(clean_series_title(dirty), "wordword", "{dirty}");
    }
}

#[test]
fn normalize_should_not_clean_trailing_a() {
    assert_eq!(clean_series_title("Series Title A"), "seriestitlea");
}

#[test]
fn parser_should_remove_accents_from_title() {
    assert_eq!(clean_series_title("Seri\u{00E0}es"), "seriaes");
}

/// Upstream `HashedReleaseFixture.HashedReleaseParserCases`: path, series
/// title, release group. (Upstream also asserts the quality, which is owned
/// by the quality parser and covered by its own fixtures.)
const HASHED_RELEASES: &[(&str, &str, Option<&str>)] = &[
    (
        r#"C:\Test\Some.Hashed.Release.S01E01.720p.WEB-DL.AAC2.0.H.264-Mercury\0e895c37245186812cb08aab1529cf8ee389dd05.mkv"#,
        "Some Hashed Release",
        Some("Mercury"),
    ),
    (
        r#"C:\Test\0e895c37245186812cb08aab1529cf8ee389dd05\Some.Hashed.Release.S01E01.720p.WEB-DL.AAC2.0.H.264-Mercury.mkv"#,
        "Some Hashed Release",
        Some("Mercury"),
    ),
    (
        r#"C:\Test\Fake.Dir.S01E01-Test\yrucreM-462.H.0.2CAA.LD-BEW.p027.10E10S.esaeleR.dehsaH.emoS.mkv"#,
        "Some Hashed Release",
        Some("Mercury"),
    ),
    (
        r#"C:\Test\Fake.Dir.S01E01-Test\yrucreM-LN 1.5DD LD-BEW P0801 10E10S esaeleR dehsaH emoS.mkv"#,
        "Some Hashed Release",
        Some("Mercury"),
    ),
    (
        r#"C:\Test\Title.S01E10.DVDRip.XviD-SONARR\AHFMZXGHEWD660.mkv"#,
        "Title",
        Some("SONARR"),
    ),
    (
        r#"C:\Test\Show Title.S02E12.1080p.BluRay.x264-SONARR\Backup_72023S02-12.mkv"#,
        "Show Title",
        Some("SONARR"),
    ),
    (
        r#"C:\Test\Title S04E08 Chupacabra 720p WEB-DL DD5 1 H 264-ECI\123.mkv"#,
        "Title",
        Some("ECI"),
    ),
    (
        r#"C:\Test\Title S04E08 Chupacabra 720p WEB-DL DD5 1 H 264-ECI\abc.mkv"#,
        "Title",
        Some("ECI"),
    ),
    (
        r#"C:\Test\Title S04E08 Chupacabra 720p WEB-DL DD5 1 H 264-ECI\b00bs.mkv"#,
        "Title",
        Some("ECI"),
    ),
    (
        r#"C:\Test\The.Show.Title.S02E23.720p.HDTV.x264-NZBgeek/cgajsofuejsa501.mkv"#,
        "The Show Title",
        Some("NZBgeek"),
    ),
    (
        r#"C:\Test\Show.Title.S03E04.1080p.WEB-DL.DD5.1.H264-RARBG\170424_26.mkv"#,
        "Show Title",
        Some("RARBG"),
    ),
    (
        r#"C:\Test\XxQVHK4GJMP3n2dLpmhW\XxQVHK4GJMP3n2dLpmhW\MKV\010E70S.nuF.fo.snoS.mkv"#,
        "Sons of Fun",
        None,
    ),
    (r#"50E50S.denorD.mkv"#, "Droned", None),
    (
        r#"C:\Test\XxQVHK4GJMP3n2dLpmhW\XxQVHK4GJMP3n2dLpmhW\50E50S.denorD.mkv"#,
        "Droned",
        None,
    ),
    (
        r#"C:\Test\Series.Title.S02E24.720p.HDTV.H.264\abc.xyz.af6021c37f7852.mkv"#,
        "Series Title",
        None,
    ),
    (
        r#"C:\Test\tv\Series.Title.S04E03.Episode.Name.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb\cwnOJYks5E2WP7zGuzPkdkRK3JkWw0.mkv"#,
        "Series Title",
        Some("NTb"),
    ),
    (
        r#"C:\Test\tv\Series.Title.2017.S04E07.Episode.Name.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb/s2e2fYzx5xJhuBjHn5ZXE07Ebi.mkv"#,
        "Series Title 2017",
        Some("NTb"),
    ),
    (
        r#"C:\Test\tv\Series.Title.S04E03.Episode.Name.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb\zM0vnVU1SoV4uwTihfzTHkYmJPBemgN3MqXG1fY.mkv"#,
        "Series Title",
        Some("NTb"),
    ),
    (
        r#"C:\Test\tv\Series.Title.2019.S02E02.The.Episode.of.Names.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb/46XuzmawYQeUBwNdH2Hw2996.mkv"#,
        "Series Title 2019",
        Some("NTb"),
    ),
    (
        r#"C:\Test\Fake.Dir.S01E01-Test\11E-20S seires.mkv"#,
        "series",
        None,
    ),
];

#[test]
fn hashed_release_should_properly_parse_hashed_releases() {
    run(
        "HashedReleaseFixture.should_properly_parse_hashed_releases",
        HASHED_RELEASES,
        |(path, title, group)| {
            let path = if path.contains('\\') || path.contains('/') {
                os_agnostic(path)
            } else {
                path.to_string()
            };
            let r = parse_path(&path).ok_or("ParsePath returned None")?;
            check!(r.series_title, *title);
            check!(r.release_group.as_deref(), *group);
            Ok(())
        },
    );
}

/// Minimal MD5 (RFC 1321) for the md5-hash fixture.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (
        0x6745_2301u32,
        0xefcd_ab89u32,
        0x98ba_dcfeu32,
        0x1032_5476u32,
    );
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

#[test]
fn md5_known_vector() {
    let hex: String = md5(b"").iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "d41d8cd98f00b204e9800998ecf8427e");
}
