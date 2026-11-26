//! Shared helpers for the ported `QualityParserFixture` tests.
//!
//! Each helper checks every row of a table and reports all failing rows at
//! once, so one broken case does not hide the others.

#![allow(dead_code)]

use sonarr_parser::quality::{parse_quality, Quality, QualityDetectionSource};

fn report(failures: Vec<String>, total: usize) {
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        total,
        failures.join("\n")
    );
}

/// Upstream `ParseAndVerifyQuality`: quality must match, and the revision
/// version must be 2 for a proper and 1 otherwise.
pub fn check_quality(cases: &[(&str, bool)], expected: Quality) {
    let failures = cases
        .iter()
        .filter_map(|&(title, proper)| {
            let result = parse_quality(title);
            let version = if proper { 2 } else { 1 };
            (result.quality != expected || result.revision.version != version).then(|| {
                format!(
                    "  {title:?}: got {} v{}, expected {expected} v{version}",
                    result.quality, result.revision.version
                )
            })
        })
        .collect();
    report(failures, cases.len());
}

pub fn check_detection(
    cases: &[&str],
    source: QualityDetectionSource,
    resolution: QualityDetectionSource,
) {
    let failures = cases
        .iter()
        .filter_map(|&title| {
            let result = parse_quality(title);
            (result.source_detection_source != source
                || result.resolution_detection_source != resolution)
                .then(|| {
                    format!(
                        "  {title:?}: got source {:?} / resolution {:?}",
                        result.source_detection_source, result.resolution_detection_source
                    )
                })
        })
        .collect();
    report(failures, cases.len());
}

pub fn check_repack(cases: &[(&str, bool, i32)]) {
    let failures = cases
        .iter()
        .filter_map(|&(title, is_repack, version)| {
            let result = parse_quality(title);
            (result.revision.version != version || result.revision.is_repack != is_repack).then(
                || {
                    format!(
                        "  {title:?}: got v{} repack={}, expected v{version} repack={is_repack}",
                        result.revision.version, result.revision.is_repack
                    )
                },
            )
        })
        .collect();
    report(failures, cases.len());
}

pub fn check_version(cases: &[(&str, i32)]) {
    let failures = cases
        .iter()
        .filter_map(|&(title, version)| {
            let result = parse_quality(title);
            (result.revision.version != version).then(|| {
                format!(
                    "  {title:?}: got v{}, expected v{version}",
                    result.revision.version
                )
            })
        })
        .collect();
    report(failures, cases.len());
}
