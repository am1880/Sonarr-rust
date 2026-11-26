//! Languages: shared [`Language`] type (in `types.rs`, ported from upstream
//! `NzbDrone.Core/Languages/Language.cs`), language parsing from release
//! names and subtitle file names (`parser.rs`, from
//! `NzbDrone.Core/Parser/LanguageParser.cs`), ISO 639 code lookup (`iso`,
//! from `IsoLanguages.cs`) and list ordering (`comparer.rs`, from
//! `LanguagesComparer.cs`).
//!
//! Owner: the language-parser module. Do not change the ids or names of the
//! public constants; they are persisted in the database.

mod comparer;
pub mod iso;
mod parser;
mod types;

pub use comparer::compare_languages;
pub use iso::{language_from_iso_code, IsoLanguage};
pub use parser::{
    parse_basic_subtitle, parse_language_tags, parse_languages, parse_subtitle_language,
    parse_subtitle_language_information, update_title_and_copy_from_title,
};
pub use types::Language;

/// Parses the language of a subtitle file name as a list: one language, or
/// empty when it is unknown. See [`parse_subtitle_language`].
pub fn parse_subtitle_languages(file_name: &str) -> Vec<Language> {
    let language = parse_subtitle_language(file_name);
    if language == Language::UNKNOWN {
        Vec::new()
    } else {
        vec![language]
    }
}
