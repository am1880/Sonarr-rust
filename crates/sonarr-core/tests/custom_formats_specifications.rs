//! Ports of upstream `NzbDrone.Core.Test/CustomFormats/Specifications/**`
//! plus tests for the specifications upstream has no fixture for.

use std::borrow::Cow;

use sonarr_core::custom_formats::{
    CustomFormatInput, RegexPattern, Specification, SpecificationKind,
};
use sonarr_core::models::{
    IndexerFlags, Language, ParsedEpisodeInfo, Quality, QualityModel, ReleaseType, Series,
};

const MB: i64 = 1024 * 1024;
const GB: i64 = 1024 * MB;

fn english_series() -> Series {
    Series {
        title: "Series Title".into(),
        original_language: Language::ENGLISH,
        ..Default::default()
    }
}

fn language_input<'a>(series: &'a Series, languages: Vec<Language>) -> CustomFormatInput<'a> {
    CustomFormatInput {
        episode_info: Some(Cow::Owned(ParsedEpisodeInfo::default())),
        series: Some(series),
        size: 100 * MB,
        languages: Cow::Owned(languages),
        filename: Some("Series.Title.S01E01".into()),
        ..Default::default()
    }
}

fn language_spec(value: Language, except: bool, negate: bool) -> Specification {
    Specification {
        negate,
        ..Specification::new(
            "lang",
            SpecificationKind::Language {
                value: value.id,
                except_language: except,
            },
        )
    }
}

// ---- SingleLanguageFixture ----

mod single_language {
    use super::*;

    fn input(series: &Series) -> CustomFormatInput<'_> {
        language_input(series, vec![Language::FRENCH])
    }

    #[test]
    fn should_match_same_language() {
        let s = english_series();
        assert!(language_spec(Language::FRENCH, false, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_different_language() {
        let s = english_series();
        assert!(!language_spec(Language::SPANISH, false, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_negated_same_language() {
        let s = english_series();
        assert!(!language_spec(Language::FRENCH, false, true).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_match_negated_different_language() {
        let s = english_series();
        assert!(language_spec(Language::SPANISH, false, true).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_match_negated_except_language_if_language_is_only_present_language() {
        let s = english_series();
        assert!(language_spec(Language::FRENCH, true, true).is_satisfied_by(&input(&s)));
    }
}

// ---- MultiLanguageFixture ----

mod multi_language {
    use super::*;

    fn input(series: &Series) -> CustomFormatInput<'_> {
        language_input(series, vec![Language::ENGLISH, Language::FRENCH])
    }

    #[test]
    fn should_match_one_language() {
        let s = english_series();
        assert!(language_spec(Language::FRENCH, false, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_match_language_if_other_languages_are_present() {
        let s = english_series();
        assert!(language_spec(Language::FRENCH, true, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_match_language_if_not_original_language_is_present() {
        let s = english_series();
        assert!(language_spec(Language::ORIGINAL, true, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_different_language() {
        let s = english_series();
        assert!(!language_spec(Language::SPANISH, false, false).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_negated_when_one_language_matches() {
        let s = english_series();
        assert!(!language_spec(Language::FRENCH, false, true).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_negated_when_all_languages_do_not_match() {
        let s = english_series();
        assert!(language_spec(Language::SPANISH, false, true).is_satisfied_by(&input(&s)));
    }

    #[test]
    fn should_not_match_negate_language_if_other_languages_are_present() {
        let s = english_series();
        assert!(!language_spec(Language::SPANISH, true, true).is_satisfied_by(&input(&s)));
    }
}

// ---- OriginalLanguageFixture ----

mod original_language {
    use super::*;

    #[test]
    fn should_match_same_single_language() {
        let s = english_series();
        let input = language_input(&s, vec![Language::ENGLISH]);
        assert!(language_spec(Language::ORIGINAL, false, false).is_satisfied_by(&input));
    }

    #[test]
    fn should_not_match_different_single_language() {
        let s = english_series();
        let input = language_input(&s, vec![Language::FRENCH]);
        assert!(!language_spec(Language::ORIGINAL, false, false).is_satisfied_by(&input));
    }

    #[test]
    fn should_not_match_negated_same_single_language() {
        let s = english_series();
        let input = language_input(&s, vec![Language::ENGLISH]);
        assert!(!language_spec(Language::ORIGINAL, false, true).is_satisfied_by(&input));
    }

    #[test]
    fn should_match_negated_different_single_language() {
        let s = english_series();
        let input = language_input(&s, vec![Language::FRENCH]);
        assert!(language_spec(Language::ORIGINAL, false, true).is_satisfied_by(&input));
    }

    #[test]
    fn original_is_compared_literally_without_episode_info() {
        let s = english_series();
        let mut input = language_input(&s, vec![Language::ENGLISH]);
        input.episode_info = None;
        assert!(!language_spec(Language::ORIGINAL, false, false).is_satisfied_by(&input));
    }

    #[test]
    fn original_is_compared_literally_when_series_original_language_unknown() {
        let s = Series {
            original_language: Language::UNKNOWN,
            ..Default::default()
        };
        let input = language_input(&s, vec![Language::UNKNOWN]);
        assert!(!language_spec(Language::ORIGINAL, false, false).is_satisfied_by(&input));
        let input = language_input(&s, vec![Language::ORIGINAL]);
        assert!(language_spec(Language::ORIGINAL, false, false).is_satisfied_by(&input));
    }
}

// ---- ReleaseTypeFixture (inputs built by hand instead of parsed) ----

mod release_type {
    use super::*;

    fn release(release_type: ReleaseType) -> CustomFormatInput<'static> {
        CustomFormatInput {
            episode_info: Some(Cow::Owned(ParsedEpisodeInfo::default())),
            release_type,
            ..Default::default()
        }
    }

    fn spec(value: ReleaseType) -> Specification {
        Specification::new(
            "rt",
            SpecificationKind::ReleaseType {
                value: value.as_i32(),
            },
        )
    }

    // "Series.Title.S01-S03.1080p.BluRay.x264-RlsGrp" parses as a multi-season pack.
    #[test]
    fn should_match_multi_season_pack() {
        assert!(spec(ReleaseType::MultiSeasonPack)
            .is_satisfied_by(&release(ReleaseType::MultiSeasonPack)));
    }

    // "Series.Title.S01.1080p.BluRay.x264-RlsGrp" parses as a season pack.
    #[test]
    fn should_not_match_single_season_pack_as_multi_season_pack() {
        assert!(
            !spec(ReleaseType::MultiSeasonPack).is_satisfied_by(&release(ReleaseType::SeasonPack))
        );
    }

    #[test]
    fn should_not_match_multi_season_pack_as_season_pack() {
        assert!(
            !spec(ReleaseType::SeasonPack).is_satisfied_by(&release(ReleaseType::MultiSeasonPack))
        );
    }

    #[test]
    fn should_match_single_season_pack_as_season_pack() {
        assert!(spec(ReleaseType::SeasonPack).is_satisfied_by(&release(ReleaseType::SeasonPack)));
    }

    #[test]
    fn should_be_valid_for_multi_season_pack() {
        assert!(spec(ReleaseType::MultiSeasonPack).validate().is_empty());
    }

    #[test]
    fn should_be_invalid_for_undefined_value() {
        let s = Specification::new("rt", SpecificationKind::ReleaseType { value: 5 });
        let failures = s.validate();
        assert_eq!(failures.len(), 1);
        assert_eq!(
            failures[0].error_message,
            "Invalid release type condition value: 5"
        );
    }
}

// ---- Regex specifications ----

fn title_input(title: &str) -> CustomFormatInput<'static> {
    CustomFormatInput {
        episode_info: Some(Cow::Owned(ParsedEpisodeInfo {
            release_title: title.into(),
            release_group: Some("RlsGrp".into()),
            ..Default::default()
        })),
        ..Default::default()
    }
}

fn title_spec(pattern: &str) -> Specification {
    Specification::new(
        "title",
        SpecificationKind::ReleaseTitle {
            value: RegexPattern::new(pattern),
        },
    )
}

fn group_spec(pattern: &str) -> Specification {
    Specification::new(
        "group",
        SpecificationKind::ReleaseGroup {
            value: RegexPattern::new(pattern),
        },
    )
}

#[test]
fn release_title_is_case_insensitive() {
    let input = title_input("Series.Title.S01E01.1080p.WEB-DL.X264-RlsGrp");
    assert!(title_spec(r"(x|h)\.?264").is_satisfied_by(&input));
    assert!(title_spec("web-dl").is_satisfied_by(&input));
    assert!(!title_spec("x265").is_satisfied_by(&input));
}

#[test]
fn release_title_matches_filename_too() {
    let mut input = title_input("Series.Title.S01E01.1080p.WEB-DL-RlsGrp");
    input.filename = Some("Series.Title.S01E01.HEVC.mkv".into());
    assert!(title_spec(r"(((x|h)\.?265)|(HEVC))").is_satisfied_by(&input));
}

#[test]
fn release_title_negate() {
    let input = title_input("Series.Title.S01E01.1080p.x264-RlsGrp");
    let mut spec = title_spec("x264");
    spec.negate = true;
    assert!(!spec.is_satisfied_by(&input));
    let mut spec = title_spec("x265");
    spec.negate = true;
    assert!(spec.is_satisfied_by(&input));
}

#[test]
fn regex_supports_dotnet_lookahead() {
    // Upstream "Surround Sound" preset uses a negative lookahead.
    let spec = title_spec(r"DTS.?(HD|ES|X(?!\D))|TRUEHD|ATMOS|DD(\+|P).?([5-9])|EAC3.?([5-9])");
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.1080p.DTS-X")));
    // `X(?!\D)`: an X followed by a non-digit does not count.
    assert!(!spec.is_satisfied_by(&title_input("Series.S01E01.DTS-X.1080p")));
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.DD+5.1.1080p")));
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.DTSX1.1080p")));
    assert!(!spec.is_satisfied_by(&title_input("Series.S01E01.DTSXyz.AAC")));
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.dts-hd.MA")));

    let positive = title_spec(r"1080p(?=\.web)");
    assert!(positive.is_satisfied_by(&title_input("Series.S01E01.1080p.WEB-DL")));
    assert!(!positive.is_satisfied_by(&title_input("Series.S01E01.1080p.BluRay")));
}

#[test]
fn regex_supports_dotnet_lookbehind() {
    let spec = title_spec(r"(?<!\bnot\.)amzn");
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.AMZN.WEB-DL")));
    assert!(!spec.is_satisfied_by(&title_input("Series.S01E01.not.AMZN.WEB-DL")));
    let positive = title_spec(r"(?<=\[)HorribleSubs(?=\])");
    assert!(positive.is_satisfied_by(&title_input("[HorribleSubs] Series - 01 [1080p]")));
    assert!(!positive.is_satisfied_by(&title_input("HorribleSubs Series - 01 [1080p]")));
}

#[test]
fn regex_supports_named_groups_and_backreferences() {
    let spec = title_spec(r"\b(?<hcsub>(\w+SUBS?)\b)|(?<hc>(HC|SUBBED))\b");
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.KORSUB.1080p")));
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.HC.1080p")));
    assert!(!spec.is_satisfied_by(&title_input("Series.S01E01.1080p")));

    let backref = title_spec(r"(?<word>\w+)\.\k<word>");
    assert!(backref.is_satisfied_by(&title_input("Series.Series.S01E01")));
    assert!(!backref.is_satisfied_by(&title_input("Series.Other.S01E01")));
}

#[test]
fn regex_word_boundaries_and_unicode() {
    let spec = title_spec(r"\b(SPARKS|Framestor)\b");
    assert!(spec.is_satisfied_by(&title_input("Series.S01E01.1080p.BluRay.x264-SPARKS")));
    assert!(!spec.is_satisfied_by(&title_input("Series.S01E01.1080p.BluRay.x264-SPARKSX")));
    // .NET IgnoreCase folds non-ASCII letters too.
    assert!(title_spec("ÉPISODE").is_satisfied_by(&title_input("Série.épisode.01")));
}

#[test]
fn invalid_regex_never_matches_and_fails_validation() {
    let spec = title_spec(r"(unclosed");
    assert!(!spec.is_satisfied_by(&title_input("(unclosed")));
    let failures = spec.validate();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "Value");
    assert!(RegexPattern::try_new("(unclosed").is_err());
    assert!(RegexPattern::try_new("ok").is_ok());
}

#[test]
fn empty_regex_fails_validation() {
    for pattern in ["", "   "] {
        let failures = title_spec(pattern).validate();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].error_message, "Regex Pattern must not be empty");
        assert!(!title_spec(pattern).is_satisfied_by(&title_input("anything")));
    }
}

#[test]
fn release_group_matches_group_only() {
    let input = title_input("Series.S01E01.1080p-Other");
    assert!(group_spec("^rlsgrp$").is_satisfied_by(&input));
    assert!(!group_spec("Other").is_satisfied_by(&input));
    let no_group = CustomFormatInput {
        episode_info: Some(Cow::Owned(ParsedEpisodeInfo::default())),
        ..Default::default()
    };
    assert!(!group_spec(".*").is_satisfied_by(&no_group));
    let mut negated = group_spec(".*");
    negated.negate = true;
    assert!(negated.is_satisfied_by(&no_group));
}

// ---- Quality-based specifications ----

fn quality_input(quality: Quality) -> CustomFormatInput<'static> {
    CustomFormatInput {
        episode_info: Some(Cow::Owned(ParsedEpisodeInfo {
            quality: QualityModel {
                quality,
                ..Default::default()
            },
            ..Default::default()
        })),
        ..Default::default()
    }
}

#[test]
fn source_specification() {
    let bluray = Specification::new("s", SpecificationKind::Source { value: 6 });
    assert!(bluray.is_satisfied_by(&quality_input(Quality::BLURAY_1080P)));
    assert!(!bluray.is_satisfied_by(&quality_input(Quality::WEBDL_1080P)));
    let unknown = Specification::new("s", SpecificationKind::Source { value: 0 });
    assert!(unknown.is_satisfied_by(&CustomFormatInput::default()));
    assert!(bluray.validate().is_empty());
    let invalid = Specification::new("s", SpecificationKind::Source { value: 8 });
    assert_eq!(
        invalid.validate()[0].error_message,
        "Invalid source condition value: 8"
    );
}

#[test]
fn resolution_specification() {
    let r1080 = Specification::new("r", SpecificationKind::Resolution { value: 1080 });
    assert!(r1080.is_satisfied_by(&quality_input(Quality::HDTV_1080P)));
    assert!(!r1080.is_satisfied_by(&quality_input(Quality::HDTV_720P)));
    let unknown = Specification::new("r", SpecificationKind::Resolution { value: 0 });
    assert!(unknown.is_satisfied_by(&CustomFormatInput::default()));
    assert!(r1080.validate().is_empty());
    let invalid = Specification::new("r", SpecificationKind::Resolution { value: 1081 });
    assert_eq!(
        invalid.validate()[0].error_message,
        "Invalid resolution condition value: 1081"
    );
}

// ---- Size ----

fn size_input(size: i64) -> CustomFormatInput<'static> {
    CustomFormatInput {
        size,
        ..Default::default()
    }
}

#[test]
fn size_specification_bounds() {
    let spec = Specification::new("size", SpecificationKind::Size { min: 1.0, max: 2.5 });
    assert!(!spec.is_satisfied_by(&size_input(GB)), "min is exclusive");
    assert!(spec.is_satisfied_by(&size_input(GB + 1)));
    assert!(
        spec.is_satisfied_by(&size_input(2 * GB + GB / 2)),
        "max is inclusive"
    );
    assert!(!spec.is_satisfied_by(&size_input(2 * GB + GB / 2 + 1)));
    assert!(!spec.is_satisfied_by(&size_input(0)));
}

#[test]
fn size_specification_validation() {
    let valid = Specification::new("size", SpecificationKind::Size { min: 0.0, max: 1.0 });
    assert!(valid.validate().is_empty());

    let negative = Specification::new(
        "size",
        SpecificationKind::Size {
            min: -1.0,
            max: 1.0,
        },
    );
    let failures = negative.validate();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].property_name, "Min");

    let inverted = Specification::new("size", SpecificationKind::Size { min: 2.0, max: 1.0 });
    let failures = inverted.validate();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].error_message, "'Max' must be greater than '2'.");

    let equal = Specification::new("size", SpecificationKind::Size { min: 1.0, max: 1.0 });
    assert_eq!(equal.validate().len(), 1);

    let infinite = Specification::new(
        "size",
        SpecificationKind::Size {
            min: 0.0,
            max: f64::INFINITY,
        },
    );
    assert_eq!(infinite.validate().len(), 1);
}

// ---- Indexer flags ----

#[test]
fn indexer_flag_specification() {
    let freeleech = Specification::new(
        "flag",
        SpecificationKind::IndexerFlag {
            value: IndexerFlags::FREELEECH.bits(),
        },
    );
    let mut flags = IndexerFlags::FREELEECH;
    flags.insert(IndexerFlags::INTERNAL);
    let input = CustomFormatInput {
        indexer_flags: flags,
        ..Default::default()
    };
    assert!(freeleech.is_satisfied_by(&input));
    let scene = Specification::new(
        "flag",
        SpecificationKind::IndexerFlag {
            value: IndexerFlags::SCENE.bits(),
        },
    );
    assert!(!scene.is_satisfied_by(&input));
    assert!(freeleech.validate().is_empty());
}

#[test]
fn indexer_flag_validation() {
    let zero = Specification::new("flag", SpecificationKind::IndexerFlag { value: 0 });
    let failures = zero.validate();
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[0].error_message, "'Value' must not be empty.");
    assert_eq!(
        failures[1].error_message,
        "Invalid indexer flag condition value: 0"
    );
    let combined = Specification::new("flag", SpecificationKind::IndexerFlag { value: 3 });
    assert_eq!(combined.validate().len(), 1);
}

#[test]
fn language_validation() {
    assert!(language_spec(Language::ORIGINAL, false, false)
        .validate()
        .is_empty());
    assert!(language_spec(Language::UNKNOWN, false, false)
        .validate()
        .is_empty());
    let invalid = Specification::new(
        "lang",
        SpecificationKind::Language {
            value: 999,
            except_language: false,
        },
    );
    assert_eq!(
        invalid.validate()[0].error_message,
        "Invalid Language condition value: 999"
    );
}
