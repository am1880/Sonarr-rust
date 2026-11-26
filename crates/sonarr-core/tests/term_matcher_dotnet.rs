//! Release-profile terms written as .NET regexes (upstream
//! `PerlRegexFactory` / `TermMatcherService`).

use sonarr_core::decision::term_matcher::{TermError, TermMatcherService};

fn is_match(term: &str, value: &str) -> Result<bool, TermError> {
    TermMatcherService::new().is_match(term, value)
}

#[test]
fn lookahead_terms() {
    assert_eq!(
        is_match(r"/\bHEVC(?=\.)/", "Show.S01E01.HEVC.mkv"),
        Ok(true)
    );
    assert_eq!(
        is_match(r"/\bHEVC(?=\.)/", "Show.S01E01.HEVC-Grp"),
        Ok(false)
    );
    assert_eq!(
        is_match(r"/^(?!.*\bFRENCH\b).*1080p/i", "Show.S01E01.1080p"),
        Ok(true)
    );
    assert_eq!(
        is_match(r"/^(?!.*\bFRENCH\b).*1080p/i", "Show.S01E01.French.1080p"),
        Ok(false)
    );
}

#[test]
fn lookbehind_terms() {
    assert_eq!(
        is_match(r"/(?<=-)NTb$/", "Show.S01E01.1080p.WEB-NTb"),
        Ok(true)
    );
    assert_eq!(
        is_match(r"/(?<=-)NTb$/", "Show.S01E01.1080p.WEB.NTb"),
        Ok(false)
    );
    assert_eq!(
        is_match(r"/(?<!WEB-)DL\b/i", "Show.S01E01.WEB-DL"),
        Ok(false)
    );
    assert_eq!(is_match(r"/(?<!WEB-)DL\b/i", "Show.S01E01.HD.DL"), Ok(true));
}

#[test]
fn named_groups_and_backreferences() {
    assert_eq!(is_match(r"/(?<x>\d)\k<x>/", "Show.S11E01"), Ok(true));
    assert_eq!(is_match(r"/(?<x>\d)\k<x>/", "Show.S12E03"), Ok(false));
}

#[test]
fn modifiers_follow_dotnet_options() {
    // IgnoreCase.
    assert_eq!(is_match("/webrip/i", "Show.WEBRip"), Ok(true));
    assert_eq!(is_match("/webrip/", "Show.WEBRip"), Ok(false));
    // IgnorePatternWhitespace.
    assert_eq!(is_match(r"/web \. dl/xi", "Show.WEB.DL"), Ok(true));
    // Singleline: `.` matches a newline only with `s`.
    assert_eq!(is_match("/a.b/", "a\nb"), Ok(false));
    assert_eq!(is_match("/a.b/s", "a\nb"), Ok(true));
    // Multiline.
    assert_eq!(is_match("/^b/", "a\nb"), Ok(false));
    assert_eq!(is_match("/^b/m", "a\nb"), Ok(true));
    // ExplicitCapture is accepted.
    assert_eq!(is_match("/(web)/n", "web"), Ok(true));
    // Unicode-aware classes, as .NET.
    assert_eq!(is_match(r"/^\w+$/", "Pokémon"), Ok(true));
}

#[test]
fn invalid_terms_are_errors_not_panics() {
    assert!(matches!(
        is_match("/[a-/", "x"),
        Err(TermError::InvalidRegex { .. })
    ));
    assert!(matches!(
        is_match("/(?<n>a/", "x"),
        Err(TermError::InvalidRegex { .. })
    ));
    assert_eq!(
        is_match("/a/z", "a"),
        Err(TermError::UnsupportedModifier('z'))
    );
}
