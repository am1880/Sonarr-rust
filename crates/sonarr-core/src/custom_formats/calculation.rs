//! `CustomFormatCalculationService` matching, `SpecificationMatchesGroup`,
//! scoring helpers and the custom-format-level validation of upstream's
//! `CustomFormatController`.

use std::cmp::Ordering;

use super::input::CustomFormatInput;
use super::specification::{Specification, ValidationFailure};
use crate::ids::CustomFormatId;
use crate::models::{CustomFormat, QualityProfile};

/// The specifications of one implementation type within a format and
/// whether each matched (`SpecificationMatchesGroup`).
#[derive(Debug, Clone)]
pub struct SpecificationMatchesGroup<'a> {
    pub matches: Vec<(&'a Specification, bool)>,
}

impl SpecificationMatchesGroup<'_> {
    /// Upstream `DidMatch`: no required specification failed and at least
    /// one specification matched.
    pub fn did_match(&self) -> bool {
        !(self.matches.iter().any(|(s, m)| s.required && !m)
            || self.matches.iter().all(|(_, m)| !m))
    }
}

/// Groups a format's specifications by implementation type (upstream
/// `GroupBy(t => t.GetType())`, keeping first-appearance order) and
/// evaluates each against `input`.
pub fn specification_groups<'a>(
    format: &'a CustomFormat,
    input: &CustomFormatInput<'_>,
) -> Vec<SpecificationMatchesGroup<'a>> {
    let mut groups: Vec<SpecificationMatchesGroup<'a>> = Vec::new();
    for spec in &format.specifications {
        let matched = spec.is_satisfied_by(input);
        match groups.iter_mut().find(|g| {
            g.matches
                .first()
                .is_some_and(|(s, _)| s.kind.same_type(&spec.kind))
        }) {
            Some(group) => group.matches.push((spec, matched)),
            None => groups.push(SpecificationMatchesGroup {
                matches: vec![(spec, matched)],
            }),
        }
    }
    groups
}

/// Whether a custom format applies: every implementation group matched.
/// A format without specifications matches everything, as upstream.
pub fn format_matches(format: &CustomFormat, input: &CustomFormatInput<'_>) -> bool {
    specification_groups(format, input)
        .iter()
        .all(SpecificationMatchesGroup::did_match)
}

/// Upstream `ParseCustomFormat(CustomFormatInput, allCustomFormats)`: the
/// matching formats, ordered by name.
pub fn parse_custom_formats(
    input: &CustomFormatInput<'_>,
    all_formats: &[CustomFormat],
) -> Vec<CustomFormat> {
    let mut matched: Vec<CustomFormat> = all_formats
        .iter()
        .filter(|f| format_matches(f, input))
        .cloned()
        .collect();
    matched.sort_by(|a, b| compare_names(&a.name, &b.name));
    matched
}

/// Approximates .NET's default culture-sensitive string ordering used by
/// `OrderBy(x => x.Name)`: case-insensitive first, then lower case before
/// upper case. Stable for equal names.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| s.to_lowercase();
    fold(a).cmp(&fold(b)).then_with(|| {
        for (ca, cb) in a.chars().zip(b.chars()) {
            if ca != cb {
                // Lower case sorts before upper case in culture comparisons.
                return match (ca.is_lowercase(), cb.is_lowercase()) {
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => ca.cmp(&cb),
                };
            }
        }
        a.len().cmp(&b.len())
    })
}

/// The ids of `formats`, for [`QualityProfile::calculate_custom_format_score`].
pub fn format_ids(formats: &[CustomFormat]) -> Vec<CustomFormatId> {
    formats.iter().map(|f| f.id).collect()
}

/// The profile's score for a set of matched formats
/// (`QualityProfile.CalculateCustomFormatScore`).
pub fn custom_format_score(profile: &QualityProfile, formats: &[CustomFormat]) -> i32 {
    profile.calculate_custom_format_score(&format_ids(formats))
}

/// Matches `input` against `all_formats` and scores the result with
/// `profile`: the `(CustomFormats, CustomFormatScore)` pair callers store
/// on a `RemoteEpisode` / `LocalEpisode`.
pub fn parse_and_score(
    input: &CustomFormatInput<'_>,
    all_formats: &[CustomFormat],
    profile: &QualityProfile,
) -> (Vec<CustomFormat>, i32) {
    let formats = parse_custom_formats(input, all_formats);
    let score = custom_format_score(profile, &formats);
    (formats, score)
}

/// Validation of a custom format as upstream's API controller does it
/// (excluding the name-uniqueness check, which needs the other formats:
/// see [`validate_custom_format_name_unique`]): name not empty, at least
/// one condition, condition names not blank, then each specification's
/// own validation.
pub fn validate_custom_format(format: &CustomFormat) -> Vec<ValidationFailure> {
    let mut failures = Vec::new();
    if format.name.trim().is_empty() {
        failures.push(ValidationFailure {
            property_name: "Name".into(),
            error_message: "'Name' must not be empty.".into(),
        });
    }
    if format.specifications.is_empty() {
        failures.push(ValidationFailure {
            property_name: "Specifications".into(),
            error_message: "'Specifications' must not be empty.".into(),
        });
        failures.push(ValidationFailure {
            property_name: String::new(),
            error_message: "Must contain at least one Condition".into(),
        });
    }
    if format
        .specifications
        .iter()
        .any(|s| s.name.trim().is_empty())
    {
        failures.push(ValidationFailure {
            property_name: String::new(),
            error_message: "Condition name(s) cannot be empty or consist of only spaces".into(),
        });
    }
    for spec in &format.specifications {
        failures.extend(spec.validate());
    }
    failures
}

/// Upstream's `Must be unique.` rule: no other format (different id) has
/// exactly the same name.
pub fn validate_custom_format_name_unique(
    format: &CustomFormat,
    all_formats: &[CustomFormat],
) -> Option<ValidationFailure> {
    all_formats
        .iter()
        .any(|f| f.name == format.name && f.id != format.id)
        .then(|| ValidationFailure {
            property_name: "Name".into(),
            error_message: "Must be unique.".into(),
        })
}
