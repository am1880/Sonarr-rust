//! ISO 639 language codes, ported from upstream
//! `NzbDrone.Core/Parser/IsoLanguages.cs` and `IsoLanguage.cs`.
//!
//! Used to map subtitle file suffixes (`.en.srt`), media-info stream
//! languages (`eng`, `ger`, `pt-BR`, as reported by ffprobe / MediaInfo) and
//! metadata-source language codes to a [`Language`].

use super::Language;

/// An ISO 639 language entry (`IsoLanguage.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsoLanguage {
    /// ISO 639-1 code, e.g. `en`.
    pub two_letter_code: &'static str,
    /// ISO 639-2/T code, e.g. `eng`.
    pub three_letter_code: &'static str,
    /// Lower-case ISO 3166 country code distinguishing regional variants
    /// (`pt-br`, `es-mx`), or `None` (upstream's empty string).
    pub country_code: Option<&'static str>,
    pub language: Language,
}

impl IsoLanguage {
    const fn new(
        two_letter_code: &'static str,
        country_code: &'static str,
        three_letter_code: &'static str,
        language: Language,
    ) -> Self {
        Self {
            two_letter_code,
            three_letter_code,
            country_code: if country_code.is_empty() {
                None
            } else {
                Some(country_code)
            },
            language,
        }
    }
}

/// All ISO languages, in upstream's order (lookups return the first match).
pub const ALL: [IsoLanguage; 54] = [
    IsoLanguage::new("en", "", "eng", Language::ENGLISH),
    IsoLanguage::new("fr", "fr", "fra", Language::FRENCH),
    IsoLanguage::new("es", "", "spa", Language::SPANISH),
    IsoLanguage::new("de", "de", "deu", Language::GERMAN),
    IsoLanguage::new("it", "", "ita", Language::ITALIAN),
    IsoLanguage::new("da", "", "dan", Language::DANISH),
    IsoLanguage::new("nl", "", "nld", Language::DUTCH),
    IsoLanguage::new("ja", "", "jpn", Language::JAPANESE),
    IsoLanguage::new("is", "", "isl", Language::ICELANDIC),
    IsoLanguage::new("zh", "cn", "zho", Language::CHINESE),
    IsoLanguage::new("ru", "", "rus", Language::RUSSIAN),
    IsoLanguage::new("pl", "", "pol", Language::POLISH),
    IsoLanguage::new("vi", "", "vie", Language::VIETNAMESE),
    IsoLanguage::new("sv", "", "swe", Language::SWEDISH),
    IsoLanguage::new("no", "", "nor", Language::NORWEGIAN),
    IsoLanguage::new("nb", "", "nob", Language::NORWEGIAN), // Norwegian Bokmål
    IsoLanguage::new("fi", "", "fin", Language::FINNISH),
    IsoLanguage::new("tr", "", "tur", Language::TURKISH),
    IsoLanguage::new("pt", "pt", "por", Language::PORTUGUESE),
    IsoLanguage::new("nl", "", "nld", Language::FLEMISH),
    IsoLanguage::new("el", "", "ell", Language::GREEK),
    IsoLanguage::new("ko", "", "kor", Language::KOREAN),
    IsoLanguage::new("hu", "", "hun", Language::HUNGARIAN),
    IsoLanguage::new("he", "", "heb", Language::HEBREW),
    IsoLanguage::new("lt", "", "lit", Language::LITHUANIAN),
    IsoLanguage::new("cs", "", "ces", Language::CZECH),
    IsoLanguage::new("ar", "", "ara", Language::ARABIC),
    IsoLanguage::new("hi", "", "hin", Language::HINDI),
    IsoLanguage::new("bg", "", "bul", Language::BULGARIAN),
    IsoLanguage::new("ml", "", "mal", Language::MALAYALAM),
    IsoLanguage::new("uk", "", "ukr", Language::UKRAINIAN),
    IsoLanguage::new("sk", "", "slk", Language::SLOVAK),
    IsoLanguage::new("th", "th", "tha", Language::THAI),
    IsoLanguage::new("pt", "br", "por", Language::PORTUGUESE_BRAZIL),
    IsoLanguage::new("es", "mx", "spa", Language::SPANISH_LATINO),
    IsoLanguage::new("ro", "", "ron", Language::ROMANIAN),
    IsoLanguage::new("lv", "", "lav", Language::LATVIAN),
    IsoLanguage::new("fa", "", "fas", Language::PERSIAN),
    IsoLanguage::new("ca", "", "cat", Language::CATALAN),
    IsoLanguage::new("hr", "", "hrv", Language::CROATIAN),
    IsoLanguage::new("sr", "", "srp", Language::SERBIAN),
    IsoLanguage::new("bs", "", "bos", Language::BOSNIAN),
    IsoLanguage::new("et", "", "est", Language::ESTONIAN),
    IsoLanguage::new("ta", "", "tam", Language::TAMIL),
    IsoLanguage::new("id", "", "ind", Language::INDONESIAN),
    IsoLanguage::new("mk", "", "mkd", Language::MACEDONIAN),
    IsoLanguage::new("sl", "", "slv", Language::SLOVENIAN),
    IsoLanguage::new("az", "", "aze", Language::AZERBAIJANI),
    IsoLanguage::new("uz", "", "uzb", Language::UZBEK),
    IsoLanguage::new("ms", "", "msa", Language::MALAY),
    IsoLanguage::new("ur", "", "urd", Language::URDU),
    IsoLanguage::new("rm", "", "roh", Language::ROMANSH),
    IsoLanguage::new("ka", "", "kat", Language::GEORGIAN),
    IsoLanguage::new("ga", "", "gle", Language::IRISH),
];

/// Codes upstream maps directly (`IsoLanguages.AlternateIsoCodeMappings`).
/// Matched case-sensitively against the full input code, as upstream does.
const ALTERNATE_ISO_CODE_MAPPINGS: [(&str, Language); 6] = [
    ("cze", Language::CZECH),
    ("dut", Language::DUTCH),
    ("mac", Language::MACEDONIAN),
    ("rum", Language::ROMANIAN),
    ("yue", Language::CHINESE),
    ("zhtw", Language::CHINESE),
];

/// ISO 639-2/B (bibliographic) to ISO 639-2/T (terminology) codes
/// (upstream `FileNameBuilder.Iso639BTMap`).
pub const ISO_639_BT_MAP: [(&str, &str); 21] = [
    ("alb", "sqi"),
    ("arm", "hye"),
    ("baq", "eus"),
    ("bur", "mya"),
    ("chi", "zho"),
    ("cze", "ces"),
    ("dut", "nld"),
    ("fre", "fra"),
    ("geo", "kat"),
    ("ger", "deu"),
    ("gre", "ell"),
    ("gsw", "deu"),
    ("ice", "isl"),
    ("mac", "mkd"),
    ("mao", "mri"),
    ("may", "msa"),
    ("per", "fas"),
    ("rum", "ron"),
    ("slo", "slk"),
    ("tib", "bod"),
    ("wel", "cym"),
];

/// Maps an ISO 639-2/B code to its 639-2/T equivalent; other codes are
/// returned unchanged.
pub fn iso_639_b_to_t(code: &str) -> &str {
    ISO_639_BT_MAP
        .iter()
        .find(|(b, _)| *b == code)
        .map_or(code, |(_, t)| t)
}

/// Finds the ISO language for a code (`IsoLanguages.Find`).
///
/// Accepts ISO 639-1 (`en`), ISO 639-1 with a country (`en-US`, `pt-BR`),
/// ISO 639-2/T (`deu`) and 639-2/B (`ger`) codes, case-insensitively.
/// Returns `None` for unknown codes, and for a country variant that does not
/// exist when the base language itself is regional (`fr-CA`).
pub fn find(iso_code: &str) -> Option<&'static IsoLanguage> {
    let mut parts = iso_code.split('-');
    let lang_code = parts.next().unwrap_or_default().to_lowercase();
    let country = parts.next().map(str::to_lowercase);

    match lang_code.chars().count() {
        2 => {
            let mut candidates = ALL.iter().filter(|l| l.two_letter_code == lang_code);

            match country {
                None => candidates.next(),
                Some(country) => {
                    let by_country = ALL.iter().find(|l| {
                        l.two_letter_code == lang_code && l.country_code == Some(country.as_str())
                    });

                    by_country.or_else(|| candidates.find(|l| l.country_code.is_none()))
                }
            }
        }
        len => {
            if let Some((_, language)) = ALTERNATE_ISO_CODE_MAPPINGS
                .iter()
                .find(|(code, _)| *code == iso_code)
            {
                return get(*language);
            }

            if len == 3 {
                let code = iso_639_b_to_t(&lang_code);
                return ALL.iter().find(|l| l.three_letter_code == code);
            }

            None
        }
    }
}

/// Returns the first ISO language entry for `language` (`IsoLanguages.Get`),
/// or `None` for languages without a code (`Unknown`, `Original`).
pub fn get(language: Language) -> Option<&'static IsoLanguage> {
    ALL.iter().find(|l| l.language == language)
}

/// Finds the ISO language whose [`Language`] name matches `name`,
/// case-insensitively (`IsoLanguages.FindByName`).
pub fn find_by_name(name: &str) -> Option<&'static IsoLanguage> {
    ALL.iter()
        .find(|l| l.language.name.to_lowercase() == name.to_lowercase())
}

/// Maps an ISO 639 code, as reported by ffprobe / MediaInfo for a stream
/// or by a metadata source, to a [`Language`]. Shorthand for
/// `find(code).map(|l| l.language)`.
pub fn language_from_iso_code(iso_code: &str) -> Option<Language> {
    find(iso_code).map(|l| l.language)
}
