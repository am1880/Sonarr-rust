//! Search-term handling from upstream `SkyHookProxy.SearchForNewSeries`,
//! `Parser.NormalizeImdbId` and `PathExtensions.IsPathValid(AnyOs)`.

use crate::error::{MetadataError, Result};

/// What a series search term asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchTerm {
    /// `tvdb:<id>` / `tvdbid:<id>` with a valid, positive id. Upstream
    /// first returns the existing library series with that TVDB id (core's
    /// job), otherwise fetches it with `get_series_info`.
    TvdbId(i32),
    /// A `tvdb:`/`tvdbid:` term with a missing or invalid id: upstream
    /// returns an empty result without contacting SkyHook.
    Empty,
    /// A free-text term sent to SkyHook's search route, already
    /// lower-cased and trimmed. This includes the id-prefixed forms SkyHook
    /// resolves server-side (`imdb:`, `tmdb:`, `anilist:`, `mal:`).
    Query(String),
}

/// Classify a search term like upstream does.
///
/// Returns [`MetadataError::InvalidSearchTerm`] for terms that are valid
/// file-system paths on any OS (upstream's `InvalidSearchTermException`).
pub fn parse_search_term(term: &str) -> Result<SearchTerm> {
    if is_path_valid_any_os(term) {
        return Err(MetadataError::InvalidSearchTerm(term.to_owned()));
    }

    let lower = term.to_lowercase();

    if lower.starts_with("tvdb:") || lower.starts_with("tvdbid:") {
        // Upstream: `lowerTitle.Split(':')[1].Trim()`.
        let slug = lower.split(':').nth(1).unwrap_or_default().trim();

        if slug.is_empty() || slug.chars().any(char::is_whitespace) {
            return Ok(SearchTerm::Empty);
        }

        return Ok(match slug.parse::<i32>() {
            Ok(id) if id > 0 => SearchTerm::TvdbId(id),
            _ => SearchTerm::Empty,
        });
    }

    Ok(SearchTerm::Query(lower.trim().to_owned()))
}

/// Upstream `Parser.NormalizeImdbId`: accepts `^(\d{1,10}|tt\d{1,10})$` and
/// returns `tt` followed by the digits left-padded to 7. Returns `None` for
/// anything else (upstream then returns no results without searching).
pub fn normalize_imdb_id(imdb_id: &str) -> Option<String> {
    let digits = imdb_id.strip_prefix("tt").unwrap_or(imdb_id);

    if digits.is_empty() || digits.len() > 10 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    // Upstream only normalises when the whole input is longer than two
    // characters (so "tt" + nothing is already rejected above, and a one-
    // or two-digit bare id returns null).
    if imdb_id.len() <= 2 {
        return None;
    }

    Some(format!("tt{digits:0>7}"))
}

/// Upstream `IsPathValid(PathValidationType.AnyOs)` as evaluated on a
/// non-Windows host: not blank, no NUL, no `.`/`..` path segment, and either
/// a Windows path (`\...` or `C:\...`) or a rooted Unix path (`/...`).
pub(crate) fn is_path_valid_any_os(path: &str) -> bool {
    if path.trim().is_empty() || path.contains('\0') {
        return false;
    }

    // `(?:^|/)\.{1,2}(?=/|$)`
    if path
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return false;
    }

    let bytes = path.as_bytes();
    let windows_drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';

    path.starts_with('\\') || windows_drive || path.starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tvdb_prefixes_parse_ids() {
        assert_eq!(
            parse_search_term("tvdb:78804").unwrap(),
            SearchTerm::TvdbId(78804)
        );
        assert_eq!(
            parse_search_term("tvdbid:78804").unwrap(),
            SearchTerm::TvdbId(78804)
        );
        assert_eq!(
            parse_search_term("tvdbid: 78804 ").unwrap(),
            SearchTerm::TvdbId(78804)
        );
        assert_eq!(
            parse_search_term("TVDB:78804").unwrap(),
            SearchTerm::TvdbId(78804)
        );
        assert_eq!(
            parse_search_term("TvDbId:1").unwrap(),
            SearchTerm::TvdbId(1)
        );
    }

    // Upstream SkyHookProxySearchFixture.no_search_result (the cases that
    // are decided before contacting SkyHook).
    #[test]
    fn invalid_tvdb_ids_give_no_results() {
        for term in [
            "tvdbid:",
            "tvdbid: 99999999999999999999",
            "tvdbid: 0",
            "tvdbid: -12",
            "tvdb:12 34",
            "tvdb:abc",
        ] {
            assert_eq!(
                parse_search_term(term).unwrap(),
                SearchTerm::Empty,
                "{term}"
            );
        }
    }

    #[test]
    fn free_text_is_lower_cased_and_trimmed() {
        assert_eq!(
            parse_search_term("  The Simpsons ").unwrap(),
            SearchTerm::Query("the simpsons".into())
        );
        assert_eq!(
            parse_search_term("M*A*S*H").unwrap(),
            SearchTerm::Query("m*a*s*h".into())
        );
        assert_eq!(
            parse_search_term("imdb:tt0436992").unwrap(),
            SearchTerm::Query("imdb:tt0436992".into())
        );
        assert_eq!(
            parse_search_term("tmdb:1434").unwrap(),
            SearchTerm::Query("tmdb:1434".into())
        );
    }

    #[test]
    fn paths_are_rejected() {
        for term in [
            "/tv/Family Guy",
            "C:\\TV\\Family Guy",
            "\\\\server\\share",
            "/",
        ] {
            assert!(
                matches!(
                    parse_search_term(term),
                    Err(MetadataError::InvalidSearchTerm(_))
                ),
                "{term}"
            );
        }
    }

    #[test]
    fn non_paths_are_accepted() {
        for term in [
            "Family Guy",
            "AC/DC",
            "Mr. D",
            "Rob & Big",
            "/tv/../etc",
            "/tv/./x",
            "C:Family",
        ] {
            assert!(parse_search_term(term).is_ok(), "{term}");
        }
    }

    #[test]
    fn imdb_ids_are_normalised() {
        assert_eq!(normalize_imdb_id("tt0496424").as_deref(), Some("tt0496424"));
        assert_eq!(normalize_imdb_id("tt496424").as_deref(), Some("tt0496424"));
        assert_eq!(normalize_imdb_id("496424").as_deref(), Some("tt0496424"));
        assert_eq!(
            normalize_imdb_id("tt12345678").as_deref(),
            Some("tt12345678")
        );
        assert_eq!(normalize_imdb_id("123").as_deref(), Some("tt0000123"));
    }

    #[test]
    fn invalid_imdb_ids_are_rejected() {
        // Upstream should_not_search_by_imdb_if_invalid.
        assert_eq!(normalize_imdb_id("4565se"), None);
        assert_eq!(normalize_imdb_id(""), None);
        assert_eq!(normalize_imdb_id("tt"), None);
        assert_eq!(normalize_imdb_id("12"), None);
        assert_eq!(normalize_imdb_id("tt12345678901"), None);
        assert_eq!(normalize_imdb_id("nm0000123"), None);
    }
}
