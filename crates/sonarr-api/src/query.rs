//! Query-string access with ASP.NET model-binding semantics: keys are
//! case-insensitive, repeated keys bind to arrays, and unparsable values
//! are a 400 model-binding error.

use std::str::FromStr;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use crate::error::ApiError;

/// Parsed query string.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryParams(Vec<(String, String)>);

impl QueryParams {
    /// Parses a raw query string (without `?`), percent-decoding keys and
    /// values (`+` is a space).
    pub fn parse(query: Option<&str>) -> Self {
        Self(
            query
                .map(|q| {
                    url::form_urlencoded::parse(q.as_bytes())
                        .map(|(k, v)| (k.into_owned(), v.into_owned()))
                        .collect()
                })
                .unwrap_or_default(),
        )
    }

    /// Whether the key is present (with any value, even empty).
    pub fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k.eq_ignore_ascii_case(key))
    }

    /// First value for the key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    /// All values for the key, in order.
    pub fn get_all(&self, key: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Parses the first value; absent or empty is `None`.
    pub fn parse_opt<T: FromStr>(&self, key: &str) -> Result<Option<T>, ApiError> {
        match self.get(key).map(str::trim) {
            None | Some("") => Ok(None),
            Some(v) => v.parse::<T>().map(Some).map_err(|_| invalid_value(key, v)),
        }
    }

    /// A boolean parameter (`true`/`false`, any case).
    pub fn bool(&self, key: &str, default: bool) -> Result<bool, ApiError> {
        match self.get(key).map(str::trim) {
            None | Some("") => Ok(default),
            Some(v) if v.eq_ignore_ascii_case("true") => Ok(true),
            Some(v) if v.eq_ignore_ascii_case("false") => Ok(false),
            Some(v) => Err(invalid_value(key, v)),
        }
    }

    /// Every value of a repeated parameter, parsed (`?id=1&id=2`).
    pub fn parse_all<T: FromStr>(&self, key: &str) -> Result<Vec<T>, ApiError> {
        self.get_all(key)
            .into_iter()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| v.parse::<T>().map_err(|_| invalid_value(key, v)))
            .collect()
    }

    /// The raw pairs.
    pub fn pairs(&self) -> &[(String, String)] {
        &self.0
    }
}

/// ASP.NET's model-binding error for an unparsable value.
pub fn invalid_value(key: &str, value: &str) -> ApiError {
    ApiError::ModelBinding(vec![(
        key.to_string(),
        format!("The value '{value}' is not valid."),
    )])
}

impl<S: Send + Sync> FromRequestParts<S> for QueryParams {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(QueryParams::parse(parts.uri.query()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_case_insensitive_and_repeatable() {
        let q = QueryParams::parse(Some(
            "SeriesId=5&seriesIds=1&SERIESIDS=2&term=the%20office+us&flag=TRUE",
        ));
        assert_eq!(q.parse_opt::<i32>("seriesId").unwrap(), Some(5));
        assert_eq!(q.parse_all::<i32>("seriesIds").unwrap(), vec![1, 2]);
        assert_eq!(q.get("TERM"), Some("the office us"));
        assert!(q.bool("flag", false).unwrap());
        assert!(!q.bool("missing", false).unwrap());
        assert!(q.parse_opt::<i32>("term").is_err());
        assert_eq!(q.parse_opt::<i32>("missing").unwrap(), None);
    }
}
