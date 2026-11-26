//! User-supplied regular expressions with .NET-like semantics.
//!
//! Upstream compiles custom format patterns with
//! `new Regex(value, RegexOptions.Compiled | RegexOptions.IgnoreCase)`.
//! Users write .NET-flavoured patterns (lookahead, lookbehind, named groups
//! `(?<name>...)`, backreferences), so this uses `fancy-regex`, which
//! supports those, in case-insensitive Unicode mode (like .NET, `\w`, `\d`
//! and `\b` are Unicode-aware).

use std::fmt;
use std::sync::Arc;

use fancy_regex::RegexBuilder;

/// A compiled, case-insensitive user pattern.
///
/// Equality, `Debug` and the stored form only consider the raw pattern
/// text. An invalid pattern is kept (so it round-trips) together with its
/// compile error; it never matches and fails validation.
#[derive(Clone, Default)]
pub struct RegexPattern {
    raw: String,
    compiled: Option<Result<Arc<fancy_regex::Regex>, String>>,
}

impl RegexPattern {
    /// Compiles `raw`. A blank pattern (upstream `IsNullOrWhiteSpace`) is
    /// not compiled and never matches.
    pub fn new(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        let compiled = if raw.trim().is_empty() {
            None
        } else {
            Some(
                RegexBuilder::new(&raw)
                    .case_insensitive(true)
                    .build()
                    .map(Arc::new)
                    .map_err(|e| e.to_string()),
            )
        };
        Self { raw, compiled }
    }

    /// Compiles `raw`, returning the compile error for an invalid pattern.
    pub fn try_new(raw: impl Into<String>) -> Result<Self, String> {
        let pattern = Self::new(raw);
        match pattern.error() {
            Some(e) => Err(e.to_owned()),
            None => Ok(pattern),
        }
    }

    /// The pattern as the user wrote it.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// The compile error, if the pattern is invalid.
    pub fn error(&self) -> Option<&str> {
        match &self.compiled {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// Whether the pattern is blank.
    pub fn is_blank(&self) -> bool {
        self.raw.trim().is_empty()
    }

    /// Upstream `MatchString`: `false` for a missing input, a blank or
    /// invalid pattern, or when matching aborts (backtrack limit).
    pub fn is_match(&self, compared: Option<&str>) -> bool {
        let (Some(compared), Some(Ok(regex))) = (compared, &self.compiled) else {
            return false;
        };
        match regex.is_match(compared) {
            Ok(matched) => matched,
            Err(e) => {
                tracing::warn!(pattern = %self.raw, error = %e, "custom format regex match failed");
                false
            }
        }
    }
}

impl PartialEq for RegexPattern {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl fmt::Debug for RegexPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RegexPattern").field(&self.raw).finish()
    }
}

impl From<&str> for RegexPattern {
    fn from(raw: &str) -> Self {
        Self::new(raw)
    }
}

impl From<String> for RegexPattern {
    fn from(raw: String) -> Self {
        Self::new(raw)
    }
}
