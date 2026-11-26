//! The `TestCaseSource`-driven tests of upstream `QualityParserFixture.cs`
//! (`SelfQualityParserCases` and `OtherSourceQualityParserCases`).

#[path = "quality_support/mod.rs"]
mod support;

use sonarr_parser::quality::{parse_quality, Quality};
use support::check_quality;

const SELF_QUALITY_PARSER_CASES: &[Quality] = &[
    Quality::SDTV,
    Quality::DVD,
    Quality::WEBDL_480P,
    Quality::BLURAY_480P,
    Quality::BLURAY_576P,
    Quality::HDTV_720P,
    Quality::HDTV_1080P,
    Quality::HDTV_2160P,
    Quality::WEBDL_720P,
    Quality::WEBDL_1080P,
    Quality::WEBDL_2160P,
    Quality::BLURAY_720P,
    Quality::BLURAY_1080P,
    Quality::BLURAY_2160P,
    Quality::BLURAY_1080P_REMUX,
    Quality::BLURAY_2160P_REMUX,
];

const OTHER_SOURCE_QUALITY_PARSER_CASES: &[(&str, Quality)] = &[
    ("SD TV", Quality::SDTV),
    ("SD DVD", Quality::DVD),
    ("480p WEB-DL", Quality::WEBDL_480P),
    ("HD TV", Quality::HDTV_720P),
    ("1080p HD TV", Quality::HDTV_1080P),
    ("2160p HD TV", Quality::HDTV_2160P),
    ("720p WEB-DL", Quality::WEBDL_720P),
    ("1080p WEB-DL", Quality::WEBDL_1080P),
    ("2160p WEB-DL", Quality::WEBDL_2160P),
    ("720p BluRay", Quality::BLURAY_720P),
    ("1080p BluRay", Quality::BLURAY_1080P),
    ("2160p BluRay", Quality::BLURAY_2160P),
    ("1080p Remux", Quality::BLURAY_1080P_REMUX),
    ("2160p Remux", Quality::BLURAY_2160P_REMUX),
];

#[test]
fn parsing_our_own_quality_enum_name() {
    for quality in SELF_QUALITY_PARSER_CASES {
        let file_name = format!("My series S01E01 [{}]", quality.name);
        assert_eq!(parse_quality(&file_name).quality, *quality, "{file_name}");
    }
}

#[test]
fn should_parse_quality_from_other_source() {
    for &(quality_string, quality) in OTHER_SOURCE_QUALITY_PARSER_CASES {
        for c in ['-', '.', ' ', '_'] {
            let title = format!(
                "My series S01E01 {}",
                quality_string.replace(' ', &c.to_string())
            );
            check_quality(&[(title.as_str(), false)], quality);
        }
    }
}
