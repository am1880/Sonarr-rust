//! Release-profile term matching, ported from upstream
//! `Profiles/Releases/TermMatcherService.cs`, `PerlRegexFactory.cs` and
//! `TermMatchers/*`.
//!
//! A term written as `/pattern/modifiers` is a regular expression; any other
//! term matches as a case-insensitive substring. Upstream patterns are .NET
//! regexes; they are compiled with the `regex` crate here, so .NET-only
//! constructs (lookaround, backreferences) are reported as invalid terms.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use regex::{Regex, RegexBuilder};
use thiserror::Error;

static PERL_REGEX_FORMAT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"/(?<pattern>.*)/(?<modifiers>[a-z]*)").ok());

/// A term that cannot be turned into a matcher.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum TermError {
    /// Upstream `ArgumentException("Unknown or unsupported perl regex modifier: x")`.
    #[error("Unknown or unsupported perl regex modifier: {0}")]
    UnsupportedModifier(char),
    /// The pattern is not a valid (Rust `regex`) regular expression.
    #[error("Invalid regex term '{term}': {message}")]
    InvalidRegex { term: String, message: String },
}

/// One compiled term (upstream `ITermMatcher`).
#[derive(Debug, Clone)]
pub enum TermMatcher {
    /// `CaseInsensitiveTermMatcher`.
    CaseInsensitive { original: String, lowered: String },
    /// `RegexTermMatcher`.
    Regex(Regex),
}

impl TermMatcher {
    /// Upstream `TermMatcherService.CreateMatcherInternal`.
    pub fn new(term: &str) -> Result<Self, TermError> {
        match try_create_regex(term)? {
            Some(regex) => Ok(TermMatcher::Regex(regex)),
            None => Ok(TermMatcher::CaseInsensitive {
                original: term.to_string(),
                lowered: term.to_lowercase(),
            }),
        }
    }

    /// Upstream `ITermMatcher.IsMatch`.
    pub fn is_match(&self, value: &str) -> bool {
        match self {
            TermMatcher::CaseInsensitive { lowered, .. } => value.to_lowercase().contains(lowered),
            TermMatcher::Regex(regex) => regex.is_match(value),
        }
    }

    /// Upstream `ITermMatcher.MatchingTerm`: the original term, or the regex
    /// match text.
    pub fn matching_term(&self, value: &str) -> Option<String> {
        match self {
            TermMatcher::CaseInsensitive { original, lowered } => value
                .to_lowercase()
                .contains(lowered)
                .then(|| original.clone()),
            TermMatcher::Regex(regex) => regex.find(value).map(|m| m.as_str().to_string()),
        }
    }
}

/// Upstream `PerlRegexFactory.TryCreateRegex`: `Ok(None)` when `term` is not
/// in `/pattern/modifiers` form.
pub fn try_create_regex(term: &str) -> Result<Option<Regex>, TermError> {
    let Some(format) = PERL_REGEX_FORMAT.as_ref() else {
        return Ok(None);
    };
    let Some(captures) = format.captures(term) else {
        return Ok(None);
    };
    let pattern = captures.name("pattern").map_or("", |m| m.as_str());
    let modifiers = captures.name("modifiers").map_or("", |m| m.as_str());
    create_regex(pattern, modifiers).map(Some)
}

/// Upstream `PerlRegexFactory.CreateRegex`.
pub fn create_regex(pattern: &str, modifiers: &str) -> Result<Regex, TermError> {
    let mut builder = RegexBuilder::new(pattern);
    for modifier in modifiers.chars() {
        match modifier {
            'm' => {
                builder.multi_line(true);
            }
            's' => {
                builder.dot_matches_new_line(true);
            }
            'i' => {
                builder.case_insensitive(true);
            }
            'x' => {
                builder.ignore_whitespace(true);
            }
            // ExplicitCapture only changes which groups capture; matching is
            // unaffected.
            'n' => {}
            other => return Err(TermError::UnsupportedModifier(other)),
        }
    }
    builder.build().map_err(|e| TermError::InvalidRegex {
        term: pattern.to_string(),
        message: e.to_string(),
    })
}

/// Caches compiled terms (upstream `TermMatcherService`, whose cache keeps
/// matchers for 24 hours; this one keeps them for its lifetime).
#[derive(Debug, Default)]
pub struct TermMatcherService {
    cache: Mutex<HashMap<String, Arc<TermMatcher>>>,
}

impl TermMatcherService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Upstream `GetMatcher`.
    pub fn matcher(&self, term: &str) -> Result<Arc<TermMatcher>, TermError> {
        if let Ok(cache) = self.cache.lock() {
            if let Some(matcher) = cache.get(term) {
                return Ok(Arc::clone(matcher));
            }
        }

        let matcher = Arc::new(TermMatcher::new(term)?);
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(term.to_string(), Arc::clone(&matcher));
        }
        Ok(matcher)
    }

    /// Upstream `IsMatch`.
    pub fn is_match(&self, term: &str, value: &str) -> Result<bool, TermError> {
        Ok(self.matcher(term)?.is_match(value))
    }

    /// Upstream `MatchingTerm`.
    pub fn matching_term(&self, term: &str, value: &str) -> Result<Option<String>, TermError> {
        Ok(self.matcher(term)?.matching_term(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_terms_are_case_insensitive_contains() {
        let service = TermMatcherService::new();
        assert_eq!(service.is_match("webrip", "Dexter.S08E01.WEBRip"), Ok(true));
        assert_eq!(
            service.matching_term("WEBRIP", "Dexter.S08E01.WEBRip"),
            Ok(Some("WEBRIP".to_string()))
        );
        assert_eq!(service.is_match("x265", "Dexter.S08E01.WEBRip"), Ok(false));
    }

    #[test]
    fn perl_regex_terms() {
        let service = TermMatcherService::new();
        assert_eq!(service.is_match("/web/i", "Dexter.WEBRip"), Ok(true));
        assert_eq!(service.is_match("/web/", "Dexter.WEBRip"), Ok(false));
        assert_eq!(
            service.matching_term(r"/\.WEB\w+/", "Dexter.WEBRip.x264"),
            Ok(Some(".WEBRip".to_string()))
        );
        assert_eq!(
            service.is_match("/web/q", "x"),
            Err(TermError::UnsupportedModifier('q'))
        );
    }
}
