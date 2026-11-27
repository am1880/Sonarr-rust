//! Shared pieces of the import list settings: field definitions (upstream
//! `[FieldDefinition]` attributes, labels resolved from upstream's English
//! localization), FluentValidation-style rules and serde helpers.

use chrono::{DateTime, Datelike, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer, Serializer};
use serde_json::Value;

use crate::services::providers::{FieldSelectOption, ProviderFailure, ProviderField};

/// A field with upstream's `FieldDefinition` defaults (textbox, normal
/// privacy, visible).
pub(crate) fn field(order: i32, name: &str, label: &str) -> ProviderField {
    ProviderField {
        order,
        name: name.to_string(),
        label: Some(label.to_string()),
        unit: None,
        help_text: None,
        help_text_warning: None,
        help_link: None,
        value: Value::Null,
        field_type: "textbox".to_string(),
        advanced: false,
        select_options: None,
        select_options_provider_action: None,
        section: None,
        hidden: None,
        privacy: "normal".to_string(),
        placeholder: None,
        is_float: false,
    }
}

/// Builder methods on [`ProviderField`].
pub(crate) trait FieldExt {
    fn help(self, text: &str) -> Self;
    fn kind(self, field_type: &str) -> Self;
    fn hidden(self) -> Self;
    fn secret(self) -> Self;
    fn advanced(self) -> Self;
    fn provider_action(self, action: &str) -> Self;
    /// Select options from an enum with `[FieldOption]` labels: order 0,
    /// hint `(value)`.
    fn labelled_options(self, options: &[(i32, &str)]) -> Self;
    /// Select options from an enum without `[FieldOption]`: the member
    /// name, ordered by value.
    fn plain_options(self, options: &[(i32, &str)]) -> Self;
}

impl FieldExt for ProviderField {
    fn help(mut self, text: &str) -> Self {
        self.help_text = Some(text.to_string());
        self
    }

    fn kind(mut self, field_type: &str) -> Self {
        self.field_type = field_type.to_string();
        self
    }

    fn hidden(mut self) -> Self {
        self.hidden = Some("hidden".to_string());
        self
    }

    fn secret(mut self) -> Self {
        self.privacy = "apiKey".to_string();
        self
    }

    fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    fn provider_action(mut self, action: &str) -> Self {
        self.field_type = "select".to_string();
        self.select_options_provider_action = Some(action.to_string());
        self
    }

    fn labelled_options(mut self, options: &[(i32, &str)]) -> Self {
        self.field_type = "select".to_string();
        self.select_options = Some(
            options
                .iter()
                .map(|(value, name)| FieldSelectOption {
                    value: *value,
                    name: (*name).to_string(),
                    order: 0,
                    hint: Some(format!("({value})")),
                })
                .collect(),
        );
        self
    }

    fn plain_options(mut self, options: &[(i32, &str)]) -> Self {
        self.field_type = "select".to_string();
        self.select_options = Some(
            options
                .iter()
                .map(|(value, name)| FieldSelectOption {
                    value: *value,
                    name: (*name).to_string(),
                    order: *value,
                    hint: None,
                })
                .collect(),
        );
        self
    }
}

/// The hidden OAuth token fields every OAuth list shares
/// (`ImportListsSettings*` labels, order 0).
pub(crate) fn oauth_token_fields(with_auth_user: bool) -> Vec<ProviderField> {
    let mut fields = vec![
        field(0, "accessToken", "Access Token").hidden().secret(),
        field(0, "refreshToken", "Refresh Token").hidden().secret(),
        field(0, "expires", "Expires").hidden(),
    ];
    if with_auth_user {
        fields.push(field(0, "authUser", "Auth User").hidden());
    }
    fields
}

// ---------------------------------------------------------------------------
// Validation (FluentValidation messages as upstream shows them)
// ---------------------------------------------------------------------------

/// FluentValidation's display name of a PascalCase property.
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

pub(crate) fn is_blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// Collects failures.
#[derive(Debug, Default)]
pub(crate) struct Rules(pub Vec<ProviderFailure>);

impl Rules {
    pub fn fail(&mut self, property: &str, message: impl Into<String>) {
        self.0.push(ProviderFailure::error(property, message));
    }

    /// `NotEmpty()`.
    pub fn not_empty(&mut self, property: &str, value: &str) {
        if is_blank(value) {
            self.fail(
                property,
                format!("'{}' must not be empty.", display_name(property)),
            );
        }
    }

    /// `NotEmpty().OverridePropertyName(..).WithMessage(..)`.
    pub fn require(&mut self, ok: bool, property: &str, message: &str) {
        if !ok {
            self.fail(property, message);
        }
    }

    /// Upstream `ValidRootUrl()`: not empty, and an absolute http(s) URL.
    pub fn valid_root_url(&mut self, property: &str, value: &str) {
        self.not_empty(property, value);
        if !(is_valid_url(value) && value.to_ascii_lowercase().starts_with("http")) {
            self.fail(property, "must be valid URL that starts with http(s)://");
        }
    }

    pub fn finish(self) -> Vec<ProviderFailure> {
        self.0
    }
}

/// Upstream `IsValidUrl`: an absolute URI without surrounding spaces.
pub(crate) fn is_valid_url(value: &str) -> bool {
    if is_blank(value) || value.starts_with(' ') || value.ends_with(' ') {
        return false;
    }
    match reqwest::Url::parse(value) {
        Ok(url) => !url.cannot_be_a_base() || url.scheme() == "mailto",
        Err(_) => false,
    }
}

/// Upstream `Validate().Filter(properties).ThrowOnError()`.
pub(crate) fn filtered(failures: &[ProviderFailure], properties: &[&str]) -> Vec<ProviderFailure> {
    failures
        .iter()
        .filter(|f| properties.iter().any(|p| f.property_name == *p))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// serde helpers
// ---------------------------------------------------------------------------

/// Reads `null` as the type's default.
pub(crate) fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A lenient integer: numbers, numeric strings, `null` (0).
pub(crate) fn lenient_i32<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(0),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        Value::Bool(b) => i32::from(b),
        _ => 0,
    })
}

/// A list of integers that may arrive as `null`, numbers or strings.
pub(crate) fn lenient_i32_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i32>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| match v {
                Value::Number(n) => n.as_i64().and_then(|i| i32::try_from(i).ok()),
                Value::String(s) => s.trim().parse().ok(),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// A list of strings that may arrive as `null`.
pub(crate) fn string_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect(),
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    })
}

/// A C# `DateTime` setting; `DateTime.MinValue` and unreadable values read
/// as `None`.
pub(crate) fn de_datetime<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    let Some(raw) = Option::<String>::deserialize(d).ok().flatten() else {
        return Ok(None);
    };
    Ok(parse_datetime(&raw))
}

pub(crate) fn parse_datetime(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|n| n.and_utc())
        })
        .filter(|dt| dt.year() > 1)
}

/// Writes a `DateTime` as upstream's JSON does (`0001-01-01T00:00:00Z` for
/// "not set").
pub(crate) fn ser_datetime<S: Serializer>(
    value: &Option<DateTime<Utc>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(dt) => s.serialize_str(&dotnet_utc(*dt)),
        None => s.serialize_str("0001-01-01T00:00:00Z"),
    }
}

/// A UTC `DateTime` as .NET writes it (seven fractional digits).
pub(crate) fn dotnet_utc(dt: DateTime<Utc>) -> String {
    use chrono::Timelike;
    format!(
        "{}.{:07}Z",
        dt.format("%Y-%m-%dT%H:%M:%S"),
        dt.nanosecond() % 1_000_000_000 / 100
    )
}

/// Upstream `ToUrlSlug`: lower-case, accents removed, whitespace to `-`,
/// anything but `[a-z0-9-_]` dropped, `-`/`_` trimmed and runs collapsed.
pub(crate) fn url_slug(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let kept: String = value
        .to_lowercase()
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_')
        .collect();
    let trimmed = kept.trim_matches(['-', '_']);
    let mut out = String::new();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '-' || c == '_' {
            let mut j = i;
            while j + 1 < chars.len() && (chars[j + 1] == '-' || chars[j + 1] == '_') {
                j += 1;
            }
            out.push(chars[j]);
            i = j + 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_slug_matches_upstream() {
        assert_eq!(url_slug("My List!"), "my-list");
        assert_eq!(url_slug("Café  Shows -- 2024"), "cafe-shows-2024");
    }

    #[test]
    fn root_url_rules() {
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", "");
        let f = r.finish();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].error_message, "'Base Url' must not be empty.");
        let mut r = Rules::default();
        r.valid_root_url("BaseUrl", "http://localhost:8989");
        assert!(r.finish().is_empty());
    }

    #[test]
    fn datetimes_round_trip() {
        assert_eq!(parse_datetime("0001-01-01T00:00:00Z"), None);
        let dt = parse_datetime("2024-05-01T10:00:00Z").unwrap();
        assert_eq!(dt.year(), 2024);
    }
}
