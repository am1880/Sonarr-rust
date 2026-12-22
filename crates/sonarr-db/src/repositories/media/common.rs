//! Shared plumbing for the media repositories: column (de)coding, the
//! generic `BasicRepository` CRUD, paging and sort-key resolution.

use std::borrow::Cow;
use std::marker::PhantomData;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::query::Query;
use sqlx::sqlite::{Sqlite, SqliteArguments, SqliteRow};
use sqlx::{Row, SqliteConnection, SqlitePool};

use serde_json::Value;

use crate::encoding::{parse_bool_text, parse_datetime, DbBool, DbDateTime, Json, StringList};
use crate::error::{DbError, DbResult};

/// A runtime-checked SQLite query with positional binds.
pub type SqliteQuery<'q> = Query<'q, Sqlite, SqliteArguments>;

// ---------------------------------------------------------------------------
// Column values
// ---------------------------------------------------------------------------

/// A value that can be read from and bound to one column.
///
/// Non-`Option` types read SQL NULL as their `Default`, the way Dapper maps
/// NULL into a non-nullable C# property (e.g. `Episodes.EpisodeFileId`,
/// `Series.Year`, `Series.Language`). `Option<T>` keeps NULL as `None`.
pub trait ColumnValue: Sized {
    /// Read the column named `column` from `row`.
    fn decode_column(row: &SqliteRow, column: &str) -> Result<Self, sqlx::Error>;
    /// Bind this value as the next positional parameter.
    fn bind_value<'q>(&self, query: SqliteQuery<'q>) -> SqliteQuery<'q>;
    /// Read the column from the JSON value SQLite's `json_array()` made of
    /// it (see [`Repository::fetch_bulk`]): INTEGER and REAL become numbers,
    /// TEXT a string, NULL `null`.
    fn decode_json(value: Value) -> Result<Self, String>;
    /// Whether the column holds an embedded JSON document.
    const DOCUMENT: bool;
}

/// A non-nullable column type; `ColumnValue` is derived for it and `Option` of it.
pub trait Scalar: Sized + Default {
    /// Read the column, `None` for SQL NULL.
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error>;
    /// Bind `value` (`None` binds NULL).
    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q>;
    /// [`ColumnValue::decode_json`] of a non-null value.
    fn from_json(value: Value) -> Result<Self, String>;
    /// Whether the column holds an embedded JSON document (see
    /// [`MediaRow::DOCUMENTS`]).
    const DOCUMENT: bool = false;
    /// Like [`Scalar::from_json`], `None` where [`Scalar::decode_opt`]
    /// reads a non-null value as `None` (blank documents).
    fn decode_json_opt(value: Value) -> Result<Option<Self>, String> {
        Self::from_json(value).map(Some)
    }
}

impl<T: Scalar> ColumnValue for T {
    const DOCUMENT: bool = T::DOCUMENT;

    fn decode_column(row: &SqliteRow, column: &str) -> Result<Self, sqlx::Error> {
        Ok(T::decode_opt(row, column)?.unwrap_or_default())
    }

    fn bind_value<'q>(&self, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        T::bind_opt(Some(self), query)
    }

    fn decode_json(value: Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(T::default()),
            v => T::from_json(v),
        }
    }
}

impl<T: Scalar> ColumnValue for Option<T> {
    const DOCUMENT: bool = T::DOCUMENT;

    fn decode_column(row: &SqliteRow, column: &str) -> Result<Self, sqlx::Error> {
        T::decode_opt(row, column)
    }

    fn bind_value<'q>(&self, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        T::bind_opt(self.as_ref(), query)
    }

    fn decode_json(value: Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(None),
            v => T::decode_json_opt(v),
        }
    }
}

fn json_i64(value: &Value) -> Result<i64, String> {
    match value {
        Value::Number(n) => n
            .as_i64()
            // SQLite reads a REAL into an integer column by truncation.
            .or_else(|| n.as_f64().map(|f| f as i64))
            .ok_or_else(|| format!("invalid integer {n}")),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("invalid integer {s:?}")),
        other => Err(format!("invalid integer {other}")),
    }
}

/// Text of a TEXT column; numbers are written as SQLite would cast them.
fn json_text(value: Value) -> Result<String, String> {
    match value {
        Value::String(s) => Ok(s),
        Value::Number(n) => Ok(n.to_string()),
        other => Err(format!("invalid text {other}")),
    }
}

/// An embedded document: blank text reads as "no document". The bulk read
/// hands over a JSON object or array already parsed by SQLite (see
/// [`MediaRow::DOCUMENTS`]); anything else is the column's text.
fn json_document<T: DeserializeOwned>(value: Value) -> Result<Option<T>, String> {
    if value.is_object() || value.is_array() {
        return serde_json::from_value(value)
            .map(Some)
            .map_err(|e| e.to_string());
    }
    let text = json_text(value)?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| e.to_string())
}

macro_rules! plain_scalar {
    ($($ty:ty => $json:expr),*) => {$(
        impl Scalar for $ty {
            fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
                row.try_get::<Option<$ty>, _>(column)
            }

            fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
                query.bind(value.cloned())
            }

            fn from_json(value: Value) -> Result<Self, String> {
                $json(value)
            }
        }
    )*};
}

plain_scalar!(
    i32 => |v: Value| {
        let n = json_i64(&v)?;
        i32::try_from(n).map_err(|_| format!("integer {n} out of range"))
    },
    i64 => |v: Value| json_i64(&v),
    f64 => |v: Value| match &v {
        Value::Number(n) => n.as_f64().ok_or_else(|| format!("invalid real {n}")),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| format!("invalid real {s:?}")),
        other => Err(format!("invalid real {other}")),
    },
    String => json_text
);

/// Booleans are decoded tolerantly (`0`/`1` and `'true'`/`'false'` text) and
/// written as `0`/`1`.
impl Scalar for bool {
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
        Ok(row.try_get::<Option<DbBool>, _>(column)?.map(|b| b.0))
    }

    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        query.bind(value.map(|b| DbBool(*b)))
    }

    fn from_json(value: Value) -> Result<Self, String> {
        match &value {
            Value::String(s) => parse_bool_text(s).ok_or_else(|| format!("invalid boolean {s:?}")),
            Value::Bool(b) => Ok(*b),
            v => json_i64(v).map(|n| n != 0),
        }
    }
}

/// Date-times use upstream's `yyyy-MM-dd HH:mm:ss.fffffffZ` text.
impl Scalar for DateTime<Utc> {
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
        Ok(row.try_get::<Option<DbDateTime>, _>(column)?.map(|d| d.0))
    }

    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        query.bind(value.map(|d| DbDateTime(*d)))
    }

    fn from_json(value: Value) -> Result<Self, String> {
        let text = json_text(value)?;
        parse_datetime(&text).ok_or_else(|| format!("unrecognised date-time value {text:?}"))
    }
}

impl<T> Scalar for Json<T>
where
    T: Serialize + DeserializeOwned + Default + Clone + Send + 'static,
{
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
        // Blank text reads as "no document", as upstream's converter does.
        match row.try_get::<Option<String>, _>(column)? {
            None => Ok(None),
            Some(text) if text.trim().is_empty() => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(|v| Some(Json(v)))
                .map_err(|e| decode_error(column, e)),
        }
    }

    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        query.bind(value.cloned())
    }

    const DOCUMENT: bool = true;

    fn from_json(value: Value) -> Result<Self, String> {
        Ok(json_document::<T>(value)?.map(Json).unwrap_or_default())
    }

    fn decode_json_opt(value: Value) -> Result<Option<Self>, String> {
        json_document::<T>(value).map(|d| d.map(Json))
    }
}

/// Untyped embedded documents (shape owned by `sonarr-core`).
///
/// Written indented like upstream. `serde_json::Value` objects are ordered by
/// key, so the property order can differ from upstream's declaration order;
/// upstream reads either.
impl Scalar for serde_json::Value {
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
        match row.try_get::<Option<String>, _>(column)? {
            None => Ok(None),
            Some(text) if text.trim().is_empty() => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| decode_error(column, e)),
        }
    }

    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        query.bind(value.map(|v| Json(v.clone())))
    }

    const DOCUMENT: bool = true;

    fn from_json(value: Value) -> Result<Self, String> {
        Ok(json_document::<Value>(value)?.unwrap_or_default())
    }

    fn decode_json_opt(value: Value) -> Result<Option<Self>, String> {
        json_document::<Value>(value)
    }
}

impl Scalar for StringList {
    fn decode_opt(row: &SqliteRow, column: &str) -> Result<Option<Self>, sqlx::Error> {
        row.try_get::<Option<StringList>, _>(column)
    }

    fn bind_opt<'q>(value: Option<&Self>, query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        query.bind(value.cloned())
    }

    fn from_json(value: Value) -> Result<Self, String> {
        StringList::parse(&json_text(value)?).map_err(|e| e.to_string())
    }
}

fn decode_error(column: &str, error: serde_json::Error) -> sqlx::Error {
    sqlx::Error::ColumnDecode {
        index: column.to_owned(),
        source: Box::new(error),
    }
}

// ---------------------------------------------------------------------------
// Embedded documents with a fixed shape
// ---------------------------------------------------------------------------

/// Upstream `Revision` inside a `QualityModel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    #[serde(default = "one")]
    pub version: i32,
    #[serde(default)]
    pub real: i32,
    #[serde(default)]
    pub is_repack: bool,
}

fn one() -> i32 {
    1
}

impl Default for Revision {
    fn default() -> Self {
        Revision {
            version: 1,
            real: 0,
            is_repack: false,
        }
    }
}

/// Upstream `QualityModel` as stored in `Quality` columns:
/// `{"quality": <id>, "revision": {"version": 1, "real": 0, "isRepack": false}}`.
///
/// Typed here (rather than `serde_json::Value`) because the cutoff and
/// history queries match on its stored text (`"quality": <id>,`), so the
/// property order must be upstream's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityModel {
    /// Quality id (`Qualities/Quality.cs`).
    #[serde(default)]
    pub quality: i32,
    #[serde(default)]
    pub revision: Revision,
}

impl QualityModel {
    /// A model for `quality` with the default revision (v1).
    pub fn new(quality: i32) -> Self {
        QualityModel {
            quality,
            revision: Revision::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Rows and the generic repository
// ---------------------------------------------------------------------------

/// A row struct mapped to one upstream table (implemented by `media_row!`).
pub trait MediaRow: Sized + Send + Sync + Unpin {
    /// Table name.
    const TABLE: &'static str;
    /// Every mapped column except `Id`, in insert order.
    const COLUMNS: &'static [&'static str];
    /// Entity name for `NotFound` errors.
    const ENTITY: &'static str;
    /// For each of [`MediaRow::COLUMNS`], whether it holds an embedded JSON
    /// document (`Json<T>` / `serde_json::Value` fields).
    const DOCUMENTS: &'static [bool];

    /// The row's `Id` (0 = not yet inserted).
    fn id(&self) -> i32;
    /// Bind every column of [`MediaRow::COLUMNS`] in order.
    fn bind_all<'q>(&self, query: SqliteQuery<'q>) -> SqliteQuery<'q>;
    /// Bind one column by name; `None` if the column is not mapped.
    fn bind_named<'q>(&self, column: &str, query: SqliteQuery<'q>) -> Option<SqliteQuery<'q>>;
    /// Decode a row whose columns are named `<prefix><Column>`.
    fn from_row_prefixed(row: &SqliteRow, prefix: &str) -> Result<Self, sqlx::Error>;

    /// Decode a row selected with [`select_list`] without prefix.
    fn from_row(row: &SqliteRow) -> Result<Self, sqlx::Error> {
        Self::from_row_prefixed(row, "")
    }

    /// Decode a row from the values of `json_array("Id", <COLUMNS>)`
    /// (see [`Repository::fetch_bulk`]), with the same leniency as
    /// [`MediaRow::from_row`].
    fn from_json_values(values: Vec<Value>) -> Result<Self, sqlx::Error>;
}

/// A decode error of `column` in a bulk read.
#[doc(hidden)]
pub fn json_column_error(column: &str, message: String) -> sqlx::Error {
    sqlx::Error::ColumnDecode {
        index: column.to_owned(),
        source: message.into(),
    }
}

/// Column name with an optional alias prefix.
pub(crate) fn col<'a>(prefix: &str, column: &'a str) -> Cow<'a, str> {
    if prefix.is_empty() {
        Cow::Borrowed(column)
    } else {
        Cow::Owned(format!("{prefix}{column}"))
    }
}

/// `"T"."Id", "T"."A", …`, each aliased `AS "<prefix>A"` when `prefix` is set.
pub fn select_list<T: MediaRow>(prefix: Option<&str>) -> String {
    let table = T::TABLE;
    std::iter::once("Id")
        .chain(T::COLUMNS.iter().copied())
        .map(|c| match prefix {
            Some(p) => format!("\"{table}\".\"{c}\" AS \"{p}{c}\""),
            None => format!("\"{table}\".\"{c}\""),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Defines a row struct and its [`MediaRow`] implementation.
macro_rules! media_row {
    (
        $(#[$meta:meta])*
        pub struct $name:ident in $table:literal as $entity:literal {
            $(
                $(#[$fmeta:meta])*
                $column:literal => $field:ident : $ty:ty
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Default)]
        pub struct $name {
            /// `Id` (0 before insert).
            pub id: i32,
            $(
                $(#[$fmeta])*
                pub $field: $ty,
            )*
        }

        impl $crate::repositories::media::common::MediaRow for $name {
            const TABLE: &'static str = $table;
            const COLUMNS: &'static [&'static str] = &[$($column),*];
            const ENTITY: &'static str = $entity;
            const DOCUMENTS: &'static [bool] = &[
                $(<$ty as $crate::repositories::media::common::ColumnValue>::DOCUMENT),*
            ];

            fn id(&self) -> i32 {
                self.id
            }

            fn bind_all<'q>(
                &self,
                query: $crate::repositories::media::common::SqliteQuery<'q>,
            ) -> $crate::repositories::media::common::SqliteQuery<'q> {
                #[allow(unused_mut)]
                let mut query = query;
                $(
                    query = $crate::repositories::media::common::ColumnValue::bind_value(
                        &self.$field,
                        query,
                    );
                )*
                query
            }

            fn bind_named<'q>(
                &self,
                column: &str,
                query: $crate::repositories::media::common::SqliteQuery<'q>,
            ) -> Option<$crate::repositories::media::common::SqliteQuery<'q>> {
                match column {
                    $(
                        $column => Some(
                            $crate::repositories::media::common::ColumnValue::bind_value(
                                &self.$field,
                                query,
                            ),
                        ),
                    )*
                    _ => None,
                }
            }

            fn from_row_prefixed(
                row: &sqlx::sqlite::SqliteRow,
                prefix: &str,
            ) -> Result<Self, sqlx::Error> {
                use $crate::repositories::media::common::{col, ColumnValue};
                Ok(Self {
                    id: sqlx::Row::try_get(row, col(prefix, "Id").as_ref())?,
                    $(
                        $field: ColumnValue::decode_column(row, col(prefix, $column).as_ref())?,
                    )*
                })
            }

            fn from_json_values(values: Vec<serde_json::Value>) -> Result<Self, sqlx::Error> {
                use $crate::repositories::media::common::{json_column_error, ColumnValue};
                let mut values = values.into_iter();
                let mut next = |column: &'static str| {
                    values.next().ok_or_else(|| json_column_error(column, "missing column".into()))
                };
                Ok(Self {
                    id: <i32 as ColumnValue>::decode_json(next("Id")?)
                        .map_err(|e| json_column_error("Id", e))?,
                    $(
                        $field: ColumnValue::decode_json(next($column)?)
                            .map_err(|e| json_column_error($column, e))?,
                    )*
                })
            }
        }
    };
}

pub(crate) use media_row;

/// Generic CRUD over one table, porting upstream's `BasicRepository<T>`.
///
/// Every repository is a `Repository<Row>` alias; table-specific queries are
/// inherent methods on the concrete alias.
#[derive(Debug)]
pub struct Repository<T> {
    pub(crate) pool: SqlitePool,
    _row: PhantomData<fn() -> T>,
}

impl<T> Clone for Repository<T> {
    fn clone(&self) -> Self {
        Repository {
            pool: self.pool.clone(),
            _row: PhantomData,
        }
    }
}

/// JSON array text of ids, for `IN (SELECT value FROM json_each(?))`.
pub(crate) fn id_array(ids: &[i32]) -> String {
    let parts: Vec<String> = ids.iter().map(i32::to_string).collect();
    format!("[{}]", parts.join(","))
}

/// `IN (…)` list of integers inlined into SQL (integers only, so safe).
pub(crate) fn int_list(ids: impl IntoIterator<Item = i32>) -> String {
    ids.into_iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

impl<T: MediaRow> Repository<T> {
    /// A repository over `pool`.
    pub fn new(pool: &SqlitePool) -> Self {
        Repository {
            pool: pool.clone(),
            _row: PhantomData,
        }
    }

    /// The pool this repository runs on.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// `SELECT <columns> FROM "T"` followed by `rest` (joins, where, order…).
    pub(crate) fn select_sql(rest: &str) -> String {
        format!(
            "SELECT {} FROM \"{}\" {rest}",
            select_list::<T>(None),
            T::TABLE
        )
    }

    /// Run a query returning whole rows of `T`.
    pub(crate) async fn fetch(&self, query: SqliteQuery<'_>) -> DbResult<Vec<T>> {
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| T::from_row(r).map_err(DbError::from))
            .collect()
    }

    /// Run `SELECT … WHERE <clause>` with `bind` applied to the query.
    pub(crate) async fn query_where<F>(&self, clause: &str, bind: F) -> DbResult<Vec<T>>
    where
        F: for<'q> FnOnce(SqliteQuery<'q>) -> SqliteQuery<'q>,
    {
        self.fetch_bulk(&format!("WHERE {clause}"), bind).await
    }

    /// The rows of `SELECT <columns> FROM "T" <rest>` (joins, where, order,
    /// limit), read as one value.
    ///
    /// sqlx's SQLite driver hands every row from its connection thread to
    /// the async task as a separate channel message (with a task wake-up
    /// and a copy of each column value), which costs more than the query
    /// itself for a few hundred rows. Here SQLite aggregates the rows into
    /// one JSON array (`json_group_array(json_array(…))`, in the order of
    /// `rest`), so a read is one message, and each row is decoded from its
    /// JSON values with the same rules as [`MediaRow::from_row`]. A BLOB
    /// value (which JSON cannot hold) is read as text, as the TEXT columns
    /// would read it.
    pub(crate) async fn fetch_bulk<F>(&self, rest: &str, bind: F) -> DbResult<Vec<T>>
    where
        F: for<'q> FnOnce(SqliteQuery<'q>) -> SqliteQuery<'q>,
    {
        let values = std::iter::once(("Id", false))
            .chain(T::COLUMNS.iter().copied().zip(T::DOCUMENTS.iter().copied()))
            .map(|(c, document)| {
                if document {
                    // Well-formed object / array documents are embedded as
                    // JSON (parsed once, by SQLite) rather than as text.
                    format!(
                        "iif(json_valid(\"{c}\") AND substr(ltrim(\"{c}\"), 1, 1) IN ('{{', '['), \
                         json(\"{c}\"), iif(typeof(\"{c}\") = 'blob', CAST(\"{c}\" AS TEXT), \"{c}\"))"
                    )
                } else {
                    format!("iif(typeof(\"{c}\") = 'blob', CAST(\"{c}\" AS TEXT), \"{c}\")")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT json_group_array(json_array({values})) FROM ({}) AS \"Rows\"",
            Self::select_sql(rest)
        );
        let text: Option<String> = bind(sqlx::query(sqlx::AssertSqlSafe(sql)))
            .fetch_one(&self.pool)
            .await?
            .try_get(0)?;
        let rows: Vec<Vec<Value>> = match text.as_deref() {
            None | Some("") => return Ok(Vec::new()),
            Some(text) => serde_json::from_str(text).map_err(|e| DbError::InvalidValue {
                column: T::TABLE,
                message: format!("unreadable bulk result: {e}"),
            })?,
        };
        rows.into_iter()
            .map(|r| T::from_json_values(r).map_err(DbError::from))
            .collect()
    }

    /// `DELETE FROM "T" WHERE <clause>`; returns rows affected.
    pub(crate) async fn delete_where<F>(&self, clause: &str, bind: F) -> DbResult<u64>
    where
        F: for<'q> FnOnce(SqliteQuery<'q>) -> SqliteQuery<'q>,
    {
        let sql = format!("DELETE FROM \"{}\" WHERE {clause}", T::TABLE);
        Ok(bind(sqlx::query(sqlx::AssertSqlSafe(sql)))
            .execute(&self.pool)
            .await?
            .rows_affected())
    }

    /// Every row (`All`).
    pub async fn all(&self) -> DbResult<Vec<T>> {
        self.fetch_bulk("", |q| q).await
    }

    /// Number of rows (`Count`).
    pub async fn count(&self) -> DbResult<i64> {
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", T::TABLE);
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await?)
    }

    /// Whether the table has any row (`HasItems`).
    pub async fn has_items(&self) -> DbResult<bool> {
        Ok(self.count().await? > 0)
    }

    /// The row with `id`, if any (`Find`).
    pub async fn find(&self, id: i32) -> DbResult<Option<T>> {
        let clause = format!("\"{}\".\"Id\" = ?", T::TABLE);
        Ok(self
            .query_where(&clause, |q| q.bind(id))
            .await?
            .into_iter()
            .next())
    }

    /// The row with `id`, or [`DbError::NotFound`] (`Get`).
    pub async fn get(&self, id: i32) -> DbResult<T> {
        self.find(id).await?.ok_or(DbError::NotFound {
            entity: T::ENTITY,
            id: i64::from(id),
        })
    }

    /// Rows with these ids. Like upstream, fails if any id is missing.
    pub async fn get_many(&self, ids: &[i32]) -> DbResult<Vec<T>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.find_many(ids).await?;
        if let Some(missing) = ids.iter().find(|id| !rows.iter().any(|r| r.id() == **id)) {
            return Err(DbError::NotFound {
                entity: T::ENTITY,
                id: i64::from(*missing),
            });
        }
        Ok(rows)
    }

    /// Rows with any of these ids; missing ids are skipped.
    pub async fn find_many(&self, ids: &[i32]) -> DbResult<Vec<T>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let clause = format!(
            "\"{}\".\"Id\" IN (SELECT value FROM json_each(?))",
            T::TABLE
        );
        let array = id_array(ids);
        self.query_where(&clause, |q| q.bind(array)).await
    }

    /// The only row, `None` if empty, an error if more than one (`SingleOrDefault`).
    pub async fn single_or_default(&self) -> DbResult<Option<T>> {
        let mut all = self.all().await?;
        match all.len() {
            0 => Ok(None),
            1 => Ok(all.pop()),
            n => Err(DbError::InvalidValue {
                column: T::TABLE,
                message: format!("expected at most one row, found {n}"),
            }),
        }
    }

    fn insert_sql() -> String {
        let columns = T::COLUMNS
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let params = vec!["?"; T::COLUMNS.len()].join(", ");
        format!("INSERT INTO \"{}\" ({columns}) VALUES ({params})", T::TABLE)
    }

    fn update_sql(columns: &[&str]) -> String {
        let sets = columns
            .iter()
            .map(|c| format!("\"{c}\" = ?"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("UPDATE \"{}\" SET {sets} WHERE \"Id\" = ?", T::TABLE)
    }

    fn check_new(row: &T) -> DbResult<()> {
        if row.id() != 0 {
            return Err(DbError::InvalidValue {
                column: T::TABLE,
                message: format!("can't insert model with existing ID {}", row.id()),
            });
        }
        Ok(())
    }

    fn check_existing(row: &T) -> DbResult<()> {
        if row.id() == 0 {
            return Err(DbError::InvalidValue {
                column: T::TABLE,
                message: "can't update model with ID 0".to_owned(),
            });
        }
        Ok(())
    }

    async fn insert_on(conn: &mut SqliteConnection, sql: &str, row: &T) -> DbResult<i32> {
        let result = row
            .bind_all(sqlx::query(sqlx::AssertSqlSafe(sql)))
            .execute(conn)
            .await?;
        i32::try_from(result.last_insert_rowid()).map_err(|_| DbError::InvalidValue {
            column: T::TABLE,
            message: format!("row id {} out of range", result.last_insert_rowid()),
        })
    }

    /// Insert a new row (its `id` must be 0) and return the new id.
    pub async fn insert(&self, row: &T) -> DbResult<i32> {
        Self::check_new(row)?;
        let mut conn = self.pool.acquire().await?;
        Self::insert_on(&mut conn, &Self::insert_sql(), row).await
    }

    /// Insert several rows in one transaction; returns their ids in order.
    pub async fn insert_many(&self, rows: &[T]) -> DbResult<Vec<i32>> {
        rows.iter().try_for_each(Self::check_new)?;
        let sql = Self::insert_sql();
        let mut tx = self.pool.begin().await?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            ids.push(Self::insert_on(&mut tx, &sql, row).await?);
        }
        tx.commit().await?;
        Ok(ids)
    }

    async fn update_on(
        conn: &mut SqliteConnection,
        sql: &str,
        columns: &[&str],
        row: &T,
    ) -> DbResult<()> {
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for column in columns {
            query = row
                .bind_named(column, query)
                .ok_or_else(|| DbError::InvalidValue {
                    column: T::TABLE,
                    message: format!("unknown column {column:?}"),
                })?;
        }
        query.bind(row.id()).execute(conn).await?;
        Ok(())
    }

    /// Write every column of an existing row (`Update`).
    pub async fn update(&self, row: &T) -> DbResult<()> {
        self.set_fields(row, T::COLUMNS).await
    }

    /// Update several rows in one transaction (`UpdateMany`).
    pub async fn update_many(&self, rows: &[T]) -> DbResult<()> {
        self.set_fields_many(rows, T::COLUMNS).await
    }

    /// Insert when `id` is 0, otherwise update; returns the id (`Upsert`).
    pub async fn upsert(&self, row: &T) -> DbResult<i32> {
        if row.id() == 0 {
            self.insert(row).await
        } else {
            self.update(row).await?;
            Ok(row.id())
        }
    }

    /// Write only the named columns (`SetFields`). Column names are upstream's.
    pub async fn set_fields(&self, row: &T, columns: &[&str]) -> DbResult<()> {
        Self::check_existing(row)?;
        let sql = Self::update_sql(columns);
        let mut conn = self.pool.acquire().await?;
        Self::update_on(&mut conn, &sql, columns, row).await
    }

    /// Write only the named columns of several rows in one transaction.
    pub async fn set_fields_many(&self, rows: &[T], columns: &[&str]) -> DbResult<()> {
        rows.iter().try_for_each(Self::check_existing)?;
        let sql = Self::update_sql(columns);
        let mut tx = self.pool.begin().await?;
        for row in rows {
            Self::update_on(&mut tx, &sql, columns, row).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete one row by id.
    pub async fn delete(&self, id: i32) -> DbResult<()> {
        self.delete_where("\"Id\" = ?", |q| q.bind(id)).await?;
        Ok(())
    }

    /// Delete rows by id (no-op for an empty list).
    pub async fn delete_many(&self, ids: &[i32]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let array = id_array(ids);
        self.delete_where("\"Id\" IN (SELECT value FROM json_each(?))", |q| {
            q.bind(array)
        })
        .await?;
        Ok(())
    }

    /// Delete every row (`Purge`); `vacuum` also runs `VACUUM`.
    pub async fn purge(&self, vacuum: bool) -> DbResult<()> {
        let sql = format!("DELETE FROM \"{}\"", T::TABLE);
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await?;
        if vacuum {
            sqlx::query("VACUUM").execute(&self.pool).await?;
        }
        Ok(())
    }

    /// Rows whose `SeriesId` is in `series_ids` are deleted.
    pub(crate) async fn delete_for_series_ids(&self, series_ids: &[i32]) -> DbResult<u64> {
        if series_ids.is_empty() {
            return Ok(0);
        }
        let array = id_array(series_ids);
        self.delete_where("\"SeriesId\" IN (SELECT value FROM json_each(?))", |q| {
            q.bind(array)
        })
        .await
    }

    /// One page of the whole table (`GetPaged` without filters).
    pub async fn get_paged(&self, spec: &PagingSpec) -> DbResult<Page<T>> {
        let tables = [SortTable::of::<T>()];
        let order = resolve_sort(spec, T::TABLE, &tables)?;
        let sql = Self::select_sql(&format!(
            "ORDER BY {} {}",
            order.clause,
            spec.limit_offset()
        ));
        let records = self.fetch(sqlx::query(sqlx::AssertSqlSafe(sql))).await?;
        let total_records = self.count().await?;
        Ok(spec.page_of(order.key, records, total_records))
    }
}

// ---------------------------------------------------------------------------
// Paging
// ---------------------------------------------------------------------------

/// Upstream `SortDirection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortDirection {
    #[default]
    Default,
    Ascending,
    Descending,
}

impl SortDirection {
    fn sql(self) -> &'static str {
        match self {
            SortDirection::Descending => "DESC",
            _ => "ASC",
        }
    }
}

/// Upstream `PagingSpec`: 1-based page, page size and an optional sort key
/// (`Column`, `Table.Column`, matched case-insensitively, e.g.
/// `episodes.airDateUtc`, `series.sortTitle`). Filters are passed as typed
/// arguments of each paged query instead of LINQ expressions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagingSpec {
    pub page: i64,
    pub page_size: i64,
    pub sort_key: Option<String>,
    pub sort_direction: SortDirection,
}

impl Default for PagingSpec {
    fn default() -> Self {
        PagingSpec {
            page: 1,
            page_size: 10,
            sort_key: None,
            sort_direction: SortDirection::Default,
        }
    }
}

impl PagingSpec {
    /// A spec for `page` of `page_size`, sorted by `sort_key`.
    pub fn new(page: i64, page_size: i64, sort_key: &str, sort_direction: SortDirection) -> Self {
        PagingSpec {
            page,
            page_size,
            sort_key: Some(sort_key.to_owned()),
            sort_direction,
        }
    }

    pub(crate) fn limit_offset(&self) -> String {
        let offset = (self.page - 1).max(0).saturating_mul(self.page_size);
        format!("LIMIT {} OFFSET {offset}", self.page_size)
    }

    pub(crate) fn page_of<R>(&self, sort_key: String, records: Vec<R>, total: i64) -> Page<R> {
        Page {
            page: self.page,
            page_size: self.page_size,
            sort_key,
            sort_direction: self.sort_direction,
            total_records: total,
            records,
        }
    }
}

/// A page of results (`PagingSpec` after the query ran).
#[derive(Debug, Clone, PartialEq)]
pub struct Page<R> {
    pub page: i64,
    pub page_size: i64,
    /// The sort key actually used (`Table.Id` when none was given).
    pub sort_key: String,
    pub sort_direction: SortDirection,
    pub total_records: i64,
    pub records: Vec<R>,
}

/// A table that may be referenced by a sort key in a query.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SortTable {
    pub name: &'static str,
    pub columns: &'static [&'static str],
}

impl SortTable {
    pub fn of<T: MediaRow>() -> Self {
        SortTable {
            name: T::TABLE,
            columns: T::COLUMNS,
        }
    }
}

pub(crate) struct ResolvedSort {
    /// `"Table"."Column" ASC|DESC`
    pub clause: String,
    /// The key as reported back (`Table.Column`).
    pub key: String,
}

/// Port of `TableMapper.GetSortKey` + the `ORDER BY` of `GetPagedRecords`.
///
/// Unlike upstream, which quotes an unknown key into the SQL verbatim, an
/// unknown table or column is rejected.
pub(crate) fn resolve_sort(
    spec: &PagingSpec,
    default_table: &'static str,
    tables: &[SortTable],
) -> DbResult<ResolvedSort> {
    let direction = spec.sort_direction.sql();
    let Some(key) = spec.sort_key.as_deref() else {
        return Ok(ResolvedSort {
            clause: format!("\"{default_table}\".\"Id\" {direction}"),
            key: format!("{default_table}.Id"),
        });
    };

    let invalid = || DbError::InvalidValue {
        column: "sortKey",
        message: format!("unsupported sort key {key:?}"),
    };

    let (table_name, column_name) = match key.split('.').collect::<Vec<_>>().as_slice() {
        [column] => (default_table, *column),
        [table, column] => (*table, *column),
        _ => return Err(invalid()),
    };
    let table = tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(table_name))
        .ok_or_else(invalid)?;
    let column = std::iter::once("Id")
        .chain(table.columns.iter().copied())
        .find(|c| c.eq_ignore_ascii_case(column_name))
        .ok_or_else(invalid)?;
    Ok(ResolvedSort {
        clause: format!("\"{}\".\"{column}\" {direction}", table.name),
        key: format!("{}.{column}", table.name),
    })
}

/// Build the `WHERE` clause from fragments (`1 = 1` style avoided).
pub(crate) fn where_clause(parts: &[String]) -> String {
    if parts.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", parts.join(" AND "))
    }
}

/// Upstream's `LIKE '%_quality_: <id>,%'` match against an indented
/// `QualityModel` document in `column` (e.g. `"EpisodeFiles"."Quality"`).
pub(crate) fn quality_like(column: &str, quality_id: i32) -> String {
    format!("{column} LIKE '%_quality_: {quality_id},%'")
}

/// Upstream's tag filter: the series has any of `tag_ids`.
pub(crate) fn series_tags_clause(tag_ids: &[i32]) -> String {
    format!(
        "EXISTS (SELECT 1 FROM json_each(\"Series\".\"Tags\") WHERE json_each.value IN ({}))",
        int_list(tag_ids.iter().copied())
    )
}

/// Left join of `QualityProfileQualityRanks` used to sort by quality.
pub(crate) fn quality_rank_join(quality_column: &str) -> String {
    format!(
        "LEFT JOIN \"QualityProfileQualityRanks\" AS \"r\" ON \"r\".\"ProfileId\" = \
         \"Series\".\"QualityProfileId\" AND \"r\".\"QualityId\" = json_extract({quality_column}, '$.quality')"
    )
}
