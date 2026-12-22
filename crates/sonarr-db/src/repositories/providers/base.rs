//! Generic CRUD over one upstream table, ported from upstream's
//! `Datastore/BasicRepository.cs`, plus the column codecs the row structs of
//! this module use.
//!
//! Every repository in this module is a [`Repository<R>`] for some row type
//! `R` implementing [`Table`]; table-specific queries are inherent methods on
//! `Repository<ThatRow>` (e.g. `Repository<IndexerRow>::find_by_name`).
//!
//! As upstream, inserts and updates bind **every** mapped column explicitly
//! (upstream's SQLite tables lost most of their `DEFAULT`s, see `SCHEMA.md`).

use std::collections::BTreeSet;
use std::io;
use std::marker::PhantomData;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use serde_json::ser::{CharEscape, Formatter, PrettyFormatter};
use serde_json::Value;
use sqlx::error::BoxDynError;
use sqlx::query::Query;
use sqlx::sqlite::{Sqlite, SqliteArguments, SqliteRow};
use sqlx::{Decode, Encode, FromRow, Row, SqlitePool, Type};

use crate::encoding::{DbBool, DbDateTime, DbTimeSpan};
use crate::error::{DbError, DbResult};

/// A runtime-checked query with positional arguments.
pub type SqliteQuery<'q> = Query<'q, Sqlite, SqliteArguments>;

/// SQLite's default host-parameter limit is far higher, but stay well below
/// the historic 999 so `IN (...)` lists always fit.
const IN_CHUNK: usize = 500;

/// A row struct mapped to one upstream table (property name = column name).
///
/// Implemented by the `table_row!` macro; the binding methods are an
/// implementation detail of [`Repository`].
pub trait Table: for<'r> FromRow<'r, SqliteRow> + Send + Unpin + Sized {
    /// Table name, e.g. `Indexers`.
    const TABLE: &'static str;
    /// Every mapped column except `Id`, in upstream's property order.
    const COLUMNS: &'static [&'static str];

    /// The row id (`0` for a row that was not inserted yet).
    fn id(&self) -> i32;
    /// Set the row id after an insert.
    fn set_id(&mut self, id: i32);
    /// Bind the value of `column` (one of [`Table::COLUMNS`]) to `query`.
    #[doc(hidden)]
    fn bind_column<'q>(&self, column: &str, query: SqliteQuery<'q>) -> SqliteQuery<'q>;

    /// `SELECT "Id", <columns> FROM "<table>"`.
    fn select_sql() -> String {
        let mut sql = String::from("SELECT \"Id\"");
        for column in Self::COLUMNS {
            sql.push_str(", \"");
            sql.push_str(column);
            sql.push('"');
        }
        sql.push_str(" FROM \"");
        sql.push_str(Self::TABLE);
        sql.push('"');
        sql
    }
}

/// Sort direction of a paged query (upstream `SortDirection`; `Default`
/// sorts ascending there).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

/// A page request (upstream `PagingSpec`, without the filter expressions,
/// which table-specific methods take as typed arguments).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagingSpec {
    /// 1-based page number; values below 1 are treated as 1.
    pub page: u32,
    pub page_size: u32,
    /// A column name (`Time`, `time`) or `Table.Column`; `None` sorts by `Id`.
    pub sort_key: Option<String>,
    pub sort_direction: SortDirection,
}

impl Default for PagingSpec {
    fn default() -> Self {
        PagingSpec {
            page: 1,
            page_size: 10,
            sort_key: None,
            sort_direction: SortDirection::Ascending,
        }
    }
}

/// One page of rows plus the total number of matching rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<R> {
    pub page: u32,
    pub page_size: u32,
    /// The column actually sorted by.
    pub sort_key: String,
    pub sort_direction: SortDirection,
    pub total_records: i64,
    pub records: Vec<R>,
}

/// CRUD over the table of row type `R` (upstream `BasicRepository<TModel>`).
pub struct Repository<R> {
    pool: SqlitePool,
    _row: PhantomData<fn() -> R>,
}

impl<R> Clone for Repository<R> {
    fn clone(&self) -> Self {
        Repository {
            pool: self.pool.clone(),
            _row: PhantomData,
        }
    }
}

impl<R> std::fmt::Debug for Repository<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repository").finish_non_exhaustive()
    }
}

fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n {
        if i > 0 {
            s.push_str(", ");
        }
        s.push('?');
    }
    s
}

fn id_error(message: impl Into<String>) -> DbError {
    DbError::InvalidValue {
        column: "Id",
        message: message.into(),
    }
}

impl<R: Table> Repository<R> {
    /// A repository over `pool` (the pool is reference-counted; this clones
    /// the handle).
    pub fn new(pool: &SqlitePool) -> Self {
        Repository {
            pool: pool.clone(),
            _row: PhantomData,
        }
    }

    /// The underlying pool.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Rows matching `where_sql` (an SQL fragment after `WHERE`, with `?`
    /// placeholders bound by `bind`), in `order_sql` order.
    pub(crate) async fn query_where<F>(
        &self,
        where_sql: &str,
        order_sql: &str,
        bind: F,
    ) -> DbResult<Vec<R>>
    where
        F: for<'q> FnOnce(
            sqlx::query::QueryAs<'q, Sqlite, R, SqliteArguments>,
        ) -> sqlx::query::QueryAs<'q, Sqlite, R, SqliteArguments>,
    {
        let mut sql = R::select_sql();
        if !where_sql.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(where_sql);
        }
        if !order_sql.is_empty() {
            sql.push_str(" ORDER BY ");
            sql.push_str(order_sql);
        }
        let query = bind(sqlx::query_as::<_, R>(sqlx::AssertSqlSafe(sql)));
        Ok(query.fetch_all(&self.pool).await?)
    }

    /// Every row, by id (upstream `All`).
    pub async fn all(&self) -> DbResult<Vec<R>> {
        self.query_where("", "\"Id\" ASC", |q| q).await
    }

    /// Number of rows (upstream `Count`).
    pub async fn count(&self) -> DbResult<i64> {
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", R::TABLE);
        Ok(sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await?)
    }

    /// Whether the table has any rows (upstream `HasItems`).
    pub async fn has_items(&self) -> DbResult<bool> {
        Ok(self.count().await? > 0)
    }

    /// The row with `id`, if any (upstream `Find`).
    pub async fn find(&self, id: i32) -> DbResult<Option<R>> {
        Ok(self
            .query_where("\"Id\" = ?", "", |q| q.bind(id))
            .await?
            .into_iter()
            .next())
    }

    /// The row with `id`; [`DbError::NotFound`] if missing (upstream `Get`).
    pub async fn get(&self, id: i32) -> DbResult<R> {
        self.find(id).await?.ok_or(DbError::NotFound {
            entity: R::TABLE,
            id: i64::from(id),
        })
    }

    /// The rows with these ids; [`DbError::NotFound`] naming the first
    /// missing id unless all exist (upstream `Get(IEnumerable<int>)`).
    pub async fn get_many(&self, ids: &[i32]) -> DbResult<Vec<R>> {
        let wanted: BTreeSet<i32> = ids.iter().copied().collect();
        let rows = self.find_many(ids).await?;
        if rows.len() != wanted.len() {
            let found: BTreeSet<i32> = rows.iter().map(Table::id).collect();
            let missing = wanted
                .difference(&found)
                .next()
                .copied()
                .unwrap_or_default();
            return Err(DbError::NotFound {
                entity: R::TABLE,
                id: i64::from(missing),
            });
        }
        Ok(rows)
    }

    /// The rows with these ids that exist, by id.
    pub async fn find_many(&self, ids: &[i32]) -> DbResult<Vec<R>> {
        self.find_by_int_column("Id", ids).await
    }

    /// Rows whose integer `column` is one of `values`, ordered by id.
    pub(crate) async fn find_by_int_column(
        &self,
        column: &'static str,
        values: &[i32],
    ) -> DbResult<Vec<R>> {
        let mut rows = Vec::new();
        for chunk in values.chunks(IN_CHUNK) {
            let where_sql = format!("\"{column}\" IN ({})", placeholders(chunk.len()));
            let mut found = self
                .query_where(&where_sql, "\"Id\" ASC", |mut q| {
                    for value in chunk {
                        q = q.bind(*value);
                    }
                    q
                })
                .await?;
            rows.append(&mut found);
        }
        if values.len() > IN_CHUNK {
            rows.sort_by_key(Table::id);
            rows.dedup_by_key(|r| r.id());
        }
        Ok(rows)
    }

    /// The only row, `None` if the table is empty, an error if there are
    /// several (upstream `SingleOrDefault`).
    pub async fn single_or_default(&self) -> DbResult<Option<R>> {
        let mut rows = self.all().await?;
        if rows.len() > 1 {
            return Err(id_error(format!(
                "expected at most one row in {}, found {}",
                R::TABLE,
                rows.len()
            )));
        }
        Ok(rows.pop())
    }

    fn insert_sql() -> String {
        let columns: Vec<String> = R::COLUMNS.iter().map(|c| format!("\"{c}\"")).collect();
        format!(
            "INSERT INTO \"{}\" ({}) VALUES ({})",
            R::TABLE,
            columns.join(", "),
            placeholders(R::COLUMNS.len())
        )
    }

    fn update_sql(columns: &[&str]) -> String {
        let sets: Vec<String> = columns.iter().map(|c| format!("\"{c}\" = ?")).collect();
        format!(
            "UPDATE \"{}\" SET {} WHERE \"Id\" = ?",
            R::TABLE,
            sets.join(", ")
        )
    }

    fn bind_all<'q>(row: &R, columns: &[&str], mut query: SqliteQuery<'q>) -> SqliteQuery<'q> {
        for column in columns {
            query = row.bind_column(column, query);
        }
        query
    }

    /// Canonical column names for `columns`, rejecting unknown ones and `Id`.
    fn checked_columns(columns: &[&str]) -> DbResult<Vec<&'static str>> {
        columns
            .iter()
            .map(|wanted| {
                R::COLUMNS
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(wanted))
                    .copied()
                    .ok_or_else(|| DbError::InvalidValue {
                        column: R::TABLE,
                        message: format!("{wanted:?} is not an updatable column"),
                    })
            })
            .collect()
    }

    /// Insert `row` (whose id must be 0), set its id and return it
    /// (upstream `Insert`).
    pub async fn insert(&self, row: &mut R) -> DbResult<i32> {
        if row.id() != 0 {
            return Err(id_error(format!(
                "can't insert a {} row with existing id {}",
                R::TABLE,
                row.id()
            )));
        }
        let sql = Self::insert_sql();
        let query = Self::bind_all(row, R::COLUMNS, sqlx::query(sqlx::AssertSqlSafe(sql)));
        let result = query.execute(&self.pool).await?;
        let id = i32::try_from(result.last_insert_rowid())
            .map_err(|_| id_error("row id out of range"))?;
        row.set_id(id);
        Ok(id)
    }

    /// Insert several rows in one transaction (upstream `InsertMany`).
    pub async fn insert_many(&self, rows: &mut [R]) -> DbResult<()> {
        if rows.iter().any(|r| r.id() != 0) {
            return Err(id_error("can't insert rows with an existing id"));
        }
        let sql = Self::insert_sql();
        let mut tx = self.pool.begin().await?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows.iter() {
            let query = Self::bind_all(
                row,
                R::COLUMNS,
                sqlx::query(sqlx::AssertSqlSafe(sql.as_str())),
            );
            let result = query.execute(&mut *tx).await?;
            ids.push(
                i32::try_from(result.last_insert_rowid())
                    .map_err(|_| id_error("row id out of range"))?,
            );
        }
        tx.commit().await?;
        for (row, id) in rows.iter_mut().zip(ids) {
            row.set_id(id);
        }
        Ok(())
    }

    /// Write every column of `row` (id must not be 0; upstream `Update`).
    pub async fn update(&self, row: &R) -> DbResult<()> {
        self.set_fields_inner(std::slice::from_ref(row), R::COLUMNS)
            .await
    }

    /// Update several rows in one transaction (upstream `UpdateMany`).
    pub async fn update_many(&self, rows: &[R]) -> DbResult<()> {
        self.set_fields_inner(rows, R::COLUMNS).await
    }

    /// Insert `row` when its id is 0, otherwise update it (upstream `Upsert`).
    pub async fn upsert(&self, row: &mut R) -> DbResult<i32> {
        if row.id() == 0 {
            self.insert(row).await
        } else {
            self.update(row).await?;
            Ok(row.id())
        }
    }

    /// Write only `columns` of `row` (upstream `SetFields`). Column names
    /// match case-insensitively; unknown names are an error.
    pub async fn set_fields(&self, row: &R, columns: &[&str]) -> DbResult<()> {
        let columns = Self::checked_columns(columns)?;
        self.set_fields_inner(std::slice::from_ref(row), &columns)
            .await
    }

    /// Write only `columns` of several rows in one transaction.
    pub async fn set_fields_many(&self, rows: &[R], columns: &[&str]) -> DbResult<()> {
        let columns = Self::checked_columns(columns)?;
        self.set_fields_inner(rows, &columns).await
    }

    async fn set_fields_inner(&self, rows: &[R], columns: &[&str]) -> DbResult<()> {
        if rows.iter().any(|r| r.id() == 0) {
            return Err(id_error(format!(
                "can't update a {} row without an id",
                R::TABLE
            )));
        }
        if rows.is_empty() || columns.is_empty() {
            return Ok(());
        }
        let sql = Self::update_sql(columns);
        let mut tx = self.pool.begin().await?;
        for row in rows {
            let query =
                Self::bind_all(row, columns, sqlx::query(sqlx::AssertSqlSafe(sql.as_str())))
                    .bind(row.id());
            query.execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete the row with `id` (upstream `Delete`).
    pub async fn delete(&self, id: i32) -> DbResult<()> {
        self.delete_many(&[id]).await
    }

    /// Delete the rows with these ids (upstream `DeleteMany`).
    pub async fn delete_many(&self, ids: &[i32]) -> DbResult<()> {
        self.delete_by_int_column("Id", ids).await?;
        Ok(())
    }

    /// Delete rows whose integer `column` is one of `values`; returns the
    /// number of deleted rows.
    pub(crate) async fn delete_by_int_column(
        &self,
        column: &'static str,
        values: &[i32],
    ) -> DbResult<u64> {
        let mut deleted = 0;
        for chunk in values.chunks(IN_CHUNK) {
            let sql = format!(
                "DELETE FROM \"{}\" WHERE \"{column}\" IN ({})",
                R::TABLE,
                placeholders(chunk.len())
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for value in chunk {
                query = query.bind(*value);
            }
            deleted += query.execute(&self.pool).await?.rows_affected();
        }
        Ok(deleted)
    }

    /// Delete every row, optionally followed by `VACUUM` (upstream `Purge`).
    pub async fn purge(&self, vacuum: bool) -> DbResult<()> {
        let sql = format!("DELETE FROM \"{}\"", R::TABLE);
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await?;
        if vacuum {
            self.vacuum().await?;
        }
        Ok(())
    }

    /// `VACUUM` the database.
    pub async fn vacuum(&self) -> DbResult<()> {
        sqlx::query("VACUUM").execute(&self.pool).await?;
        Ok(())
    }

    /// Canonical sort column for a paging sort key: `Id`, a column, or
    /// `Table.Column`, matched case-insensitively.
    fn sort_column(key: Option<&str>) -> DbResult<&'static str> {
        let Some(key) = key else {
            return Ok("Id");
        };
        let column = match key.split_once('.') {
            Some((table, column)) if table.trim_matches('"').eq_ignore_ascii_case(R::TABLE) => {
                column
            }
            Some(_) => {
                return Err(DbError::InvalidValue {
                    column: R::TABLE,
                    message: format!("invalid sort key {key:?}"),
                })
            }
            None => key,
        };
        let column = column.trim_matches('"');
        std::iter::once(&"Id")
            .chain(R::COLUMNS.iter())
            .find(|c| c.eq_ignore_ascii_case(column))
            .copied()
            .ok_or_else(|| DbError::InvalidValue {
                column: R::TABLE,
                message: format!("invalid sort key {key:?}"),
            })
    }

    /// One page of all rows (upstream `GetPaged` without filters).
    pub async fn get_paged(&self, spec: &PagingSpec) -> DbResult<Page<R>> {
        self.paged_where(spec, "", &[]).await
    }

    /// One page of the rows matching `where_sql`, whose `?` placeholders
    /// are bound to the text values `args`.
    pub(crate) async fn paged_where(
        &self,
        spec: &PagingSpec,
        where_sql: &str,
        args: &[&str],
    ) -> DbResult<Page<R>> {
        let sort_key = Self::sort_column(spec.sort_key.as_deref())?;
        let direction = match spec.sort_direction {
            SortDirection::Ascending => "ASC",
            SortDirection::Descending => "DESC",
        };
        let offset = i64::from(spec.page.max(1) - 1) * i64::from(spec.page_size);
        let mut sql = R::select_sql();
        let mut count_sql = format!("SELECT COUNT(*) FROM \"{}\"", R::TABLE);
        if !where_sql.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(where_sql);
            count_sql.push_str(" WHERE ");
            count_sql.push_str(where_sql);
        }
        sql.push_str(&format!(
            " ORDER BY \"{}\".\"{sort_key}\" {direction} LIMIT ? OFFSET ?",
            R::TABLE
        ));

        let mut query = sqlx::query_as::<_, R>(sqlx::AssertSqlSafe(sql));
        let mut count = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(count_sql));
        for arg in args {
            query = query.bind(arg.to_string());
            count = count.bind(arg.to_string());
        }
        let records = query
            .bind(i64::from(spec.page_size))
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
        let total_records = count.fetch_one(&self.pool).await?;
        Ok(Page {
            page: spec.page,
            page_size: spec.page_size,
            sort_key: sort_key.to_owned(),
            sort_direction: spec.sort_direction,
            total_records,
            records,
        })
    }
}

/// Decode one column of `row` through codec `C`.
pub(crate) fn decode_column<C: Codec<T>, T>(row: &SqliteRow, column: &str) -> sqlx::Result<T> {
    let raw: C::Db = row.try_get(column)?;
    C::decode(raw).map_err(|source| sqlx::Error::ColumnDecode {
        index: column.to_owned(),
        source,
    })
}

/// Maps a Rust field type to the type bound to / read from SQLite.
pub(crate) trait Codec<T> {
    type Db: for<'q> Encode<'q, Sqlite> + for<'r> Decode<'r, Sqlite> + Type<Sqlite> + Send + 'static;
    fn encode(value: &T) -> Self::Db;
    fn decode(raw: Self::Db) -> Result<T, BoxDynError>;
}

/// The value as is (`i32`, `i64`, `String`, `Option<_>` of those).
pub(crate) struct Plain;

impl<T> Codec<T> for Plain
where
    T: Clone
        + for<'q> Encode<'q, Sqlite>
        + for<'r> Decode<'r, Sqlite>
        + Type<Sqlite>
        + Send
        + 'static,
{
    type Db = T;
    fn encode(value: &T) -> T {
        value.clone()
    }
    fn decode(raw: T) -> Result<T, BoxDynError> {
        Ok(raw)
    }
}

/// `bool` as 0/1, reading text booleans too ([`DbBool`]).
pub(crate) struct Bool;

impl Codec<bool> for Bool {
    type Db = DbBool;
    fn encode(value: &bool) -> DbBool {
        DbBool(*value)
    }
    fn decode(raw: DbBool) -> Result<bool, BoxDynError> {
        Ok(raw.0)
    }
}

/// C# `bool` in a nullable column: NULL reads as `false` (Dapper leaves the
/// property at its default), always written as 0/1.
pub(crate) struct BoolOrFalse;

impl Codec<bool> for BoolOrFalse {
    type Db = Option<DbBool>;
    fn encode(value: &bool) -> Option<DbBool> {
        Some(DbBool(*value))
    }
    fn decode(raw: Option<DbBool>) -> Result<bool, BoxDynError> {
        Ok(raw.is_some_and(|b| b.0))
    }
}

/// C# `int` in a nullable column: NULL reads as 0.
pub(crate) struct IntOrZero;

impl Codec<i32> for IntOrZero {
    type Db = Option<i32>;
    fn encode(value: &i32) -> Option<i32> {
        Some(*value)
    }
    fn decode(raw: Option<i32>) -> Result<i32, BoxDynError> {
        Ok(raw.unwrap_or_default())
    }
}

/// `DateTime` column ([`DbDateTime`]).
pub(crate) struct Utc_;

impl Codec<DateTime<Utc>> for Utc_ {
    type Db = DbDateTime;
    fn encode(value: &DateTime<Utc>) -> DbDateTime {
        DbDateTime(*value)
    }
    fn decode(raw: DbDateTime) -> Result<DateTime<Utc>, BoxDynError> {
        Ok(raw.0)
    }
}

/// Nullable `DateTime` column.
pub(crate) struct UtcOpt;

impl Codec<Option<DateTime<Utc>>> for UtcOpt {
    type Db = Option<DbDateTime>;
    fn encode(value: &Option<DateTime<Utc>>) -> Option<DbDateTime> {
        value.map(DbDateTime)
    }
    fn decode(raw: Option<DbDateTime>) -> Result<Option<DateTime<Utc>>, BoxDynError> {
        Ok(raw.map(|d| d.0))
    }
}

/// Nullable `TimeSpan` column ([`DbTimeSpan`]).
pub(crate) struct SpanOpt;

impl Codec<Option<TimeDelta>> for SpanOpt {
    type Db = Option<DbTimeSpan>;
    fn encode(value: &Option<TimeDelta>) -> Option<DbTimeSpan> {
        value.map(DbTimeSpan)
    }
    fn decode(raw: Option<DbTimeSpan>) -> Result<Option<TimeDelta>, BoxDynError> {
        Ok(raw.map(|d| d.0))
    }
}

/// `HashSet<int>` tags: indented JSON array; NULL or blank reads as empty
/// (upstream's constructor initialises `Tags` and Dapper skips NULL).
pub(crate) struct Tags;

impl Codec<BTreeSet<i32>> for Tags {
    type Db = Option<String>;
    fn encode(value: &BTreeSet<i32>) -> Option<String> {
        Some(to_upstream_json(value))
    }
    fn decode(raw: Option<String>) -> Result<BTreeSet<i32>, BoxDynError> {
        match raw {
            Some(text) if !text.trim().is_empty() => Ok(serde_json::from_str(&text)?),
            _ => Ok(BTreeSet::new()),
        }
    }
}

/// A JSON document in a nullable column: `Value::Null` <-> SQL NULL; blank
/// text reads as `Null`.
pub(crate) struct JsonNullable;

impl Codec<Value> for JsonNullable {
    type Db = Option<String>;
    fn encode(value: &Value) -> Option<String> {
        match value {
            Value::Null => None,
            other => Some(to_upstream_json(other)),
        }
    }
    fn decode(raw: Option<String>) -> Result<Value, BoxDynError> {
        match raw {
            Some(text) if !text.trim().is_empty() => Ok(serde_json::from_str(&text)?),
            _ => Ok(Value::Null),
        }
    }
}

/// A JSON document in a `NOT NULL` column: `Value::Null` is written as `{}`
/// (what upstream writes for `NullConfig`); NULL or blank reads as `Null`.
pub(crate) struct JsonRequired;

impl Codec<Value> for JsonRequired {
    type Db = Option<String>;
    fn encode(value: &Value) -> Option<String> {
        match value {
            Value::Null => Some("{}".to_owned()),
            other => Some(to_upstream_json(other)),
        }
    }
    fn decode(raw: Option<String>) -> Result<Value, BoxDynError> {
        JsonNullable::decode(raw)
    }
}

/// An optional JSON document: `None` <-> SQL NULL.
pub(crate) struct JsonOpt;

impl Codec<Option<Value>> for JsonOpt {
    type Db = Option<String>;
    fn encode(value: &Option<Value>) -> Option<String> {
        value.as_ref().map(to_upstream_json)
    }
    fn decode(raw: Option<String>) -> Result<Option<Value>, BoxDynError> {
        match raw {
            Some(text) if !text.trim().is_empty() => Ok(Some(serde_json::from_str(&text)?)),
            _ => Ok(None),
        }
    }
}

/// Serialise like upstream's `EmbeddedDocumentConverter`: System.Text.Json
/// with `WriteIndented` (two spaces, `"key": value`, LF line breaks as on
/// Linux) and the default `JavaScriptEncoder`, which escapes `"` as `\u0022`,
/// the HTML-sensitive characters `< > & ' + \``, DEL and every non-ASCII
/// character as `\uXXXX` (upper-case hex, UTF-16 surrogate pairs).
///
/// Serialising a `serde_json::Value` or plain data cannot fail; on the
/// impossible error path this falls back to `null`.
pub fn to_upstream_json<T: Serialize + ?Sized>(value: &T) -> String {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, StjFormatter::new());
    if value.serialize(&mut serializer).is_err() {
        return "null".to_owned();
    }
    String::from_utf8(out).unwrap_or_else(|_| "null".to_owned())
}

/// `serde_json` formatter producing System.Text.Json's indented layout and
/// default escaping.
struct StjFormatter {
    pretty: PrettyFormatter<'static>,
}

impl StjFormatter {
    fn new() -> Self {
        StjFormatter {
            pretty: PrettyFormatter::with_indent(b"  "),
        }
    }
}

fn write_unicode_escape<W: ?Sized + io::Write>(writer: &mut W, unit: u16) -> io::Result<()> {
    write!(writer, "\\u{unit:04X}")
}

impl Formatter for StjFormatter {
    fn begin_array<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.begin_array(w)
    }
    fn end_array<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.end_array(w)
    }
    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        w: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.pretty.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.end_array_value(w)
    }
    fn begin_object<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.begin_object(w)
    }
    fn end_object<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.end_object(w)
    }
    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        w: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.pretty.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.pretty.end_object_value(w)
    }

    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        let mut start = 0;
        for (i, ch) in fragment.char_indices() {
            let escape =
                !ch.is_ascii() || matches!(ch, '<' | '>' | '&' | '\'' | '+' | '`' | '\u{7f}');
            if escape {
                writer.write_all(&fragment.as_bytes()[start..i])?;
                let mut units = [0u16; 2];
                for unit in ch.encode_utf16(&mut units) {
                    write_unicode_escape(writer, *unit)?;
                }
                start = i + ch.len_utf8();
            }
        }
        writer.write_all(&fragment.as_bytes()[start..])
    }

    fn write_char_escape<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        char_escape: CharEscape,
    ) -> io::Result<()> {
        match char_escape {
            CharEscape::Quote => write_unicode_escape(writer, 0x22),
            CharEscape::ReverseSolidus => writer.write_all(b"\\\\"),
            CharEscape::Solidus => writer.write_all(b"/"),
            CharEscape::Backspace => writer.write_all(b"\\b"),
            CharEscape::FormFeed => writer.write_all(b"\\f"),
            CharEscape::LineFeed => writer.write_all(b"\\n"),
            CharEscape::CarriageReturn => writer.write_all(b"\\r"),
            CharEscape::Tab => writer.write_all(b"\\t"),
            CharEscape::AsciiControl(byte) => write_unicode_escape(writer, u16::from(byte)),
        }
    }
}

/// Implements [`Table`] and `FromRow` for a row struct with an `id: i32`
/// field: `table_row!(Row, "Table", { field: "Column" => Codec, ... });`.
macro_rules! table_row {
    ($row:ty, $table:literal, { $($field:ident : $column:literal => $codec:ty),+ $(,)? }) => {
        impl $crate::repositories::providers::base::Table for $row {
            const TABLE: &'static str = $table;
            const COLUMNS: &'static [&'static str] = &[$($column),+];

            fn id(&self) -> i32 {
                self.id
            }

            fn set_id(&mut self, id: i32) {
                self.id = id;
            }

            fn bind_column<'q>(
                &self,
                column: &str,
                query: $crate::repositories::providers::base::SqliteQuery<'q>,
            ) -> $crate::repositories::providers::base::SqliteQuery<'q> {
                match column {
                    $($column => query.bind(
                        <$codec as $crate::repositories::providers::base::Codec<_>>::encode(&self.$field)
                    ),)+
                    _ => query,
                }
            }
        }

        impl<'r> ::sqlx::FromRow<'r, ::sqlx::sqlite::SqliteRow> for $row {
            fn from_row(row: &'r ::sqlx::sqlite::SqliteRow) -> ::sqlx::Result<Self> {
                Ok(Self {
                    id: ::sqlx::Row::try_get(row, "Id")?,
                    $($field: $crate::repositories::providers::base::decode_column::<$codec, _>(row, $column)?,)+
                })
            }
        }
    };
}

pub(crate) use table_row;
