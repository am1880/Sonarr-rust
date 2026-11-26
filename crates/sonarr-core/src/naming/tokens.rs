//! The naming-token engine: upstream `FileNameBuilder.TitleRegex`,
//! `ReplaceTokens` / `ReplaceToken`, `TokenMatch`,
//! `FileNameBuilderTokenEqualityComparer` and the file-name cleanup helpers.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::models::{ColonReplacementFormat, NamingConfig};

/// Upstream `TitleRegex`. The .NET pattern ends the custom format with a
/// negative lookbehind `(?<![- ])`; here that is expressed as "last
/// character not a dash or space", which matches the same strings.
// Static pattern, verified by the naming tests.
pub(crate) static TITLE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<escaped>\{\{|\}\})|\{(?P<prefix>[- ._\[(]*)(?P<token>(?:[a-z0-9]+)(?:(?P<separator>[- ._]+)(?:[a-z0-9]+))?)(?::(?P<customFormat>[ ,a-z0-9+-]*[,a-z0-9+]))?(?P<suffix>[- ._)\]]*)\}",
    )
    .expect("valid title regex")
});

// Static pattern, verified by the naming tests.
static RESERVED_DEVICE_NAMES_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:aux|com[1-9]|con|lpt[1-9]|nul|prn)\.")
        .expect("valid reserved device name regex")
});

/// Upstream `BadCharacters`.
pub const BAD_CHARACTERS: [&str; 8] = ["\\", "/", "<", ">", "?", "*", "|", "\""];
/// Upstream `GoodCharacters` (replacements for [`BAD_CHARACTERS`]).
pub const GOOD_CHARACTERS: [&str; 8] = ["+", "+", "", "", "!", "-", "", ""];

/// One `{...}` token occurrence (upstream `TokenMatch`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenMatch {
    /// The whole matched text, e.g. `{[Quality Title]}`.
    pub value: String,
    pub prefix: String,
    pub separator: String,
    pub suffix: String,
    /// The token name as written, e.g. `Series.Title`.
    pub token: String,
    /// The text after `:`, if any (e.g. `00`, `30`, `EN+DE`).
    pub custom_format: Option<String>,
}

impl TokenMatch {
    /// Upstream `DefaultValue`: the default unless the token has a prefix
    /// or suffix.
    pub fn default_value(&self, default: &str) -> String {
        if self.prefix.is_empty() && self.suffix.is_empty() {
            default.to_string()
        } else {
            String::new()
        }
    }
}

/// Token handler; `None` keeps the token text unchanged.
pub(crate) type Handler<'h> = Box<dyn Fn(&TokenMatch) -> Option<String> + 'h>;

/// Upstream `FileNameBuilderTokenEqualityComparer.SimplifyToken`: drops
/// whitespace, underscores and non-word characters and lower-cases.
pub(crate) fn simplify_token(token: &str) -> String {
    token
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Token handlers keyed by simplified token name.
#[derive(Default)]
pub(crate) struct TokenHandlers<'h> {
    map: HashMap<String, Handler<'h>>,
}

impl<'h> TokenHandlers<'h> {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Registers a handler that may keep the token (`None`).
    pub(crate) fn set_opt(&mut self, token: &str, f: impl Fn(&TokenMatch) -> Option<String> + 'h) {
        self.map.insert(simplify_token(token), Box::new(f));
    }

    /// Registers a handler that always produces a value.
    pub(crate) fn set(&mut self, token: &str, f: impl Fn(&TokenMatch) -> String + 'h) {
        self.set_opt(token, move |m| Some(f(m)));
    }

    fn get(&self, token: &str) -> Option<&Handler<'h>> {
        self.map.get(&simplify_token(token))
    }
}

fn token_match_from(caps: &Captures<'_>) -> TokenMatch {
    let group = |name: &str| caps.name(name).map_or("", |m| m.as_str()).to_string();
    let custom_format = group("customFormat");
    TokenMatch {
        value: caps[0].to_string(),
        prefix: group("prefix"),
        separator: group("separator"),
        suffix: group("suffix"),
        token: group("token"),
        custom_format: if custom_format.trim().is_empty() {
            None
        } else {
            Some(custom_format)
        },
    }
}

/// Every token occurrence in `pattern` (escaped braces excluded).
pub(crate) fn token_matches(pattern: &str) -> Vec<TokenMatch> {
    TITLE_REGEX
        .captures_iter(pattern)
        .filter(|c| c.name("escaped").is_none())
        .map(|c| token_match_from(&c))
        .collect()
}

/// Upstream `ReplaceTokens`.
pub(crate) fn replace_tokens(
    pattern: &str,
    handlers: &TokenHandlers<'_>,
    config: &NamingConfig,
    escape: bool,
) -> String {
    TITLE_REGEX
        .replace_all(pattern, |caps: &Captures<'_>| {
            replace_token(caps, handlers, config, escape)
        })
        .into_owned()
}

/// Upstream `ReplaceToken`.
fn replace_token(
    caps: &Captures<'_>,
    handlers: &TokenHandlers<'_>,
    config: &NamingConfig,
    escape: bool,
) -> String {
    if let Some(escaped) = caps.name("escaped") {
        return if escape {
            escaped.as_str().to_string()
        } else if escaped.as_str() == "{{" {
            "{".to_string()
        } else {
            "}".to_string()
        };
    }

    let token_match = token_match_from(caps);

    let replacement = match handlers.get(&token_match.token) {
        Some(handler) => handler(&token_match),
        None => Some(String::new()),
    };

    let Some(replacement) = replacement else {
        // Preserve the original token when the handler returned nothing.
        return token_match.value;
    };

    let mut replacement = replacement.trim().to_string();

    let letters = || token_match.token.chars().filter(|c| c.is_alphabetic());
    if letters().all(char::is_lowercase) {
        replacement = replacement.to_lowercase();
    } else if letters().all(char::is_uppercase) {
        replacement = replacement.to_uppercase();
    }

    if !token_match.separator.trim().is_empty() {
        replacement = replacement.replace(' ', &token_match.separator);
    }

    replacement = clean_file_name_with(&replacement, config);

    if !replacement.trim().is_empty() {
        replacement = format!(
            "{}{}{}",
            token_match.prefix, replacement, token_match.suffix
        );
    }

    if escape {
        replacement = replacement.replace('{', "{{").replace('}', "}}");
    }

    replacement
}

/// Upstream `CleanFileName(name)`: [`clean_file_name_with`] using the
/// default naming settings (illegal characters replaced, smart colons).
pub fn clean_file_name(name: &str) -> String {
    clean_file_name_with(name, &NamingConfig::default())
}

/// Upstream `CleanFileName(name, namingConfig)`: replaces or removes
/// colons and other characters that are illegal in file names, and trims
/// leading spaces/periods and trailing spaces.
pub fn clean_file_name_with(name: &str, config: &NamingConfig) -> String {
    let mut result = name.to_string();

    if config.replace_illegal_characters {
        if config.colon_replacement_format == ColonReplacementFormat::Smart {
            result = result.replace(": ", " - ").replace(':', "-");
        } else {
            let replacement = match config.colon_replacement_format {
                ColonReplacementFormat::Dash => "-",
                ColonReplacementFormat::SpaceDash => " -",
                ColonReplacementFormat::SpaceDashSpace => " - ",
                ColonReplacementFormat::Custom => config.custom_colon_replacement_format.as_str(),
                ColonReplacementFormat::Delete | ColonReplacementFormat::Smart => "",
            };
            result = result.replace(':', replacement);
        }
    } else {
        result = result.replace(':', "");
    }

    for (bad, good) in BAD_CHARACTERS.iter().zip(GOOD_CHARACTERS) {
        let replacement = if config.replace_illegal_characters {
            good
        } else {
            ""
        };
        result = result.replace(bad, replacement);
    }

    result
        .trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_string()
}

/// Upstream `FileNameCleanupRegex` (`([- ._])(\1)+` → first character):
/// collapses runs of the same separator character.
pub(crate) fn collapse_repeated_separators(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if matches!(c, '-' | ' ' | '.' | '_') && prev == Some(c) {
            continue;
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// Upstream `TrimSeparatorsRegex` (`[- ._]+$`).
pub(crate) fn trim_trailing_separators(name: &str) -> String {
    name.trim_end_matches(['-', ' ', '.', '_']).to_string()
}

/// Upstream `CleanFolderName`.
pub fn clean_folder_name(name: &str) -> String {
    collapse_repeated_separators(name)
        .trim_matches([' ', '.'])
        .to_string()
}

/// Upstream `ReplaceReservedDeviceNames`: `con.x` → `con_x` and similar
/// for Windows' reserved device names.
pub(crate) fn replace_reserved_device_names(input: &str) -> String {
    RESERVED_DEVICE_NAMES_REGEX
        .replace(input, |caps: &Captures<'_>| caps[0].replace('.', "_"))
        .into_owned()
}

/// Upstream `string.GetByteCount()` (UTF-8 bytes).
pub(crate) fn byte_count(s: &str) -> i64 {
    i64::try_from(s.len()).unwrap_or(i64::MAX)
}

/// Upstream `Fluent.Truncate(maxLength)`: the longest prefix whose UTF-8
/// length fits in `max_bytes`.
pub(crate) fn truncate_bytes(s: &str, max_bytes: i64) -> &str {
    if byte_count(s) <= max_bytes {
        return s;
    }
    let mut end = 0usize;
    for (i, c) in s.char_indices() {
        let next = i + c.len_utf8();
        if i64::try_from(next).unwrap_or(i64::MAX) > max_bytes {
            break;
        }
        end = next;
    }
    &s[..end]
}

/// Upstream `int.TryParse(formatter)`; 0 when absent or invalid.
pub(crate) fn max_length_from_formatter(formatter: Option<&str>) -> i64 {
    formatter
        .and_then(|f| f.trim().parse::<i32>().ok())
        .map_or(0, i64::from)
}

/// Upstream `FileNameBuilder.Truncate`: shortens `input` to the custom
/// length (`{Token:30}` from the start, `{Token:-30}` from the end) with an
/// `{ellipsis}` placeholder.
pub(crate) fn truncate(input: &str, formatter: Option<&str>) -> String {
    if input.trim().is_empty() {
        return String::new();
    }

    let max_length = max_length_from_formatter(formatter);
    let utf16_len = i64::try_from(input.encode_utf16().count()).unwrap_or(i64::MAX);

    if max_length == 0 || utf16_len <= max_length.abs() {
        return input.to_string();
    }

    if max_length < 0 {
        let reversed: String = input.chars().rev().collect();
        let kept = truncate_bytes(&reversed, max_length.abs() - 3).trim_end_matches([' ', '.']);
        let restored: String = kept.chars().rev().collect();
        return format!("{{ellipsis}}{restored}");
    }

    format!(
        "{}{{ellipsis}}",
        truncate_bytes(input, max_length - 3).trim_end_matches([' ', '.'])
    )
}

/// Formats an integer like .NET's `int.ToString(format)`, supporting the
/// custom digit placeholders `0` / `#` and the standard `D<n>` format.
pub(crate) fn format_number(value: i32, format: Option<&str>) -> String {
    let Some(format) = format.filter(|f| !f.is_empty()) else {
        return value.to_string();
    };

    let digits = value.unsigned_abs().to_string();
    let sign = if value < 0 { "-" } else { "" };

    let mut chars = format.chars();
    if let Some('D' | 'd') = chars.next() {
        let rest = chars.as_str();
        if rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit()) {
            let width: usize = rest.parse().unwrap_or(0);
            return format!("{sign}{digits:0>width$}");
        }
    }

    let fmt: Vec<char> = format.chars().collect();
    let placeholders: Vec<usize> = fmt
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, '0' | '#'))
        .map(|(i, _)| i)
        .collect();

    let Some(&leftmost) = placeholders.first() else {
        return format!("{sign}{format}");
    };
    let leftmost_zero = fmt.iter().position(|c| *c == '0');

    let digit_chars: Vec<char> = if value == 0 {
        Vec::new()
    } else {
        digits.chars().collect()
    };
    let mut remaining = digit_chars.len();
    let mut out: Vec<String> = Vec::with_capacity(fmt.len());

    for (i, &c) in fmt.iter().enumerate().rev() {
        if matches!(c, '0' | '#') {
            if i == leftmost {
                let s: String = digit_chars[..remaining].iter().collect();
                remaining = 0;
                if s.is_empty() && (c == '0' || leftmost_zero.is_some_and(|z| z <= i)) {
                    out.push("0".to_string());
                } else {
                    out.push(s);
                }
            } else if remaining > 0 {
                remaining -= 1;
                out.push(digit_chars[remaining].to_string());
            } else if leftmost_zero.is_some_and(|z| z <= i) {
                out.push("0".to_string());
            }
        } else {
            out.push(c.to_string());
        }
    }

    out.reverse();
    format!("{sign}{}", out.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_formats() {
        assert_eq!(format_number(1, Some("00")), "01");
        assert_eq!(format_number(15, Some("00")), "15");
        assert_eq!(format_number(123, Some("00")), "123");
        assert_eq!(format_number(6, Some("0000")), "0006");
        assert_eq!(format_number(6, None), "6");
        assert_eq!(format_number(6, Some("0")), "6");
        assert_eq!(format_number(0, Some("0")), "0");
        assert_eq!(format_number(5, Some("D3")), "005");
        assert_eq!(format_number(5, Some("#")), "5");
    }

    #[test]
    fn truncation() {
        assert_eq!(truncate("Partial Title", Some("10")), "Partial{ellipsis}");
        assert_eq!(truncate("Partial Title", Some("-8")), "{ellipsis}Title");
        assert_eq!(truncate("Short", Some("10")), "Short");
        assert_eq!(truncate_bytes("Loré", 4), "Lor");
    }

    #[test]
    fn simplify() {
        assert_eq!(simplify_token("{Series.Title}"), "seriestitle");
        assert_eq!(simplify_token("Air-Date"), "airdate");
    }

    #[test]
    fn collapse() {
        assert_eq!(collapse_repeated_separators("a..b  c.-d"), "a.b c.-d");
    }
}
