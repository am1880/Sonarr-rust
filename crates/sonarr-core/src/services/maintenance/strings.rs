//! English UI strings (upstream `Localization/Core/en.json`) and
//! `LocalizationService.GetLocalizedString(key, tokens)`.
//!
//! The file is the one the API serves at `/api/v3/localization`; it is
//! read from the API crate's assets so the two never drift apart.

use std::collections::BTreeMap;
use std::sync::OnceLock;

const ENGLISH_STRINGS_JSON: &str =
    include_str!("../../../../sonarr-api/assets/localization/en.json");

fn strings() -> &'static BTreeMap<String, String> {
    static STRINGS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    STRINGS.get_or_init(|| serde_json::from_str(ENGLISH_STRINGS_JSON).unwrap_or_default())
}

/// `LocalizationService.GetLanguageIdentifier()` for the `UILanguage`
/// setting (a language id): the ISO 639-1 code, with the upper-case
/// country for regional variants (`en`, `de`, `pt-BR`, `zh-CN`); English
/// for ids without a code.
pub fn ui_language_identifier(ui_language: i32) -> String {
    use sonarr_parser::language::iso;
    use sonarr_parser::Language;
    let iso = Language::find_by_id(ui_language)
        .and_then(iso::get)
        .or_else(|| iso::get(Language::ENGLISH));
    match iso {
        Some(l) => match l.country_code {
            Some(country) => format!("{}-{}", l.two_letter_code, country.to_uppercase()),
            None => l.two_letter_code.to_string(),
        },
        None => "en".to_string(),
    }
}

/// `GetLocalizedString(key, tokens)`: the English phrase with `{token}`
/// placeholders replaced (case-insensitive names, `appName` = `Sonarr`).
/// Unknown placeholders stay as they are, unknown keys come back as the
/// key itself, both as upstream.
pub fn localized(key: &str, tokens: &[(&str, String)]) -> String {
    let phrase = match strings().get(key) {
        Some(p) => p.as_str(),
        None => return key.to_string(),
    };
    replace_tokens(phrase, tokens)
}

fn replace_tokens(input: &str, tokens: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let name_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len > 0 && after.as_bytes().get(name_len) == Some(&b'}') {
            let name = &after[..name_len];
            let value = tokens
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
                .or_else(|| name.eq_ignore_ascii_case("appName").then_some("Sonarr"));
            match value {
                Some(v) => out.push_str(v),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_language_identifiers() {
        assert_eq!(ui_language_identifier(1), "en");
        assert_eq!(ui_language_identifier(4), "de-DE");
        assert_eq!(ui_language_identifier(33), "pt-BR");
        assert_eq!(ui_language_identifier(10), "zh-CN");
        assert_eq!(ui_language_identifier(-2), "en", "Original has no code");
        assert_eq!(ui_language_identifier(9999), "en");
    }

    #[test]
    fn tokens_are_replaced() {
        assert_eq!(
            localized(
                "IndexerRssNoIndexersEnabledHealthCheckMessage",
                &[("unused", String::new())]
            ),
            "No indexers available with RSS sync enabled, Sonarr will not grab new releases automatically"
        );
        assert_eq!(replace_tokens("{a} {b} {", &[("A", "x".into())]), "x {b} {");
        assert_eq!(localized("NoSuchKey", &[]), "NoSuchKey");
    }

    /// The bundled UI is upstream's stable v4 frontend; it looks up keys that
    /// the develop-branch `en.json` no longer has. Found by diffing
    /// `/api/v3/localization` against a real Sonarr 4.0.20: without these the
    /// UI showed raw keys (age column, airing line, delete dialogs, ...).
    #[test]
    fn keys_used_by_the_v4_ui_are_present() {
        for key in [
            "FormatAgeDay",
            "FormatAgeHours",
            "FormatShortTimeSpanMinutes",
            "FormatTimeSpanDays",
            "AirsTbaOn",
            "AirsDateAtTimeOn",
            "Clone",
            "DeleteRootFolder",
            "DeleteRootFolderMessageText",
            "DeleteSpecification",
            "AddNotificationError",
            "CancelProcessing",
            "MegabytesPerMinute",
            "Min",
            "Max",
        ] {
            assert!(strings().contains_key(key), "missing UI string {key}");
        }
    }
}
