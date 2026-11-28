//! Upstream FluentValidation rules used by notification settings
//! (`NzbDrone.Core/Validation`), lenient settings deserialisation and the
//! [`ValidationFailure`] type returned by tests.

use std::net::IpAddr;

use serde::{Deserialize, Deserializer, Serialize};

use crate::NotifyError;

/// One validation failure (upstream FluentValidation `ValidationFailure` /
/// `NzbDroneValidationFailure`): the settings field it concerns (upstream
/// `PropertyName`, PascalCase; empty for a failure of the whole
/// connection) and the message.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValidationFailure {
    pub property_name: String,
    pub error_message: String,
    /// Upstream `IsWarning`: shown but does not block saving.
    pub is_warning: bool,
}

impl ValidationFailure {
    pub fn new(property_name: impl Into<String>, error_message: impl Into<String>) -> Self {
        Self {
            property_name: property_name.into(),
            error_message: error_message.into(),
            is_warning: false,
        }
    }

    /// A failure not tied to one field (upstream `string.Empty`).
    pub fn general(error_message: impl Into<String>) -> Self {
        Self::new("", error_message)
    }

    pub fn warning(property_name: impl Into<String>, error_message: impl Into<String>) -> Self {
        Self {
            is_warning: true,
            ..Self::new(property_name, error_message)
        }
    }
}

impl std::fmt::Display for ValidationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.property_name.is_empty() {
            f.write_str(&self.error_message)
        } else {
            write!(f, "{}: {}", self.property_name, self.error_message)
        }
    }
}

/// Deserialises `null` as the type's default (upstream stores nullable
/// strings / lists in settings JSON).
pub(crate) fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Whether `s` is null-or-whitespace in upstream terms.
pub(crate) fn is_blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// Whether an optional string is set and not blank.
pub(crate) fn not_blank(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|v| !is_blank(v))
}

/// Upstream `ValidHost`: a host name or IP address, without scheme.
pub(crate) fn is_valid_host(host: &str) -> bool {
    if is_blank(host) {
        return false;
    }
    if host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return true;
    }
    let address = host.trim_start_matches('[').trim_end_matches(']');
    match address.parse::<IpAddr>() {
        Ok(_) => address == host || address.contains(':'),
        Err(_) => false,
    }
}

/// Upstream `IsValidUrl`: an absolute, well-formed URL without surrounding
/// spaces.
pub(crate) fn is_valid_url(url: &str) -> bool {
    if is_blank(url) || url.starts_with(' ') || url.ends_with(' ') {
        return false;
    }
    url::Url::parse(url).is_ok()
}

/// `IsValidUrl()` as used by the webhook-style notifiers: an absolute
/// http(s) URL. Fails with upstream `UrlValidator`'s message,
/// `Invalid Url: '<url>'` (as a real Sonarr 4.0.20 answers).
pub(crate) fn validate_url(url: &str, field: &str) -> Result<(), NotifyError> {
    match url::Url::parse(url) {
        Ok(u) if u.scheme() == "http" || u.scheme() == "https" => Ok(()),
        _ => Err(NotifyError::Validation(vec![ValidationFailure::new(
            field,
            format!("Invalid Url: '{url}'"),
        )])),
    }
}

/// Upstream `ValidUrlBase`: must not be a full URL.
pub(crate) fn is_valid_url_base(url_base: &str) -> bool {
    let lower = url_base.to_ascii_lowercase();
    let rest = lower.strip_prefix('/').unwrap_or(&lower);
    let after_scheme = rest
        .strip_prefix("http://")
        .or_else(|| rest.strip_prefix("https://"));
    match after_scheme {
        Some(host) => !host
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'),
        None => true,
    }
}

/// FluentValidation's display name of a PascalCase property
/// (`"ApiKey"` -> `"Api Key"`).
pub(crate) fn display_name(property: &str) -> String {
    let mut out = String::new();
    for (i, c) in property.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Collects upstream-style validation failures.
#[derive(Debug, Default)]
pub(crate) struct Validation {
    failures: Vec<ValidationFailure>,
}

impl Validation {
    pub(crate) fn check(&mut self, ok: bool, field: &str, message: &str) {
        if !ok {
            self.failures.push(ValidationFailure::new(field, message));
        }
    }

    /// FluentValidation `NotEmpty()` with its default message
    /// (`'Api Key' must not be empty.`).
    pub(crate) fn not_empty(&mut self, value: &str, property: &str) {
        if is_blank(value) {
            self.failures.push(ValidationFailure::new(
                property,
                format!("'{}' must not be empty.", display_name(property)),
            ));
        }
    }

    /// A rule with `.AsWarning()`.
    pub(crate) fn warn(&mut self, ok: bool, field: &str, message: &str) {
        if !ok {
            self.failures
                .push(ValidationFailure::warning(field, message));
        }
    }

    pub(crate) fn finish(self) -> Result<(), NotifyError> {
        if self.failures.is_empty() {
            Ok(())
        } else {
            Err(NotifyError::Validation(self.failures))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert!(is_valid_host("localhost"));
        assert!(is_valid_host("192.168.1.2"));
        assert!(is_valid_host("::1"));
        assert!(is_valid_host("[::1]"));
        assert!(!is_valid_host("http://localhost"));
        assert!(!is_valid_host(""));
    }

    #[test]
    fn url_bases() {
        assert!(is_valid_url_base(""));
        assert!(is_valid_url_base("/jsonrpc"));
        assert!(!is_valid_url_base("http://host"));
        assert!(!is_valid_url_base("/https://host"));
    }

    #[test]
    fn validation_collects_failures() {
        let mut v = Validation::default();
        v.check(true, "Host", "ok");
        v.check(false, "ApiKey", "must not be empty");
        let Err(NotifyError::Validation(failures)) = v.finish() else {
            panic!("expected validation failure");
        };
        assert_eq!(
            failures,
            vec![ValidationFailure::new("ApiKey", "must not be empty")]
        );
        assert_eq!(failures[0].to_string(), "ApiKey: must not be empty");
    }
}
