//! Ported from upstream `NzbDrone.Core.Test/ParserTests/IsoLanguagesFixture.cs`,
//! plus checks of `IsoLanguages.Get` / `FindByName` and media-info codes.

use sonarr_parser::language::iso;
use sonarr_parser::language::language_from_iso_code;
use sonarr_parser::Language;

fn assert_finds(codes: &[&str], expected: Language) {
    for code in codes {
        let result = iso::find(code).map(|l| l.language);
        assert_eq!(result, Some(expected), "{code:?}");
    }
}

#[test]
fn should_return_iso_language_for_english() {
    assert_finds(&["en", "eng", "en-US", "en-GB"], Language::ENGLISH);
}

#[test]
fn unknown_or_invalid_code_should_return_null() {
    for code in ["enus", "enusa", "wo", "fr-CA"] {
        assert_eq!(iso::find(code), None, "{code:?}");
    }
}

#[test]
fn should_return_portuguese() {
    assert_finds(&["pt", "por", "pt-PT"], Language::PORTUGUESE);
}

#[test]
fn should_not_return_portuguese() {
    assert_eq!(iso::find("de-AU"), None);
}

#[test]
fn should_lookup_cze_via_alternate_iso_code_mapping() {
    assert_finds(&["cze"], Language::CZECH);
}

#[test]
fn should_return_urdu() {
    assert_finds(&["ur", "urd", "ur-PK"], Language::URDU);
}

#[test]
fn should_return_romansh() {
    assert_finds(&["rm", "roh", "rm-CH"], Language::ROMANSH);
}

#[test]
fn should_return_georgian() {
    assert_finds(&["ka", "geo", "kat", "ka-GE"], Language::GEORGIAN);
}

#[test]
fn should_return_irish() {
    assert_finds(&["ga", "gle", "ga-IE"], Language::IRISH);
}

#[test]
fn should_find_iso_language_regardless_of_culture() {
    assert_finds(&["IT", "ITA"], Language::ITALIAN);
    assert_finds(&["ID"], Language::INDONESIAN);
}

#[test]
fn regional_variants_and_bibliographic_codes() {
    assert_finds(&["pt-BR", "pt-br"], Language::PORTUGUESE_BRAZIL);
    assert_finds(&["es-MX"], Language::SPANISH_LATINO);
    assert_finds(&["es", "spa", "es-ES"], Language::SPANISH);
    assert_finds(&["ger", "deu", "gsw", "de-DE"], Language::GERMAN);
    assert_finds(&["fre", "fra"], Language::FRENCH);
    assert_finds(&["chi", "zho", "yue", "zhtw", "zh-CN"], Language::CHINESE);
    assert_finds(&["dut", "nld", "nl"], Language::DUTCH);
    assert_finds(&["nb", "nob", "no"], Language::NORWEGIAN);
    assert_finds(&["rum", "ron"], Language::ROMANIAN);
    assert_eq!(iso::find(""), None);
    assert_eq!(iso::find("und"), None);
    assert_eq!(language_from_iso_code("jpn"), Some(Language::JAPANESE));
    assert_eq!(language_from_iso_code("zxx"), None);
}

#[test]
fn get_returns_first_entry_for_language() {
    let english = iso::get(Language::ENGLISH).map(|l| l.three_letter_code);
    assert_eq!(english, Some("eng"));
    let brazil = iso::get(Language::PORTUGUESE_BRAZIL).map(|l| (l.two_letter_code, l.country_code));
    assert_eq!(brazil, Some(("pt", Some("br"))));
    assert_eq!(
        iso::get(Language::NORWEGIAN).map(|l| l.two_letter_code),
        Some("no")
    );
    assert_eq!(iso::get(Language::UNKNOWN), None);
    assert_eq!(iso::get(Language::ORIGINAL), None);

    // Every real language has an ISO entry.
    for language in Language::all() {
        if *language != Language::UNKNOWN && *language != Language::ORIGINAL {
            assert!(iso::get(*language).is_some(), "{language}");
        }
    }
}

#[test]
fn find_by_name_is_case_insensitive() {
    let german = iso::find_by_name("german").map(|l| l.language);
    assert_eq!(german, Some(Language::GERMAN));
    let brazil = iso::find_by_name("PORTUGUESE (BRAZIL)").map(|l| l.language);
    assert_eq!(brazil, Some(Language::PORTUGUESE_BRAZIL));
    assert_eq!(iso::find_by_name("Klingon"), None);
}
