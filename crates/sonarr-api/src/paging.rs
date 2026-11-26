//! Paging (`Sonarr.Http/PagingResource.cs`, `Datastore/PagingSpec.cs`).

use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::query::QueryParams;
use crate::resources::SortDirection;

/// `PagingRequestResource`: `?page=&pageSize=&sortKey=&sortDirection=`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PagingRequest {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub sort_key: Option<String>,
    pub sort_direction: Option<SortDirection>,
}

impl PagingRequest {
    /// Binds from the query string (keys case-insensitive; enum by name or
    /// number).
    pub fn from_query(q: &QueryParams) -> Result<Self, ApiError> {
        Ok(Self {
            page: q.parse_opt("page")?,
            page_size: q.parse_opt("pageSize")?,
            sort_key: q
                .get("sortKey")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            sort_direction: q.parse_opt("sortDirection")?,
        })
    }

    /// `new PagingResource<T>(request)`: page 1, size 10, descending by
    /// default.
    pub fn resolve(&self) -> PagingParams {
        PagingParams {
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(10),
            sort_key: self.sort_key.clone(),
            sort_direction: self.sort_direction.unwrap_or(SortDirection::Descending),
        }
    }

    /// `PagingResource.MapToPagingSpec(allowedSortKeys, defaultSortKey,
    /// defaultSortDirection)`: the sort key is kept only when it is one of
    /// `allowed_sort_keys` (case-insensitive), and `default` direction is
    /// replaced by `default_direction`.
    pub fn to_spec(
        &self,
        allowed_sort_keys: &[&str],
        default_sort_key: &str,
        default_direction: SortDirection,
    ) -> PagingSpec {
        let params = self.resolve();
        let sort_key = params
            .sort_key
            .filter(|k| allowed_sort_keys.iter().any(|a| a.eq_ignore_ascii_case(k)))
            .unwrap_or_else(|| default_sort_key.to_string());
        let sort_direction = match params.sort_direction {
            SortDirection::Default => default_direction,
            other => other,
        };
        PagingSpec {
            page: params.page,
            page_size: params.page_size,
            sort_key,
            sort_direction,
        }
    }
}

/// Paging values after defaults (`PagingResource` before mapping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagingParams {
    pub page: i32,
    pub page_size: i32,
    pub sort_key: Option<String>,
    pub sort_direction: SortDirection,
}

/// `PagingSpec<T>` without records: what repositories page by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagingSpec {
    pub page: i32,
    pub page_size: i32,
    pub sort_key: String,
    pub sort_direction: SortDirection,
}

impl PagingSpec {
    /// Rows to skip (`(page - 1) * pageSize`, never negative).
    pub fn offset(&self) -> i64 {
        (i64::from(self.page.max(1)) - 1) * i64::from(self.page_size.max(0))
    }

    /// `ApplyToPage`: wraps a page of records.
    pub fn into_resource<T>(self, total_records: i32, records: Vec<T>) -> PagingResource<T> {
        PagingResource {
            page: self.page,
            page_size: self.page_size,
            sort_key: Some(self.sort_key),
            sort_direction: self.sort_direction,
            total_records,
            records,
        }
    }
}

/// `PagingResource<TResource>` (openapi `*PagingResource` schemas).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct PagingResource<T> {
    #[serde(rename = "page", default)]
    pub page: i32,
    #[serde(rename = "pageSize", default)]
    pub page_size: i32,
    #[serde(rename = "sortKey", default, skip_serializing_if = "Option::is_none")]
    pub sort_key: Option<String>,
    #[serde(rename = "sortDirection", default)]
    pub sort_direction: SortDirection,
    #[serde(rename = "totalRecords", default)]
    pub total_records: i32,
    #[serde(rename = "records", default = "Vec::new")]
    pub records: Vec<T>,
}

impl<T> Default for PagingResource<T> {
    fn default() -> Self {
        Self {
            page: 0,
            page_size: 0,
            sort_key: None,
            sort_direction: SortDirection::Default,
            total_records: 0,
            records: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_upstream() {
        let req = PagingRequest::from_query(&QueryParams::parse(None)).unwrap();
        let p = req.resolve();
        assert_eq!((p.page, p.page_size), (1, 10));
        assert_eq!(p.sort_direction, SortDirection::Descending);
        assert_eq!(p.sort_key, None);
    }

    #[test]
    fn parses_query_and_maps_sort_keys() {
        let q = QueryParams::parse(Some(
            "page=3&PageSize=50&sortKey=Series.SortTitle&sortDirection=ascending",
        ));
        let req = PagingRequest::from_query(&q).unwrap();
        assert_eq!(req.page, Some(3));
        assert_eq!(req.page_size, Some(50));
        assert_eq!(req.sort_direction, Some(SortDirection::Ascending));
        let spec = req.to_spec(
            &["date", "series.sortTitle"],
            "date",
            SortDirection::Descending,
        );
        assert_eq!(spec.sort_key, "Series.SortTitle");
        assert_eq!(spec.sort_direction, SortDirection::Ascending);
        assert_eq!(spec.offset(), 100);

        let q = QueryParams::parse(Some("sortKey=bogus&sortDirection=default"));
        let spec = PagingRequest::from_query(&q).unwrap().to_spec(
            &["date"],
            "date",
            SortDirection::Descending,
        );
        assert_eq!(spec.sort_key, "date");
        assert_eq!(spec.sort_direction, SortDirection::Descending);

        // Numeric enum values bind too.
        let q = QueryParams::parse(Some("sortDirection=1"));
        assert_eq!(
            PagingRequest::from_query(&q).unwrap().sort_direction,
            Some(SortDirection::Ascending)
        );
    }

    #[test]
    fn invalid_values_are_model_binding_errors() {
        let q = QueryParams::parse(Some("page=abc"));
        assert!(matches!(
            PagingRequest::from_query(&q),
            Err(ApiError::ModelBinding(_))
        ));
        let q = QueryParams::parse(Some("sortDirection=sideways"));
        assert!(PagingRequest::from_query(&q).is_err());
    }

    #[test]
    fn paging_resource_shape() {
        let spec = PagingSpec {
            page: 1,
            page_size: 10,
            sort_key: "date".into(),
            sort_direction: SortDirection::Descending,
        };
        let res = spec.into_resource(1, vec![json!({"id": 1})]);
        assert_eq!(
            serde_json::to_value(&res).unwrap(),
            json!({"page": 1, "pageSize": 10, "sortKey": "date", "sortDirection": "descending",
                   "totalRecords": 1, "records": [{"id": 1}]})
        );
    }
}
