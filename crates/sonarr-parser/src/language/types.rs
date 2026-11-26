//! The [`Language`] type, ported from upstream `NzbDrone.Core/Languages/Language.cs`.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A language (`Language.cs`).
///
/// Equality and hashing use the id only. Serialised as its integer id
/// (upstream `LanguageIntConverter`), which is how it is stored in the
/// database's embedded JSON documents.
#[derive(Debug, Clone, Copy)]
pub struct Language {
    pub id: i32,
    pub name: &'static str,
}

impl Language {
    const fn new(id: i32, name: &'static str) -> Self {
        Self { id, name }
    }

    pub const UNKNOWN: Language = Language::new(0, "Unknown");
    pub const ENGLISH: Language = Language::new(1, "English");
    pub const FRENCH: Language = Language::new(2, "French");
    pub const SPANISH: Language = Language::new(3, "Spanish");
    pub const GERMAN: Language = Language::new(4, "German");
    pub const ITALIAN: Language = Language::new(5, "Italian");
    pub const DANISH: Language = Language::new(6, "Danish");
    pub const DUTCH: Language = Language::new(7, "Dutch");
    pub const JAPANESE: Language = Language::new(8, "Japanese");
    pub const ICELANDIC: Language = Language::new(9, "Icelandic");
    pub const CHINESE: Language = Language::new(10, "Chinese");
    pub const RUSSIAN: Language = Language::new(11, "Russian");
    pub const POLISH: Language = Language::new(12, "Polish");
    pub const VIETNAMESE: Language = Language::new(13, "Vietnamese");
    pub const SWEDISH: Language = Language::new(14, "Swedish");
    pub const NORWEGIAN: Language = Language::new(15, "Norwegian");
    pub const FINNISH: Language = Language::new(16, "Finnish");
    pub const TURKISH: Language = Language::new(17, "Turkish");
    pub const PORTUGUESE: Language = Language::new(18, "Portuguese");
    pub const FLEMISH: Language = Language::new(19, "Flemish");
    pub const GREEK: Language = Language::new(20, "Greek");
    pub const KOREAN: Language = Language::new(21, "Korean");
    pub const HUNGARIAN: Language = Language::new(22, "Hungarian");
    pub const HEBREW: Language = Language::new(23, "Hebrew");
    pub const LITHUANIAN: Language = Language::new(24, "Lithuanian");
    pub const CZECH: Language = Language::new(25, "Czech");
    pub const ARABIC: Language = Language::new(26, "Arabic");
    pub const HINDI: Language = Language::new(27, "Hindi");
    pub const BULGARIAN: Language = Language::new(28, "Bulgarian");
    pub const MALAYALAM: Language = Language::new(29, "Malayalam");
    pub const UKRAINIAN: Language = Language::new(30, "Ukrainian");
    pub const SLOVAK: Language = Language::new(31, "Slovak");
    pub const THAI: Language = Language::new(32, "Thai");
    pub const PORTUGUESE_BRAZIL: Language = Language::new(33, "Portuguese (Brazil)");
    pub const SPANISH_LATINO: Language = Language::new(34, "Spanish (Latino)");
    pub const ROMANIAN: Language = Language::new(35, "Romanian");
    pub const LATVIAN: Language = Language::new(36, "Latvian");
    pub const PERSIAN: Language = Language::new(37, "Persian");
    pub const CATALAN: Language = Language::new(38, "Catalan");
    pub const CROATIAN: Language = Language::new(39, "Croatian");
    pub const SERBIAN: Language = Language::new(40, "Serbian");
    pub const BOSNIAN: Language = Language::new(41, "Bosnian");
    pub const ESTONIAN: Language = Language::new(42, "Estonian");
    pub const TAMIL: Language = Language::new(43, "Tamil");
    pub const INDONESIAN: Language = Language::new(44, "Indonesian");
    pub const MACEDONIAN: Language = Language::new(45, "Macedonian");
    pub const SLOVENIAN: Language = Language::new(46, "Slovenian");
    pub const AZERBAIJANI: Language = Language::new(47, "Azerbaijani");
    pub const UZBEK: Language = Language::new(48, "Uzbek");
    pub const MALAY: Language = Language::new(49, "Malay");
    pub const URDU: Language = Language::new(50, "Urdu");
    pub const ROMANSH: Language = Language::new(51, "Romansh");
    pub const GEORGIAN: Language = Language::new(52, "Georgian");
    pub const IRISH: Language = Language::new(53, "Irish");
    pub const ORIGINAL: Language = Language::new(-2, "Original");

    /// All languages, in upstream's `Language.All` order.
    pub const ALL: [Language; 55] = [
        Language::UNKNOWN,
        Language::ENGLISH,
        Language::FRENCH,
        Language::SPANISH,
        Language::GERMAN,
        Language::ITALIAN,
        Language::DANISH,
        Language::DUTCH,
        Language::JAPANESE,
        Language::ICELANDIC,
        Language::CHINESE,
        Language::RUSSIAN,
        Language::POLISH,
        Language::VIETNAMESE,
        Language::SWEDISH,
        Language::NORWEGIAN,
        Language::FINNISH,
        Language::TURKISH,
        Language::PORTUGUESE,
        Language::FLEMISH,
        Language::GREEK,
        Language::KOREAN,
        Language::HUNGARIAN,
        Language::HEBREW,
        Language::LITHUANIAN,
        Language::CZECH,
        Language::ARABIC,
        Language::HINDI,
        Language::BULGARIAN,
        Language::MALAYALAM,
        Language::UKRAINIAN,
        Language::SLOVAK,
        Language::THAI,
        Language::PORTUGUESE_BRAZIL,
        Language::SPANISH_LATINO,
        Language::ROMANIAN,
        Language::LATVIAN,
        Language::PERSIAN,
        Language::CATALAN,
        Language::CROATIAN,
        Language::SERBIAN,
        Language::BOSNIAN,
        Language::ESTONIAN,
        Language::TAMIL,
        Language::INDONESIAN,
        Language::MACEDONIAN,
        Language::SLOVENIAN,
        Language::AZERBAIJANI,
        Language::UZBEK,
        Language::MALAY,
        Language::URDU,
        Language::ROMANSH,
        Language::GEORGIAN,
        Language::IRISH,
        Language::ORIGINAL,
    ];

    /// All languages, in upstream's `Language.All` order.
    pub fn all() -> &'static [Language] {
        &Self::ALL
    }

    /// Looks up a language by id (`Language.FindById`). Returns `None` for
    /// an unknown id (upstream throws).
    pub fn find_by_id(id: i32) -> Option<Language> {
        Self::ALL.iter().copied().find(|l| l.id == id)
    }

    /// Looks up a language by name, case-insensitively (upstream's explicit
    /// string conversion).
    pub fn find_by_name(name: &str) -> Option<Language> {
        Self::ALL
            .iter()
            .copied()
            .find(|l| l.name.eq_ignore_ascii_case(name))
    }
}

impl Default for Language {
    fn default() -> Self {
        Language::UNKNOWN
    }
}

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Language {}

impl std::hash::Hash for Language {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.id)
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = i32::deserialize(deserializer)?;
        Language::find_by_id(id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown language id {id}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_by_id_and_name() {
        for l in Language::all() {
            assert_eq!(Language::find_by_id(l.id), Some(*l));
        }
        assert_eq!(Language::find_by_id(-2), Some(Language::ORIGINAL));
        assert_eq!(
            Language::find_by_id(33).map(|l| l.name),
            Some("Portuguese (Brazil)")
        );
        assert_eq!(Language::find_by_id(999), None);
        assert_eq!(Language::find_by_name("english"), Some(Language::ENGLISH));
        assert_eq!(Language::ALL.len(), 55);
    }

    #[test]
    fn serialises_as_id() {
        let json = serde_json::to_string(&vec![Language::ENGLISH, Language::GERMAN]).unwrap();
        assert_eq!(json, "[1,4]");
        let back: Vec<Language> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, vec![Language::ENGLISH, Language::GERMAN]);
    }
}
