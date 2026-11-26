//! The one upstream language table (`Languages/Language.cs` ids and names,
//! `Parser/IsoLanguages.cs` ISO 639-2 codes), and lookups on
//! [`LanguageInfo`].

use crate::LanguageInfo;

/// Upstream languages (`Language.cs`) with their ISO 639-2 codes
/// (`IsoLanguages.cs`): `(id, name, three-letter code)`.
pub(crate) const LANGUAGES: &[(i32, &str, &str)] = &[
    (-2, "Original", ""),
    (0, "Unknown", ""),
    (1, "English", "eng"),
    (2, "French", "fra"),
    (3, "Spanish", "spa"),
    (4, "German", "deu"),
    (5, "Italian", "ita"),
    (6, "Danish", "dan"),
    (7, "Dutch", "nld"),
    (8, "Japanese", "jpn"),
    (9, "Icelandic", "isl"),
    (10, "Chinese", "zho"),
    (11, "Russian", "rus"),
    (12, "Polish", "pol"),
    (13, "Vietnamese", "vie"),
    (14, "Swedish", "swe"),
    (15, "Norwegian", "nor"),
    (16, "Finnish", "fin"),
    (17, "Turkish", "tur"),
    (18, "Portuguese", "por"),
    (19, "Flemish", "nld"),
    (20, "Greek", "ell"),
    (21, "Korean", "kor"),
    (22, "Hungarian", "hun"),
    (23, "Hebrew", "heb"),
    (24, "Lithuanian", "lit"),
    (25, "Czech", "ces"),
    (26, "Arabic", "ara"),
    (27, "Hindi", "hin"),
    (28, "Bulgarian", "bul"),
    (29, "Malayalam", "mal"),
    (30, "Ukrainian", "ukr"),
    (31, "Slovak", "slk"),
    (32, "Thai", "tha"),
    (33, "Portuguese (Brazil)", "por"),
    (34, "Spanish (Latino)", "spa"),
    (35, "Romanian", "ron"),
    (36, "Latvian", "lav"),
    (37, "Persian", "fas"),
    (38, "Catalan", "cat"),
    (39, "Croatian", "hrv"),
    (40, "Serbian", "srp"),
    (41, "Bosnian", "bos"),
    (42, "Estonian", "est"),
    (43, "Tamil", "tam"),
    (44, "Indonesian", "ind"),
    (45, "Macedonian", "mkd"),
    (46, "Slovenian", "slv"),
    (47, "Azerbaijani", "aze"),
    (48, "Uzbek", "uzb"),
    (49, "Malay", "msa"),
    (50, "Urdu", "urd"),
    (51, "Romansh", "roh"),
    (52, "Georgian", "kat"),
    (53, "Irish", "gle"),
];

fn by_name(name: &str) -> Option<&'static (i32, &'static str, &'static str)> {
    LANGUAGES
        .iter()
        .find(|(_, n, _)| n.eq_ignore_ascii_case(name))
}

fn by_id(id: i32) -> Option<&'static (i32, &'static str, &'static str)> {
    LANGUAGES.iter().find(|(i, _, _)| *i == id)
}

impl LanguageInfo {
    pub fn new(id: i32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
        }
    }

    /// The language with upstream id `id` (`Unknown` when not known).
    pub fn from_id(id: i32) -> Self {
        match by_id(id) {
            Some((id, name, _)) => Self::new(*id, *name),
            None => Self::new(0, "Unknown"),
        }
    }

    /// The language called `name` (case-insensitive). Unknown names keep
    /// their text with id `0`.
    pub fn from_name(name: &str) -> Self {
        match by_name(name) {
            Some((id, name, _)) => Self::new(*id, *name),
            None => Self::new(0, name),
        }
    }

    /// ISO 639-2 code (`IsoLanguages.Get(language).ThreeLetterCode`), if
    /// upstream knows one.
    pub fn three_letter_code(&self) -> Option<&'static str> {
        by_id(self.id)
            .or_else(|| by_name(&self.name))
            .map(|(_, _, code)| *code)
            .filter(|c| !c.is_empty())
    }
}

impl From<&str> for LanguageInfo {
    fn from(name: &str) -> Self {
        Self::from_name(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(
            LanguageInfo::from_name("english"),
            LanguageInfo::new(1, "English")
        );
        assert_eq!(LanguageInfo::from_name("Portuguese (Brazil)").id, 33);
        assert_eq!(
            LanguageInfo::from_name("Klingon"),
            LanguageInfo::new(0, "Klingon")
        );
        assert_eq!(LanguageInfo::from_id(-2).name, "Original");
        assert_eq!(LanguageInfo::from_id(4).three_letter_code(), Some("deu"));
        assert_eq!(LanguageInfo::from_id(0).three_letter_code(), None);
    }
}
