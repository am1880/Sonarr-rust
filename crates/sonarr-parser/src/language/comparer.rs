//! Ordering of language lists, ported from upstream
//! `NzbDrone.Core/Languages/LanguagesComparer.cs` (used to sort releases and
//! files by their languages in the UI / API).

use std::cmp::Ordering;

use super::Language;

/// Compares two language lists the way upstream's `LanguagesComparer` does:
/// empty lists sort last, single-language lists sort before multi-language
/// lists, multi-language lists sort by count, and two single-language lists
/// sort by language name (ordinal).
pub fn compare_languages(x: &[Language], y: &[Language]) -> Ordering {
    match (x, y) {
        ([], []) => Ordering::Equal,
        ([], _) => Ordering::Greater,
        (_, []) => Ordering::Less,
        ([a], [b]) => a.name.cmp(b.name),
        ([_], _) => Ordering::Less,
        (_, [_]) => Ordering::Greater,
        _ => x.len().cmp(&y.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_like_upstream() {
        let en = Language::ENGLISH;
        let fr = Language::FRENCH;
        let de = Language::GERMAN;
        assert_eq!(compare_languages(&[], &[]), Ordering::Equal);
        assert_eq!(compare_languages(&[], &[en]), Ordering::Greater);
        assert_eq!(compare_languages(&[en], &[]), Ordering::Less);
        assert_eq!(compare_languages(&[en], &[fr]), Ordering::Less);
        assert_eq!(compare_languages(&[fr], &[en]), Ordering::Greater);
        assert_eq!(compare_languages(&[en, fr], &[de]), Ordering::Greater);
        assert_eq!(compare_languages(&[de], &[en, fr]), Ordering::Less);
        assert_eq!(
            compare_languages(&[en, fr, de], &[en, fr]),
            Ordering::Greater
        );
        assert_eq!(compare_languages(&[en, fr], &[fr, de]), Ordering::Equal);
    }
}
