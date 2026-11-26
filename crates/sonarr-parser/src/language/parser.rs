//! Language parsing from release titles and subtitle file names, ported from
//! upstream `NzbDrone.Core/Parser/LanguageParser.cs`.
//!
//! Upstream's .NET regexes use lookaround (handled with `fancy-regex`) and
//! capture collections (repeated captures of one group), which neither regex
//! crate exposes; for those the repeated part is captured as one span and
//! split afterwards, which yields the same captures because the repeated
//! items cannot contain the separators they are split on.

use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use super::{iso, Language};
use crate::model::SubtitleTitleInfo;

/// `LanguagesOnlyRegex`: one named group per language.
const LANGUAGES_ONLY: &str = concat!(
    r"(?P<english>\b(?:ing|eng)\b)",
    r"|(?P<italian>\b(?:ita|italian)\b)",
    r"|(?P<german>(?:swiss)?german\b|videomann|ger[. ]dub|\bger\b)",
    r"|(?P<flemish>flemish)",
    r"|(?P<greek>greek)",
    r"|(?P<french>(?:_|\b)(?:FR|VF|VF2|VFF|VFI|VFQ|TRUEFRENCH|FRENCH|FRE|FRA)(?:_|\b))",
    r"|(?P<russian>\b(?:rus|ru)\b)",
    r"|(?P<hungarian>\b(?:HUNDUB|HUN)\b)",
    r"|(?P<hebrew>\bHebDub\b)",
    r"|(?P<polish>\b(?:PL\W?DUB|DUB\W?PL|LEK\W?PL|PL\W?LEK)\b)",
    r"|(?P<chinese>\[(?:CH[ST]|BIG5|GB)\]|简|繁|字幕|国语音轨[.+])",
    r"|(?P<bulgarian>\bbgaudio\b)",
    r"|(?P<spanish>\b(?:español|castellano|esp|spa(?!\(Latino\)))\b)",
    r"|(?P<ukrainian>\b(?:\dx?)?(?:ukr))",
    r"|(?P<thai>\b(?:THAI)\b)",
    r"|(?P<romanian>\b(?:RoDubbed|ROMANIAN)\b)",
    r"|(?P<catalan>[-,. ]cat[. ](?:DD|subs)|\b(?:catalan|catalán)\b)",
    r"|(?P<latvian>\b(?:lat|lav|lv)\b)",
    r"|(?P<turkish>\b(?:tur)\b)",
    r"|(?P<urdu>\burdu\b)",
    r"|(?P<romansh>\b(?:romansh|rumantsch|romansch)\b)",
    r"|(?P<georgian>\b(?:geo|ka|kat|georgian)\b)",
    r"|(?P<irish>\b(?:irish|gaeilge)\b)",
    r"|(?P<japanese>\(JA\)|JAP|JPN)",
    r"|(?P<portuguese>[_. ]por[_. ])",
    r"|(?P<original>\b(?:orig|original)\b)",
);

/// Group name to language for [`LANGUAGE_REGEX`], in upstream's check order.
const LANGUAGE_GROUPS: [(&str, Language); 26] = [
    ("english", Language::ENGLISH),
    ("italian", Language::ITALIAN),
    ("german", Language::GERMAN),
    ("flemish", Language::FLEMISH),
    ("greek", Language::GREEK),
    ("french", Language::FRENCH),
    ("russian", Language::RUSSIAN),
    ("hungarian", Language::HUNGARIAN),
    ("hebrew", Language::HEBREW),
    ("polish", Language::POLISH),
    ("chinese", Language::CHINESE),
    ("bulgarian", Language::BULGARIAN),
    ("ukrainian", Language::UKRAINIAN),
    ("spanish", Language::SPANISH),
    ("thai", Language::THAI),
    ("romanian", Language::ROMANIAN),
    ("catalan", Language::CATALAN),
    ("latvian", Language::LATVIAN),
    ("turkish", Language::TURKISH),
    ("urdu", Language::URDU),
    ("romansh", Language::ROMANSH),
    ("georgian", Language::GEORGIAN),
    ("irish", Language::IRISH),
    ("japanese", Language::JAPANESE),
    ("portuguese", Language::PORTUGUESE),
    ("original", Language::ORIGINAL),
];

/// Group name to language for [`CASE_SENSITIVE_LANGUAGE_REGEX`].
const CASE_SENSITIVE_GROUPS: [(&str, Language); 6] = [
    ("lithuanian", Language::LITHUANIAN),
    ("czech", Language::CZECH),
    ("polish", Language::POLISH),
    ("bulgarian", Language::BULGARIAN),
    ("slovak", Language::SLOVAK),
    ("german", Language::GERMAN),
];

/// Plain substring checks on the lower-cased title, in upstream's order.
/// English is checked separately, after the regex languages.
const LANGUAGE_WORDS: [(&[&str], Language); 29] = [
    (&["spanish"], Language::SPANISH),
    (&["danish"], Language::DANISH),
    (&["dutch"], Language::DUTCH),
    (&["japanese"], Language::JAPANESE),
    (&["icelandic"], Language::ICELANDIC),
    (&["mandarin", "cantonese", "chinese"], Language::CHINESE),
    (&["korean"], Language::KOREAN),
    (&["russian"], Language::RUSSIAN),
    (&["polish"], Language::POLISH),
    (&["vietnamese"], Language::VIETNAMESE),
    (&["swedish"], Language::SWEDISH),
    (&["norwegian"], Language::NORWEGIAN),
    (&["finnish"], Language::FINNISH),
    (&["turkish"], Language::TURKISH),
    (&["portuguese"], Language::PORTUGUESE),
    (&["hungarian"], Language::HUNGARIAN),
    (&["hebrew"], Language::HEBREW),
    (&["arabic"], Language::ARABIC),
    (&["hindi"], Language::HINDI),
    (&["malayalam"], Language::MALAYALAM),
    (&["ukrainian"], Language::UKRAINIAN),
    (&["bulgarian"], Language::BULGARIAN),
    (&["slovak"], Language::SLOVAK),
    (&["brazilian", "dublado"], Language::PORTUGUESE_BRAZIL),
    (&["latino"], Language::SPANISH_LATINO),
    (&["latvian"], Language::LATVIAN),
    (&["azerbaijani", "azerbaijan"], Language::AZERBAIJANI),
    (&["uzbek", "uzbekistan"], Language::UZBEK),
    (&["english"], Language::ENGLISH),
];

/// `CleanSeriesTitleRegex`: drops everything before the season/episode
/// token so words in the series title are not taken as languages.
static CLEAN_SERIES_TITLE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Static pattern, covered by tests: cannot fail at runtime.
    Regex::new(r"(?i).*?[_. ](S\d{2}(?:E\d{2,4})*[_. ].*)").expect("valid regex")
});

/// `LanguageRegex`: a language not followed (through other languages) by a
/// `sub`/`subs` tag, so subtitle languages are not taken as audio languages.
static LANGUAGE_REGEX: LazyLock<FancyRegex> = LazyLock::new(|| {
    let unnamed = LANGUAGES_ONLY_GROUP_NAME.replace_all(LANGUAGES_ONLY, "(?:");
    let pattern = format!(r"(?i)(?:{LANGUAGES_ONLY})(?!(?:[-_. ](?:{unnamed}))*[-_. ]subs?)");
    // Static pattern, covered by tests: cannot fail at runtime.
    FancyRegex::new(&pattern).expect("valid regex")
});

static LANGUAGES_ONLY_GROUP_NAME: LazyLock<Regex> = LazyLock::new(|| {
    // Static pattern: cannot fail at runtime.
    Regex::new(r"\(\?P<[a-z]+>").expect("valid regex")
});

/// `CaseSensitiveLanguageRegex`. Upstream's `(?i)` inside the lookarounds
/// only applies to `SUB`, so it is written as `(?i:SUB)`.
static CASE_SENSITIVE_LANGUAGE_REGEX: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(concat!(
        r"(?<!(?i:SUB)[\W|_|^])",
        r"(?:(?P<lithuanian>\bLT\b)|(?P<czech>\bCZ\b)|(?P<polish>\bPL\b)",
        r"|(?P<bulgarian>\bBG\b)|(?P<slovak>\bSK\b)|(?P<german>\bDE\b))",
        r"(?![\W|_|^](?i:SUB))",
    ))
    // Static pattern, covered by tests: cannot fail at runtime.
    .expect("valid regex")
});

/// `GermanDualLanguageRegex`; upstream's variable-length lookbehind
/// `(?<!WEB[-_. ]?)` is split into two fixed-length ones.
static GERMAN_DUAL_LANGUAGE_REGEX: LazyLock<FancyRegex> = LazyLock::new(|| {
    // Static pattern, covered by tests: cannot fail at runtime.
    FancyRegex::new(r"(?i)(?<!WEB[-_. ])(?<!WEB)\bDL\b").expect("valid regex")
});

static GERMAN_MULTI_LANGUAGE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Static pattern, covered by tests: cannot fail at runtime.
    Regex::new(r"(?i)\bML\b").expect("valid regex")
});

const SUBTITLE_TAGS: &str = "forced|foreign|default|cc|psdh|sdh";

/// `SubtitleLanguageRegex`, with each repeated `tags` group captured as one
/// span (`pre` / `post`).
static SUBTITLE_LANGUAGE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = format!(
        r"(?i).+?(?P<pre>(?:[-_. ](?:{SUBTITLE_TAGS}))*)[-_. ](?P<iso_code>[a-z]{{2,3}})(?P<post>(?:[-_. ](?:{SUBTITLE_TAGS}))*)$"
    );
    // Static pattern, covered by tests: cannot fail at runtime.
    Regex::new(&pattern).expect("valid regex")
});

/// `SubtitleLanguageTitleRegex`, with each repeated `.tag` / `.iso_code`
/// part captured as one span (`loop1` / `loop2`).
static SUBTITLE_LANGUAGE_TITLE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    let item = format!(r"\.(?:{SUBTITLE_TAGS}|[a-z]{{2,3}})");
    let pattern =
        format!(r"(?i).+?(?P<loop1>(?:{item})*)[-_. ](?P<title>[^.]*)(?P<loop2>(?:{item})*)$");
    // Static pattern, covered by tests: cannot fail at runtime.
    Regex::new(&pattern).expect("valid regex")
});

/// `SubtitleTitleRegex`. Upstream's lookarounds around `copy` are implied by
/// the anchors, so they are dropped.
static SUBTITLE_TITLE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    // Static pattern, covered by tests: cannot fail at runtime.
    Regex::new(r"^(?:(?P<title>.+) - )?(?P<copy>\d{1,3})$").expect("valid regex")
});

/// Parses the audio languages of a release title or file name
/// (`LanguageParser.ParseLanguages`).
///
/// Returns `[Language::UNKNOWN]` when no language is found. A lone German
/// with a `DL` tag adds `Original`; with an `ML` tag adds `Original` and
/// `English`. The result has no duplicates.
pub fn parse_languages(title: &str) -> Vec<Language> {
    let cleaned = CLEAN_SERIES_TITLE_REGEX.replace_all(title, "$1");
    let title: &str = &cleaned;
    let lower_title = title.to_lowercase();

    let mut languages = Vec::new();

    let (english_word, other_words) = LANGUAGE_WORDS.split_at(LANGUAGE_WORDS.len() - 1);
    for (words, language) in other_words {
        if words.iter().any(|w| lower_title.contains(w)) {
            languages.push(*language);
        }
    }

    languages.extend(regex_languages(title));

    for (words, language) in english_word {
        if words.iter().any(|w| lower_title.contains(w)) {
            languages.push(*language);
        }
    }

    if languages.is_empty() {
        languages.push(Language::UNKNOWN);
    }

    if languages == [Language::GERMAN] {
        if GERMAN_DUAL_LANGUAGE_REGEX.is_match(title).unwrap_or(false) {
            languages.push(Language::ORIGINAL);
        } else if GERMAN_MULTI_LANGUAGE_REGEX.is_match(title) {
            languages.push(Language::ORIGINAL);
            languages.push(Language::ENGLISH);
        }
    }

    let mut distinct: Vec<Language> = Vec::with_capacity(languages.len());
    for language in languages {
        if !distinct.contains(&language) {
            distinct.push(language);
        }
    }
    distinct
}

/// `LanguageParser.RegexLanguage`: the first case-sensitive code, then every
/// case-insensitive language match.
fn regex_languages(title: &str) -> Vec<Language> {
    let mut languages = Vec::new();

    if let Ok(Some(caps)) = CASE_SENSITIVE_LANGUAGE_REGEX.captures(title) {
        for (group, language) in CASE_SENSITIVE_GROUPS {
            if caps.name(group).is_some() {
                languages.push(language);
            }
        }
    }

    for caps in LANGUAGE_REGEX.captures_iter(title) {
        // A backtracking-limit error ends the scan, keeping what was found.
        let Ok(caps) = caps else { break };
        for (group, language) in LANGUAGE_GROUPS {
            if caps.name(group).is_some() {
                languages.push(language);
            }
        }
    }

    languages
}

/// `Path.GetFileNameWithoutExtension` (Unix semantics).
fn file_name_without_extension(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    match file_name.rfind('.') {
        Some(dot) => &file_name[..dot],
        None => file_name,
    }
}

fn is_subtitle_tag(value: &str) -> bool {
    SUBTITLE_TAGS
        .split('|')
        .any(|tag| tag.eq_ignore_ascii_case(value))
}

/// Parses the language of a subtitle file name, e.g. `Show.S01E01.en.srt`
/// (`LanguageParser.ParseSubtitleLanguage`). Returns `Language::UNKNOWN`
/// when none is found.
pub fn parse_subtitle_language(file_name: &str) -> Language {
    let simple_file_name = file_name_without_extension(file_name);

    if let Some(caps) = SUBTITLE_LANGUAGE_REGEX.captures(simple_file_name) {
        let iso_code = caps.name("iso_code").map_or("", |m| m.as_str());
        return iso::language_from_iso_code(&iso_code.to_lowercase()).unwrap_or(Language::UNKNOWN);
    }

    Language::all()
        .iter()
        .copied()
        .find(|language| ends_with_ignore_ascii_case(simple_file_name, language.name))
        .unwrap_or(Language::UNKNOWN)
}

fn ends_with_ignore_ascii_case(value: &str, suffix: &str) -> bool {
    value
        .len()
        .checked_sub(suffix.len())
        .and_then(|start| value.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

/// Parses the subtitle tags (`forced`, `sdh`, `cc`, ...) around the language
/// code of a subtitle file name, lower-cased
/// (`LanguageParser.ParseLanguageTags`).
pub fn parse_language_tags(file_name: &str) -> Vec<String> {
    let simple_file_name = file_name_without_extension(file_name);

    let Some(caps) = SUBTITLE_LANGUAGE_REGEX.captures(simple_file_name) else {
        return Vec::new();
    };

    ["pre", "post"]
        .iter()
        .filter_map(|group| caps.name(group))
        .flat_map(|m| m.as_str().split(['-', '_', '.', ' ']))
        .filter(|tag| !tag.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Subtitle info without a title: tags and language only
/// (`LanguageParser.ParseBasicSubtitle`).
pub fn parse_basic_subtitle(file_name: &str) -> SubtitleTitleInfo {
    SubtitleTitleInfo {
        title_first: false,
        language_tags: parse_language_tags(file_name),
        language: parse_subtitle_language(file_name),
        ..SubtitleTitleInfo::default()
    }
}

/// Parses language, tags, title and copy number from a subtitle file name
/// such as `Show.S01E01.forced.eng.Commentary - 2.srt`
/// (`LanguageParser.ParseSubtitleLanguageInformation`). Falls back to
/// [`parse_basic_subtitle`] unless exactly one language code and a title
/// are found.
pub fn parse_subtitle_language_information(file_name: &str) -> SubtitleTitleInfo {
    let simple_file_name = file_name_without_extension(file_name);

    let Some(caps) = SUBTITLE_LANGUAGE_TITLE_REGEX.captures(simple_file_name) else {
        return parse_basic_subtitle(file_name);
    };

    let items = |group: &str| -> Vec<&str> {
        caps.name(group)
            .map(|m| m.as_str().split('.').skip(1).collect())
            .unwrap_or_default()
    };
    let loop1 = items("loop1");
    let loop2 = items("loop2");

    let (tags1, iso1): (Vec<&str>, Vec<&str>) = loop1.into_iter().partition(|i| is_subtitle_tag(i));
    let (tags2, iso2): (Vec<&str>, Vec<&str>) = loop2.into_iter().partition(|i| is_subtitle_tag(i));

    let iso_codes: Vec<&str> = iso1.into_iter().chain(iso2).collect();
    let (Some(title), [iso_code]) = (caps.name("title"), iso_codes.as_slice()) else {
        return parse_basic_subtitle(file_name);
    };

    let language =
        iso::language_from_iso_code(&iso_code.to_lowercase()).unwrap_or(Language::UNKNOWN);

    let mut info = SubtitleTitleInfo {
        title_first: tags1.is_empty(),
        language_tags: tags1
            .iter()
            .chain(tags2.iter())
            .filter(|tag| !tag.is_empty())
            .map(|tag| tag.to_lowercase())
            .collect(),
        raw_title: Some(title.as_str().to_string()),
        language,
        ..SubtitleTitleInfo::default()
    };

    update_title_and_copy_from_title(&mut info);

    info
}

/// Splits `raw_title` into `title` and `copy`: `"Commentary - 2"` becomes
/// title `Commentary`, copy 2; a bare `"2"` becomes no title, copy 2
/// (`LanguageParser.UpdateTitleAndCopyFromTitle`).
pub fn update_title_and_copy_from_title(info: &mut SubtitleTitleInfo) {
    let Some(raw_title) = info.raw_title.as_deref() else {
        info.title = None;
        info.copy = 0;
        return;
    };

    let parsed = SUBTITLE_TITLE_REGEX.captures(raw_title).and_then(|caps| {
        let copy = caps.name("copy")?.as_str().parse::<i32>().ok()?;
        Some((caps.name("title").map(|m| m.as_str().to_string()), copy))
    });

    match parsed {
        Some((title, copy)) => {
            info.title = title;
            info.copy = copy;
        }
        None => {
            info.title = Some(raw_title.to_string());
            info.copy = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_title_copy_and_order() {
        let info =
            parse_subtitle_language_information("/tv/Show/Show.S01E01.eng.Commentary - 2.srt");
        assert_eq!(info.language, Language::ENGLISH);
        assert_eq!(info.raw_title.as_deref(), Some("Commentary - 2"));
        assert_eq!(info.title.as_deref(), Some("Commentary"));
        assert_eq!(info.copy, 2);
        assert!(info.title_first);

        let info = parse_subtitle_language_information("Show.S01E01.forced.eng.3.srt");
        assert_eq!(info.title, None);
        assert_eq!(info.copy, 3);
        assert_eq!(info.language_tags, vec!["forced"]);
        assert!(!info.title_first);

        // As upstream, the last dotted segment before the codes is the title;
        // callers (AggregateSubtitleInfo) compare it with the video name.
        let info = parse_subtitle_language_information("Show.S01E01.en.forced.srt");
        assert_eq!(info.language, Language::ENGLISH);
        assert_eq!(info.language_tags, vec!["forced"]);
        assert_eq!(info.raw_title.as_deref(), Some("S01E01"));

        // Two language codes: falls back to the basic parse.
        let basic = parse_subtitle_language_information("Show.S01E01.en.de.forced.srt");
        assert_eq!(basic.language, Language::GERMAN);
        assert_eq!(basic.language_tags, vec!["forced"]);
        assert_eq!(basic.raw_title, None);
    }

    #[test]
    fn subtitle_language_by_name_suffix() {
        assert_eq!(
            parse_subtitle_language("Show.S01E01.Portuguese (Brazil).srt"),
            Language::PORTUGUESE_BRAZIL
        );
        // Upstream takes the last 2-3 letter token, so `pt-BR` reads as `br`.
        assert_eq!(
            parse_subtitle_language("Show.S01E01.pt-BR.srt"),
            Language::UNKNOWN
        );
        assert_eq!(
            parse_subtitle_language("Show.S01E01.xx.srt"),
            Language::UNKNOWN
        );
    }

    #[test]
    fn file_name_without_extension_strips_dir_and_extension() {
        assert_eq!(file_name_without_extension("/a.b/c.en.srt"), "c.en");
        assert_eq!(file_name_without_extension("noext"), "noext");
    }
}
