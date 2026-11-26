//! Ported from upstream `NzbDrone.Core.Test/Qualities/QualityFixture.cs`,
//! `QualityFinderFixture.cs` and `RevisionComparableFixture.cs`.

use sonarr_parser::quality::{find_by_source_and_resolution, Quality, QualitySource, Revision};

// ---- QualityFixture ----

const INT_CASES: &[(i32, Quality)] = &[
    (0, Quality::UNKNOWN),
    (1, Quality::SDTV),
    (2, Quality::DVD),
    (3, Quality::WEBDL_1080P),
    (4, Quality::HDTV_720P),
    (5, Quality::WEBDL_720P),
    (6, Quality::BLURAY_720P),
    (7, Quality::BLURAY_1080P),
    (8, Quality::WEBDL_480P),
    (9, Quality::HDTV_1080P),
    (10, Quality::RAWHD),
    (16, Quality::HDTV_2160P),
    (18, Quality::WEBDL_2160P),
    (19, Quality::BLURAY_2160P),
];

#[test]
fn should_be_able_to_convert_int_to_quality_types() {
    for &(id, expected) in INT_CASES {
        assert_eq!(Quality::find_by_id(id), Some(expected), "{id}");
    }
}

#[test]
fn should_be_able_to_convert_quality_types_to_int() {
    for &(expected, quality) in INT_CASES {
        assert_eq!(quality.id, expected, "{quality}");
    }
}

// ---- QualityFinderFixture ----

#[test]
fn should_return_sdtv() {
    for source in [QualitySource::Television, QualitySource::Unknown] {
        assert_eq!(find_by_source_and_resolution(source, 480), Quality::SDTV);
    }
}

#[test]
fn should_return_hdtv_720p() {
    for source in [QualitySource::Television, QualitySource::Unknown] {
        assert_eq!(
            find_by_source_and_resolution(source, 720),
            Quality::HDTV_720P
        );
    }
}

#[test]
fn should_return_hdtv_1080p() {
    for source in [QualitySource::Television, QualitySource::Unknown] {
        assert_eq!(
            find_by_source_and_resolution(source, 1080),
            Quality::HDTV_1080P
        );
    }
}

#[test]
fn should_return_bluray720p() {
    for source in [QualitySource::Bluray, QualitySource::Dvd] {
        assert_eq!(
            find_by_source_and_resolution(source, 720),
            Quality::BLURAY_720P
        );
    }
}

// ---- RevisionComparableFixture ----

fn rev(version: i32, real: i32) -> Revision {
    Revision::new(version, real, false)
}

#[test]
fn should_be_greater_when_first_quality_is_a_real() {
    assert!(rev(1, 1) > Revision::default());
}

#[test]
fn should_be_greater_when_first_quality_is_a_proper() {
    assert!(rev(2, 0) > Revision::default());
}

#[test]
fn should_be_greater_when_first_is_a_proper_for_a_real() {
    assert!(rev(2, 1) > rev(1, 1));
}

#[test]
fn should_be_lesser_when_second_quality_is_a_real() {
    assert!(Revision::default() < rev(1, 1));
}

#[test]
fn should_be_lesser_when_second_quality_is_a_proper() {
    assert!(Revision::default() < rev(2, 0));
}

#[test]
fn should_be_lesser_when_second_is_a_proper_for_a_real() {
    assert!(rev(1, 1) < rev(2, 1));
}

#[test]
fn should_be_equal_when_both_real_and_version_match() {
    assert_eq!(
        Revision::default().cmp(&Revision::default()),
        std::cmp::Ordering::Equal
    );
}

#[test]
fn should_be_equal_when_both_real_and_version_match_for_real() {
    assert_eq!(rev(1, 1).cmp(&rev(1, 1)), std::cmp::Ordering::Equal);
}

#[test]
fn should_be_equal_when_both_real_and_version_match_for_real_proper() {
    assert_eq!(rev(2, 1).cmp(&rev(2, 1)), std::cmp::Ordering::Equal);
}

#[test]
#[allow(clippy::nonminimal_bool)]
fn equal_operator_tests() {
    let first = Revision::default();
    let second = Revision::default();

    assert!(!(first > second));
    assert!(!(first < second));
    assert!(!(first != second));
    assert!(first >= second);
    assert!(first <= second);
    assert!(first == second);
}

#[test]
#[allow(clippy::nonminimal_bool)]
fn greater_than_operator_tests() {
    let first = rev(2, 0);
    let second = Revision::default();

    assert!(first > second);
    assert!(!(first < second));
    assert!(first != second);
    assert!(first >= second);
    assert!(!(first <= second));
    assert!(!(first == second));
}

#[test]
#[allow(clippy::nonminimal_bool)]
fn less_than_operator_tests() {
    let first = Revision::default();
    let second = rev(2, 0);

    assert!(!(first > second));
    assert!(first < second);
    assert!(first != second);
    assert!(!(first >= second));
    assert!(first <= second);
    assert!(!(first == second));
}

/// Upstream `operating_on_nulls`: any revision compares greater than null.
/// Rust has no null revision; `Option` ordering gives the same result.
#[test]
fn operating_on_nulls() {
    let some = Some(Revision::default());
    assert!(some > None);
    assert!(some >= None);
    assert!(!(some < None));
    assert!(!(some <= None));
}
