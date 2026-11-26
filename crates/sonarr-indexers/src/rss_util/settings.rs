//! Settings shared by the RSS-based indexers: `SeedCriteriaSettings` and
//! the validation helpers upstream gets from FluentValidation.

use serde::{Deserialize, Deserializer, Serialize};

/// Upstream `IndexerDefaults.MINIMUM_SEEDERS`.
pub const MINIMUM_SEEDERS: i32 = 1;

/// A validation failure (upstream `ValidationFailure`); warnings do not
/// make settings invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationFailure {
    pub property_name: String,
    pub error_message: String,
    pub is_warning: bool,
}

impl ValidationFailure {
    pub fn error(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            error_message: message.into(),
            is_warning: false,
        }
    }

    pub fn warning(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            error_message: message.into(),
            is_warning: true,
        }
    }
}

/// The outcome of validating settings (upstream
/// `NzbDroneValidationResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidationResult {
    pub failures: Vec<ValidationFailure>,
}

impl ValidationResult {
    /// True when there are no errors (warnings are allowed).
    pub fn is_valid(&self) -> bool {
        self.failures.iter().all(|f| f.is_warning)
    }

    pub fn errors(&self) -> impl Iterator<Item = &ValidationFailure> {
        self.failures.iter().filter(|f| !f.is_warning)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &ValidationFailure> {
        self.failures.iter().filter(|f| f.is_warning)
    }

    pub fn push(&mut self, failure: ValidationFailure) {
        self.failures.push(failure);
    }

    pub fn extend(&mut self, other: ValidationResult) {
        self.failures.extend(other.failures);
    }
}

/// Upstream `string.IsValidUrl()`: an absolute, well-formed URL without
/// surrounding spaces.
pub fn is_valid_url(value: &str) -> bool {
    if value.trim().is_empty() || value.starts_with(' ') || value.ends_with(' ') {
        return false;
    }
    // `Uri.IsWellFormedOriginalString` rejects characters that must be
    // escaped.
    if value.chars().any(|c| {
        c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}')
    }) {
        return false;
    }
    match url::Url::parse(value) {
        Ok(url) => !url.cannot_be_a_base(),
        Err(_) => false,
    }
}

/// Upstream `ValidRootUrl()`: not empty, a valid URL starting with http(s).
pub fn validate_root_url(property: &str, value: &str, result: &mut ValidationResult) {
    if value.trim().is_empty() {
        result.push(ValidationFailure::error(
            property,
            format!("'{property}' must not be empty."),
        ));
    }
    if !(is_valid_url(value)
        && value
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("http")))
    {
        result.push(ValidationFailure::error(
            property,
            "must be valid URL that starts with http(s)://",
        ));
    }
}

/// Deserialises `null` as the type's default (upstream settings may store
/// `null` for strings).
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Seeding goals for torrent indexers (upstream `SeedCriteriaSettings`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeedCriteriaSettings {
    pub seed_ratio: Option<f64>,
    /// Minutes.
    pub seed_time: Option<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub season_pack_seed_goal: i32,
    pub season_pack_seed_ratio: Option<f64>,
    /// Minutes.
    pub season_pack_seed_time: Option<i32>,
}

impl SeedCriteriaSettings {
    /// Upstream `SeedCriteriaSettingsValidator` with no tracker minimums:
    /// only warnings.
    pub fn validate(&self) -> ValidationResult {
        const MSG: &str = "Should be greater than zero";
        let mut result = ValidationResult::default();
        if self.seed_ratio.is_some_and(|r| r <= 0.0) {
            result.push(ValidationFailure::warning("SeedCriteria.SeedRatio", MSG));
        }
        if self.seed_time.is_some_and(|t| t <= 0) {
            result.push(ValidationFailure::warning("SeedCriteria.SeedTime", MSG));
        }
        if self.season_pack_seed_ratio.is_some_and(|r| r <= 0.0) {
            result.push(ValidationFailure::warning(
                "SeedCriteria.SeasonPackSeedRatio",
                MSG,
            ));
        }
        if self.season_pack_seed_time.is_some_and(|t| t <= 0) {
            result.push(ValidationFailure::warning(
                "SeedCriteria.SeasonPackSeedTime",
                MSG,
            ));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_urls() {
        assert!(is_valid_url("http://fake.com/"));
        assert!(is_valid_url(
            "https://iptorrents.com/t.rss?u=USERID;tp=APIKEY;3;80;93;37;download"
        ));
        assert!(!is_valid_url(" http://x"));
        assert!(!is_valid_url("not a url"));
        assert!(!is_valid_url(""));

        let mut r = ValidationResult::default();
        validate_root_url("BaseUrl", "ftp://x.org", &mut r);
        assert!(!r.is_valid());
        let mut r = ValidationResult::default();
        validate_root_url("BaseUrl", "HTTPS://x.org/rss", &mut r);
        assert!(r.is_valid());
    }

    #[test]
    fn seed_criteria_warnings_only() {
        let s = SeedCriteriaSettings {
            seed_ratio: Some(0.0),
            seed_time: Some(-1),
            ..Default::default()
        };
        let r = s.validate();
        assert!(r.is_valid());
        assert_eq!(r.warnings().count(), 2);
    }

    #[test]
    fn deserializes_upstream_json() {
        let s: SeedCriteriaSettings =
            serde_json::from_str(r#"{"seedRatio":1.5,"seedTime":null,"seasonPackSeedGoal":null}"#)
                .unwrap();
        assert_eq!(s.seed_ratio, Some(1.5));
        assert_eq!(s.season_pack_seed_goal, 0);
    }
}
