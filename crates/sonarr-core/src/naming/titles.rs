//! Series-title transformations behind the `{Series ...}` tokens: upstream
//! `FileNameBuilder.CleanTitle`, `TitleThe`, `TitleYear`, ... and the
//! `RemoveDiacritics` string extension they use.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::char::{decompose_canonical, is_combining_mark};

// Static patterns below are verified by the naming tests.

/// Upstream `TitlePrefixRegex`.
static TITLE_PREFIX_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(The|An|A) (.*?)((?: *\([^)]+\))*)$").expect("valid title prefix regex")
});

/// Upstream `YearRegex`.
static YEAR_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\d{4}\)$").expect("valid year regex"));

/// Characters upstream's `ScenifyRemoveChars` removes when surrounded by
/// whitespace.
const SURROUNDED_REMOVE_CHARS: &[char] = &[
    ',', '<', '>', '/', '\\', ';', ':', '\'', '"', '|', '`', '’', '~', '!', '?', '@', '%', '*',
    '-', '_', '=',
];

/// Characters upstream's `ScenifyRemoveChars` removes before a contraction
/// suffix, whitespace or the end of the title.
const CONTRACTION_REMOVE_CHARS: &[char] = &['\'', '`', '’', ':', '?', ','];

/// Brackets upstream's `ScenifyRemoveChars` always removes.
const BRACKET_CHARS: &[char] = &['(', ')', '[', ']', '{', '}'];

/// Letters that have no canonical decomposition but that upstream's
/// diacritics removal (Diacritical.Net) maps to plain Latin letters.
const SPECIAL_LETTERS: &[(char, &str)] = &[
    ('Æ', "AE"),
    ('æ', "ae"),
    ('Ø', "O"),
    ('ø', "o"),
    ('Œ', "OE"),
    ('œ', "oe"),
    ('ß', "ss"),
    ('Đ', "D"),
    ('đ', "d"),
    ('Ð', "D"),
    ('ð', "d"),
    ('Ł', "L"),
    ('ł', "l"),
    ('Þ', "TH"),
    ('þ', "th"),
    ('Ħ', "H"),
    ('ħ', "h"),
    ('ı', "i"),
    ('Ŀ', "L"),
    ('ŀ', "l"),
    ('Ŧ', "T"),
    ('ŧ', "t"),
];

/// Upstream `StringExtensions.RemoveDiacritics`: replaces accented Latin
/// letters with their base letter. Characters whose canonical
/// decomposition contains no combining mark (e.g. Hangul syllables) are
/// kept as they are.
pub fn remove_diacritics(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if let Some((_, rep)) = SPECIAL_LETTERS.iter().find(|(s, _)| *s == c) {
            out.push_str(rep);
            continue;
        }

        let mut decomposed = Vec::new();
        decompose_canonical(c, |d| decomposed.push(d));
        if decomposed.iter().any(|d| is_combining_mark(*d)) {
            out.extend(decomposed.into_iter().filter(|d| !is_combining_mark(*d)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Upstream `ScenifyRemoveChars` replacement, evaluated against the
/// original string as .NET does (each alternative matches one character;
/// lookarounds see the unmodified input).
fn scenify_remove_chars(title: &str) -> String {
    let chars: Vec<char> = title.chars().collect();
    let mut out = String::with_capacity(title.len());

    for (i, &c) in chars.iter().enumerate() {
        let prev_ws = i > 0 && chars[i - 1].is_whitespace();
        let next = chars.get(i + 1).copied();
        let next_ws = next.is_some_and(char::is_whitespace);

        let surrounded = prev_ws && next_ws && SURROUNDED_REMOVE_CHARS.contains(&c);
        let contraction = CONTRACTION_REMOVE_CHARS.contains(&c) && {
            let rest = &chars[i + 1..];
            next.is_none() || next_ws || followed_by_contraction_suffix(rest)
        };
        let bracket = BRACKET_CHARS.contains(&c);

        if !(surrounded || contraction || bracket) {
            out.push(c);
        }
    }

    out
}

/// `(?:s|m|t|ve|ll|d|re)\s`, case-insensitively, at the start of `rest`.
fn followed_by_contraction_suffix(rest: &[char]) -> bool {
    const SUFFIXES: &[&str] = &["s", "m", "t", "ve", "ll", "d", "re"];
    SUFFIXES.iter().any(|suffix| {
        let n = suffix.chars().count();
        rest.len() > n
            && rest[..n]
                .iter()
                .zip(suffix.chars())
                .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            && rest[n].is_whitespace()
    })
}

/// Upstream `CleanTitle`. Diacritics are kept: v4 does not remove them
/// (`CleanTitleFixture`: "Beyoncé X10" stays "Beyoncé X10"); only the
/// develop branch does.
pub fn clean_title(title: &str) -> String {
    let title = title.replace('&', "and").replace('/', " ");
    scenify_remove_chars(&title)
}

/// Upstream `TitleThe`: moves a leading article to the end
/// (`"The Mist"` → `"Mist, The"`), keeping trailing parentheticals last.
pub fn title_the(title: &str) -> String {
    TITLE_PREFIX_REGEX
        .replace(title, "${2}, ${1}${3}")
        .into_owned()
}

/// Upstream `CleanTitleThe`.
pub fn clean_title_the(title: &str) -> String {
    if let Some(caps) = TITLE_PREFIX_REGEX.captures(title) {
        let article = caps.get(1).map_or("", |m| m.as_str());
        let rest = caps.get(2).map_or("", |m| m.as_str());
        let suffix = caps.get(3).map_or("", |m| m.as_str());
        return format!(
            "{}, {}{}",
            clean_title(rest).trim(),
            article,
            clean_title(suffix)
        );
    }

    clean_title(title)
}

/// Upstream `TitleYear`: appends ` (year)` unless the year is 0 or the
/// title already ends with a year.
pub fn title_year(title: &str, year: i32) -> String {
    if year == 0 || YEAR_REGEX.is_match(title) {
        return title.to_string();
    }
    format!("{title} ({year})")
}

/// Upstream `CleanTitleTheYear`.
pub fn clean_title_the_year(title: &str, year: i32) -> String {
    if year == 0 {
        return clean_title_the(title);
    }

    if let Some(m) = YEAR_REGEX.find(title) {
        let before = &title[..m.start()];
        let digits = &m.as_str()[1..5];
        return format!("{} {}", clean_title_the(before.trim()), digits);
    }

    format!("{} {}", clean_title_the(title), year)
}

/// Upstream `TitleWithoutYear`.
pub fn title_without_year(title: &str) -> String {
    YEAR_REGEX.replace(title, "").into_owned()
}

/// Upstream `TitleFirstCharacter`: the first (or second) alphanumeric
/// character, upper-cased and without diacritics, else `"_"`.
pub fn title_first_character(title: &str) -> String {
    let mut chars = title.chars();
    for c in [chars.next(), chars.next()].into_iter().flatten() {
        if c.is_alphanumeric() {
            let upper: String = c.to_uppercase().collect();
            return remove_diacritics(&upper)
                .chars()
                .next()
                .map(String::from)
                .unwrap_or_default();
        }
    }
    "_".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diacritics() {
        assert_eq!(remove_diacritics("Beyoncé à Ütopya"), "Beyonce a Utopya");
        assert_eq!(remove_diacritics("좀비버스"), "좀비버스");
        assert_eq!(remove_diacritics("Æon"), "AEon");
    }

    #[test]
    fn first_character() {
        assert_eq!(title_first_character("¡Mucha"), "M");
        assert_eq!(title_first_character("Æon"), "A");
        assert_eq!(title_first_character("??"), "_");
        assert_eq!(title_first_character("?"), "_");
        assert_eq!(title_first_character(""), "_");
    }
}
