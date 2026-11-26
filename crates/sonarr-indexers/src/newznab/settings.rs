//! Newznab settings and validation (upstream `NewznabSettings.cs`).
//!
//! The serde representation is upstream's stored provider settings JSON
//! (`Indexers.Settings` column), so field names and casing must not change.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};

/// A validation failure (upstream FluentValidation `ValidationFailure`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationFailure {
    /// Upstream property name (PascalCase, e.g. `"ApiKey"`), empty for
    /// failures that are not tied to one field.
    pub property_name: String,
    pub error_message: String,
    pub is_warning: bool,
}

impl ValidationFailure {
    pub fn error(property_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property_name: property_name.into(),
            error_message: message.into(),
            is_warning: false,
        }
    }

    pub fn warning(property_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            property_name: property_name.into(),
            error_message: message.into(),
            is_warning: true,
        }
    }
}

/// Whether a list of failures contains no errors (warnings are allowed).
pub fn is_valid(failures: &[ValidationFailure]) -> bool {
    failures.iter().all(|f| f.is_warning)
}

/// Upstream `FailDownloads`.
pub mod fail_downloads {
    pub const EXECUTABLES: i32 = 0;
    pub const POTENTIALLY_DANGEROUS: i32 = 1;
    pub const USER_DEFINED_EXTENSIONS: i32 = 2;
}

pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Settings of a Newznab indexer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewznabSettings {
    #[serde(deserialize_with = "null_as_default")]
    pub base_url: String,
    #[serde(deserialize_with = "null_as_default")]
    pub api_path: String,
    #[serde(deserialize_with = "null_as_default")]
    pub api_key: String,
    #[serde(deserialize_with = "null_as_default")]
    pub categories: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub anime_categories: Vec<i32>,
    pub anime_standard_format_search: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub additional_parameters: String,
    #[serde(deserialize_with = "null_as_default")]
    pub multi_languages: Vec<i32>,
    #[serde(deserialize_with = "null_as_default")]
    pub fail_downloads: Vec<i32>,
}

impl Default for NewznabSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_path: "/api".to_string(),
            api_key: String::new(),
            categories: vec![5030, 5040],
            anime_categories: Vec::new(),
            anime_standard_format_search: false,
            additional_parameters: String::new(),
            multi_languages: Vec::new(),
            fail_downloads: Vec::new(),
        }
    }
}

const API_KEY_ALLOW_LIST: &[&str] = &[
    "nzbs.org",
    "nzb.life",
    "dognzb.cr",
    "nzbplanet.net",
    "nzbid.org",
    "nzbndx.com",
    "nzbindex.in",
];

static ADDITIONAL_PARAMETERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(&.+?=.+?)+").unwrap_or_else(|_| unreachable!("static regex is valid"))
});

static URL_BASE_ROOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^/?https?://[-_a-z0-9.]")
        .unwrap_or_else(|_| unreachable!("static regex is valid"))
});

impl NewznabSettings {
    /// Settings for `base_url` with upstream defaults otherwise.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            ..Self::default()
        }
    }

    /// Upstream `NewznabSettingsValidator`.
    pub fn validate(&self) -> Vec<ValidationFailure> {
        self.validate_with_allow_list(API_KEY_ALLOW_LIST)
    }

    pub(crate) fn validate_with_allow_list(&self, allow_list: &[&str]) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();

        if self.categories.is_empty() && self.anime_categories.is_empty() {
            failures.push(ValidationFailure::error(
                "",
                "Either 'Categories' or 'Anime Categories' must be provided",
            ));
        }

        failures.extend(validate_root_url("BaseUrl", &self.base_url));

        if URL_BASE_ROOT.is_match(&self.api_path) {
            failures.push(ValidationFailure::error(
                "ApiPath",
                "Must be a valid URL path (ie: '/api')",
            ));
        }

        let lower = self.base_url.to_lowercase();
        let should_have_api_key = allow_list.iter().any(|c| lower.contains(c));
        if should_have_api_key && self.api_key.trim().is_empty() {
            failures.push(ValidationFailure::error(
                "ApiKey",
                "'Api Key' must not be empty.",
            ));
        }

        if !self.additional_parameters.trim().is_empty()
            && !ADDITIONAL_PARAMETERS.is_match(&self.additional_parameters)
        {
            failures.push(ValidationFailure::error(
                "AdditionalParameters",
                "'Additional Parameters' is not in the correct format.",
            ));
        }

        failures
    }
}

/// Upstream `ValidRootUrl`: not empty, a valid absolute URL starting with
/// `http`.
pub(crate) fn validate_root_url(property: &str, value: &str) -> Vec<ValidationFailure> {
    let mut failures = Vec::new();
    if value.trim().is_empty() {
        failures.push(ValidationFailure::error(
            property,
            "'Base Url' must not be empty.",
        ));
    }
    if !is_valid_url(value) || !value.to_lowercase().starts_with("http") {
        failures.push(ValidationFailure::error(
            property,
            "must be valid URL that starts with http(s)://",
        ));
    }
    failures
}

/// Upstream `IsValidUrl` (absolute, well formed, no surrounding spaces).
fn is_valid_url(value: &str) -> bool {
    if value.trim().is_empty() || value.starts_with(' ') || value.ends_with(' ') {
        return false;
    }
    if value.contains(' ') || value.contains("///") {
        return false;
    }
    url::Url::parse(value).is_ok_and(|u| u.has_host())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_upstream_json() {
        let json = r#"{
            "baseUrl": "https://api.nzbgeek.info",
            "apiPath": "/api",
            "apiKey": "key",
            "categories": [5030, 5040],
            "animeCategories": [],
            "animeStandardFormatSearch": false,
            "additionalParameters": null,
            "multiLanguages": [],
            "failDownloads": [0, 1]
        }"#;
        let s: NewznabSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.base_url, "https://api.nzbgeek.info");
        assert_eq!(s.additional_parameters, "");
        assert_eq!(s.fail_downloads, vec![0, 1]);

        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["animeStandardFormatSearch"], false);
        assert_eq!(back["apiKey"], "key");
    }

    #[test]
    fn validates_additional_parameters() {
        let mut s = NewznabSettings::new("http://indexer.local");
        s.additional_parameters = "&foo=bar".into();
        assert!(is_valid(&s.validate()));
        s.additional_parameters = "foo".into();
        assert!(!is_valid(&s.validate()));
    }

    #[test]
    fn validates_api_path() {
        let mut s = NewznabSettings::new("http://indexer.local");
        s.api_path = "http://indexer.local/api".into();
        assert!(!is_valid(&s.validate()));
    }

    #[test]
    fn requires_some_categories() {
        let mut s = NewznabSettings::new("http://indexer.local");
        s.categories.clear();
        assert!(!is_valid(&s.validate()));
        s.anime_categories = vec![5070];
        assert!(is_valid(&s.validate()));
    }
}
