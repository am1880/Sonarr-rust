//! Settings validation: FluentValidation's `ValidationFailure` /
//! `ValidationResult` and the URL rules of upstream
//! `NzbDrone.Core/Validation`.

use std::ops::Deref;

use serde::{Deserialize, Serialize};

/// A validation failure (upstream `ValidationFailure` /
/// `NzbDroneValidationFailure`). Warnings are reported but do not make the
/// settings invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationFailure {
    /// Upstream property path in PascalCase (`"BaseUrl"`,
    /// `"SeedCriteria.SeedRatio"`), `""` for object-level rules.
    pub property_name: String,
    pub error_message: String,
    pub is_warning: bool,
    /// Upstream `DetailedDescription`, when the rule has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detailed_description: Option<String>,
}

impl ValidationFailure {
    pub fn error(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property_name: property.into(),
            error_message: message.into(),
            is_warning: false,
            detailed_description: None,
        }
    }

    pub fn warning(property: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            is_warning: true,
            ..Self::error(property, message)
        }
    }

    pub fn with_detailed_description(mut self, description: impl Into<String>) -> Self {
        self.detailed_description = Some(description.into());
        self
    }

    /// FluentValidation's `NotEmpty()` failure: `'Api Key' must not be
    /// empty.`
    pub fn not_empty(property: &str) -> Self {
        Self::error(
            property,
            format!("'{}' must not be empty.", display_name(property)),
        )
    }
}

/// FluentValidation's display name of a property: the last path segment
/// split on case changes (`"SeedCriteria.SeedRatio"` -> `"Seed Ratio"`).
pub fn display_name(property: &str) -> String {
    let last = property.rsplit('.').next().unwrap_or(property);
    let mut out = String::with_capacity(last.len() + 4);
    let chars: Vec<char> = last.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() {
            let prev_lower = chars[i - 1].is_lowercase();
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev_lower || (next_lower && chars[i - 1].is_uppercase()) {
                out.push(' ');
            }
        }
        out.push(*c);
    }
    out
}

/// The outcome of validating settings (upstream `ValidationResult` /
/// `NzbDroneValidationResult`): a list of failures that is valid when it
/// holds no errors. Derefs to the failure slice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ValidationResult {
    failures: Vec<ValidationFailure>,
}

impl ValidationResult {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when there are no errors (warnings are allowed).
    pub fn is_valid(&self) -> bool {
        is_valid(&self.failures)
    }

    /// True when there is at least one error.
    pub fn has_errors(&self) -> bool {
        !self.is_valid()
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

    /// Adds `failure` when it is `Some` (upstream `AddIfNotNull`).
    pub fn push_opt(&mut self, failure: Option<ValidationFailure>) {
        self.failures.extend(failure);
    }

    pub fn extend(&mut self, failures: impl IntoIterator<Item = ValidationFailure>) {
        self.failures.extend(failures);
    }

    /// The failures of a nested settings object, with their property names
    /// prefixed by `prefix.` (FluentValidation `SetValidator`).
    pub fn extend_nested(&mut self, prefix: &str, nested: ValidationResult) {
        self.failures
            .extend(nested.failures.into_iter().map(|mut f| {
                f.property_name = if f.property_name.is_empty() {
                    prefix.to_string()
                } else {
                    format!("{prefix}.{}", f.property_name)
                };
                f
            }));
    }

    pub fn into_vec(self) -> Vec<ValidationFailure> {
        self.failures
    }
}

impl Deref for ValidationResult {
    type Target = [ValidationFailure];

    fn deref(&self) -> &Self::Target {
        &self.failures
    }
}

impl AsRef<[ValidationFailure]> for ValidationResult {
    fn as_ref(&self) -> &[ValidationFailure] {
        &self.failures
    }
}

impl From<Vec<ValidationFailure>> for ValidationResult {
    fn from(failures: Vec<ValidationFailure>) -> Self {
        Self { failures }
    }
}

impl FromIterator<ValidationFailure> for ValidationResult {
    fn from_iter<T: IntoIterator<Item = ValidationFailure>>(iter: T) -> Self {
        Self {
            failures: iter.into_iter().collect(),
        }
    }
}

impl IntoIterator for ValidationResult {
    type Item = ValidationFailure;
    type IntoIter = std::vec::IntoIter<ValidationFailure>;

    fn into_iter(self) -> Self::IntoIter {
        self.failures.into_iter()
    }
}

impl<'a> IntoIterator for &'a ValidationResult {
    type Item = &'a ValidationFailure;
    type IntoIter = std::slice::Iter<'a, ValidationFailure>;

    fn into_iter(self) -> Self::IntoIter {
        self.failures.iter()
    }
}

/// Whether `failures` contain no errors (warnings are allowed).
pub fn is_valid(failures: impl AsRef<[ValidationFailure]>) -> bool {
    failures.as_ref().iter().all(|f| f.is_warning)
}

/// Upstream `string.IsValidUrl()`: an absolute, well-formed URL without
/// surrounding spaces.
pub fn is_valid_url(value: &str) -> bool {
    if value.trim().is_empty() || value.starts_with(' ') || value.ends_with(' ') {
        return false;
    }
    // `Uri.IsWellFormedOriginalString` rejects characters that must be
    // escaped.
    if value.contains("///")
        || value.chars().any(|c| {
            c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}')
        })
    {
        return false;
    }
    match url::Url::parse(value) {
        Ok(url) => !url.cannot_be_a_base() && url.has_host(),
        Err(_) => false,
    }
}

/// Upstream `ValidRootUrl()`: not empty, and a valid URL starting with
/// `http(s)://`.
pub fn validate_root_url(property: &str, value: &str, result: &mut ValidationResult) {
    if value.trim().is_empty() {
        result.push(ValidationFailure::not_empty(property));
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

/// FluentValidation's `NotEmpty()` on a string.
pub fn validate_not_empty(property: &str, value: &str, result: &mut ValidationResult) {
    if value.trim().is_empty() {
        result.push(ValidationFailure::not_empty(property));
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
        let mut r = ValidationResult::default();
        validate_root_url("BaseUrl", "", &mut r);
        assert_eq!(r[0].error_message, "'Base Url' must not be empty.");
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name("ApiKey"), "Api Key");
        assert_eq!(display_name("SeedCriteria.SeedRatio"), "Seed Ratio");
        assert_eq!(display_name("BaseUrl"), "Base Url");
        assert_eq!(display_name("Username"), "Username");
    }

    #[test]
    fn results_and_nesting() {
        let mut r = ValidationResult::new();
        r.push(ValidationFailure::warning("x", "w"));
        assert!(r.is_valid());
        let nested: ValidationResult = vec![ValidationFailure::error("SeedRatio", "e")].into();
        r.extend_nested("SeedCriteria", nested);
        assert!(r.has_errors());
        assert_eq!(
            r.errors().next().map(|f| f.property_name.as_str()),
            Some("SeedCriteria.SeedRatio")
        );
        assert_eq!(r.warnings().count(), 1);
        assert!(!is_valid(&r));
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json[0]["propertyName"], "x");
        assert_eq!(json[0]["isWarning"], true);
    }
}
