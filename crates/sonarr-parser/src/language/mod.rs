//! Languages: shared [`Language`] type (in `types.rs`, ported from upstream
//! `NzbDrone.Core/Languages/Language.cs`) and language parsing from release
//! names (to be ported from `NzbDrone.Core/Parser/LanguageParser.cs`).
//!
//! Owner: the language-parser module. Do not change the ids or names of the
//! public constants; they are persisted in the database.

mod types;

pub use types::Language;

/// Parses the audio languages of a release title (upstream
/// `LanguageParser.ParseLanguages`).
///
/// Placeholder: always returns `[Language::UNKNOWN]` until implemented.
pub fn parse_languages(title: &str) -> Vec<Language> {
    let _ = title;
    vec![Language::UNKNOWN]
}

/// Parses the language(s) of a subtitle file name (upstream
/// `LanguageParser.ParseSubtitleLanguages`).
///
/// Placeholder: always returns an empty list until implemented.
pub fn parse_subtitle_languages(file_name: &str) -> Vec<Language> {
    let _ = file_name;
    Vec::new()
}
