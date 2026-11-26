//! Ported from upstream `NzbDrone.Core.Test/Languages/LanguageFixture.cs`.

use sonarr_parser::Language;

const CASES: [(i32, Language); 53] = [
    (1, Language::ENGLISH),
    (2, Language::FRENCH),
    (3, Language::SPANISH),
    (4, Language::GERMAN),
    (5, Language::ITALIAN),
    (6, Language::DANISH),
    (7, Language::DUTCH),
    (8, Language::JAPANESE),
    (9, Language::ICELANDIC),
    (10, Language::CHINESE),
    (11, Language::RUSSIAN),
    (12, Language::POLISH),
    (13, Language::VIETNAMESE),
    (14, Language::SWEDISH),
    (15, Language::NORWEGIAN),
    (16, Language::FINNISH),
    (17, Language::TURKISH),
    (18, Language::PORTUGUESE),
    (19, Language::FLEMISH),
    (20, Language::GREEK),
    (21, Language::KOREAN),
    (22, Language::HUNGARIAN),
    (23, Language::HEBREW),
    (24, Language::LITHUANIAN),
    (25, Language::CZECH),
    (26, Language::ARABIC),
    (27, Language::HINDI),
    (28, Language::BULGARIAN),
    (29, Language::MALAYALAM),
    (30, Language::UKRAINIAN),
    (31, Language::SLOVAK),
    (32, Language::THAI),
    (33, Language::PORTUGUESE_BRAZIL),
    (34, Language::SPANISH_LATINO),
    (35, Language::ROMANIAN),
    (36, Language::LATVIAN),
    (37, Language::PERSIAN),
    (38, Language::CATALAN),
    (39, Language::CROATIAN),
    (40, Language::SERBIAN),
    (41, Language::BOSNIAN),
    (42, Language::ESTONIAN),
    (43, Language::TAMIL),
    (44, Language::INDONESIAN),
    (45, Language::MACEDONIAN),
    (46, Language::SLOVENIAN),
    (47, Language::AZERBAIJANI),
    (48, Language::UZBEK),
    (49, Language::MALAY),
    (50, Language::URDU),
    (51, Language::ROMANSH),
    (52, Language::GEORGIAN),
    (53, Language::IRISH),
];

#[test]
fn should_be_able_to_convert_int_to_language_types() {
    for (id, expected) in CASES {
        assert_eq!(Language::find_by_id(id), Some(expected), "{id}");
        assert_eq!(
            Language::find_by_id(id).map(|l| l.name),
            Some(expected.name)
        );
    }
}

#[test]
fn should_be_able_to_convert_language_types_to_int() {
    for (expected, language) in CASES {
        assert_eq!(language.id, expected, "{language}");
    }
}
