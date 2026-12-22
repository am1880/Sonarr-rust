//! Generic CRUD over one upstream table, porting `Datastore/BasicRepository.cs`.
//!
//! A table is described by an [`Entity`]: its name, its non-`Id` columns in
//! upstream's model property order, and how a row struct converts to bound
//! values and back. [`Repository<E>`] then provides upstream's
//! `IBasicRepository<T>` operations. Like upstream, every insert and update
//! binds **every** mapped column explicitly (the schema's `DEFAULT`s are not
//! relied on).
//!
//! Differences from upstream, all deliberate:
//!
//! * `all()` returns rows ordered by `Id` (upstream leaves the order to
//!   SQLite, which is rowid order for these tables anyway).
//! * `update`/`set_fields` of a row that does not exist return
//!   [`DbError::NotFound`] instead of silently doing nothing.
//! * `get_many` with missing ids returns [`DbError::NotFound`] for the first
//!   missing id (upstream throws `ApplicationException`).

use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

use serde::de::DeserializeOwned;
use serde::Serialize;
use sqlx::query::Query;
use sqlx::sqlite::{Sqlite, SqliteArguments, SqliteConnection, SqlitePool, SqliteRow};
use sqlx::{Decode, Row, Type};

use crate::encoding::{from_db_json, to_db_json, DbBool, StringList};
use crate::error::{DbError, DbResult};

/// SQLite limits the number of bound parameters per statement; stay well
/// below the historical default of 999.
const MAX_IDS_PER_STATEMENT: usize = 500;

/// A value bound to one column of an insert or update.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    /// SQL NULL.
    Null,
    /// INTEGER (ints, longs, bools as 0/1, enum values).
    Integer(i64),
    /// REAL (upstream `double` columns, declared `NUMERIC`).
    Real(f64),
    /// TEXT (strings, JSON documents, date-times).
    Text(String),
}

impl From<i32> for SqlValue {
    fn from(value: i32) -> Self {
        SqlValue::Integer(i64::from(value))
    }
}

impl From<i64> for SqlValue {
    fn from(value: i64) -> Self {
        SqlValue::Integer(value)
    }
}

impl From<bool> for SqlValue {
    fn from(value: bool) -> Self {
        SqlValue::Integer(i64::from(value))
    }
}

impl From<f64> for SqlValue {
    fn from(value: f64) -> Self {
        SqlValue::Real(value)
    }
}

impl From<String> for SqlValue {
    fn from(value: String) -> Self {
        SqlValue::Text(value)
    }
}

impl From<&str> for SqlValue {
    fn from(value: &str) -> Self {
        SqlValue::Text(value.to_owned())
    }
}

impl From<&String> for SqlValue {
    fn from(value: &String) -> Self {
        SqlValue::Text(value.clone())
    }
}

impl<T: Into<SqlValue>> From<Option<T>> for SqlValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(SqlValue::Null, Into::into)
    }
}

/// Serialise an embedded document for a TEXT column, as upstream's
/// `EmbeddedDocumentConverter` writes it (indented camelCase JSON).
pub fn json_value<T: Serialize + ?Sized>(value: &T, column: &'static str) -> DbResult<SqlValue> {
    to_db_json(value, column).map(SqlValue::Text)
}

/// One upstream table and the row struct that maps it.
pub trait Entity: Sized + Send + Unpin + 'static {
    /// Table name, e.g. `"Tags"`.
    const TABLE: &'static str;
    /// Every mapped column except `Id`, in upstream's model property order.
    const COLUMNS: &'static [&'static str];

    /// The row id (`0` for a row that has not been inserted).
    fn id(&self) -> i32;
    /// Set the row id after an insert.
    fn set_id(&mut self, id: i32);
    /// Values for [`Self::COLUMNS`], in the same order.
    fn to_values(&self) -> DbResult<Vec<SqlValue>>;
    /// Decode a row selected with `"Id"` and every column in [`Self::COLUMNS`].
    fn from_row(row: &SqliteRow) -> DbResult<Self>;
}

/// Upstream's `BasicRepository<T>` for one table.
pub struct Repository<E> {
    pool: SqlitePool,
    _entity: PhantomData<fn() -> E>,
}

impl<E> Clone for Repository<E> {
    fn clone(&self) -> Self {
        Repository {
            pool: self.pool.clone(),
            _entity: PhantomData,
        }
    }
}

impl<E: Entity> fmt::Debug for Repository<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Repository")
            .field("table", &E::TABLE)
            .finish()
    }
}

impl<E: Entity> Repository<E> {
    /// A repository over `pool` (cheap: the pool is reference-counted).
    pub fn new(pool: &SqlitePool) -> Self {
        Repository {
            pool: pool.clone(),
            _entity: PhantomData,
        }
    }

    /// The underlying pool.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Every row, ordered by `Id`.
    pub async fn all(&self) -> DbResult<Vec<E>> {
        self.fetch_where("1 = 1 ORDER BY \"Id\"", Vec::new()).await
    }

    /// Number of rows.
    pub async fn count(&self) -> DbResult<i64> {
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", E::TABLE);
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await?)
    }

    /// Whether the table has any row.
    pub async fn has_items(&self) -> DbResult<bool> {
        Ok(self.count().await? > 0)
    }

    /// The row with `id`, if any.
    pub async fn find(&self, id: i32) -> DbResult<Option<E>> {
        let mut rows = self
            .fetch_where("\"Id\" = ?", vec![SqlValue::from(id)])
            .await?;
        Ok(rows.pop())
    }

    /// The row with `id`, or [`DbError::NotFound`].
    pub async fn get(&self, id: i32) -> DbResult<E> {
        self.find(id).await?.ok_or(DbError::NotFound {
            entity: E::TABLE,
            id: i64::from(id),
        })
    }

    /// The rows with these ids (ordered by `Id`). Every id must exist,
    /// otherwise [`DbError::NotFound`] names the first missing one.
    pub async fn get_many(&self, ids: &[i32]) -> DbResult<Vec<E>> {
        let wanted: BTreeSet<i32> = ids.iter().copied().collect();
        let mut rows = Vec::with_capacity(wanted.len());
        let wanted_list: Vec<i32> = wanted.iter().copied().collect();
        for chunk in wanted_list.chunks(MAX_IDS_PER_STATEMENT) {
            let clause = format!("\"Id\" IN ({}) ORDER BY \"Id\"", placeholders(chunk.len()));
            let binds = chunk.iter().map(|id| SqlValue::from(*id)).collect();
            rows.extend(self.fetch_where(&clause, binds).await?);
        }
        let found: BTreeSet<i32> = rows.iter().map(Entity::id).collect();
        if let Some(missing) = wanted.difference(&found).next() {
            return Err(DbError::NotFound {
                entity: E::TABLE,
                id: i64::from(*missing),
            });
        }
        Ok(rows)
    }

    /// The only row, `None` when empty; an error when there are several
    /// (upstream `SingleOrDefault`).
    pub async fn single_or_default(&self) -> DbResult<Option<E>> {
        let mut rows = self.all().await?;
        if rows.len() > 1 {
            return Err(DbError::InvalidValue {
                column: E::TABLE,
                message: format!("expected at most one row but found {}", rows.len()),
            });
        }
        Ok(rows.pop())
    }

    /// Insert a new row (its id must be 0) and return it with its new id.
    pub async fn insert(&self, row: E) -> DbResult<E> {
        let mut conn = self.pool.acquire().await?;
        insert_on(&mut conn, row).await
    }

    /// Insert several new rows in one transaction.
    pub async fn insert_many(&self, rows: Vec<E>) -> DbResult<Vec<E>> {
        if let Some(row) = rows.iter().find(|r| r.id() != 0) {
            return Err(existing_id_error::<E>(row.id()));
        }
        let mut tx = self.pool.begin().await?;
        let mut inserted = Vec::with_capacity(rows.len());
        for row in rows {
            inserted.push(insert_on(&mut tx, row).await?);
        }
        tx.commit().await?;
        Ok(inserted)
    }

    /// Seeding helper: insert `rows` (in one transaction) only when the
    /// table is empty. Returns the inserted rows, empty when the table
    /// already had data. The default values themselves come from the caller.
    pub async fn insert_many_if_empty(&self, rows: Vec<E>) -> DbResult<Vec<E>> {
        if let Some(row) = rows.iter().find(|r| r.id() != 0) {
            return Err(existing_id_error::<E>(row.id()));
        }
        let mut tx = self.pool.begin().await?;
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", E::TABLE);
        let existing: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&mut *tx)
            .await?;
        if existing > 0 {
            return Ok(Vec::new());
        }
        let mut inserted = Vec::with_capacity(rows.len());
        for row in rows {
            inserted.push(insert_on(&mut tx, row).await?);
        }
        tx.commit().await?;
        Ok(inserted)
    }

    /// Write every column of an existing row.
    pub async fn update(&self, row: &E) -> DbResult<()> {
        let mut conn = self.pool.acquire().await?;
        update_on(&mut conn, row, E::COLUMNS).await
    }

    /// Update several rows in one transaction.
    pub async fn update_many(&self, rows: &[E]) -> DbResult<()> {
        self.set_fields_many(rows, E::COLUMNS).await
    }

    /// Insert when the id is 0, otherwise update. Returns the stored row.
    pub async fn upsert(&self, row: E) -> DbResult<E> {
        if row.id() == 0 {
            self.insert(row).await
        } else {
            self.update(&row).await?;
            Ok(row)
        }
    }

    /// Write only the named columns of an existing row (upstream `SetFields`).
    pub async fn set_fields(&self, row: &E, columns: &[&str]) -> DbResult<()> {
        let mut conn = self.pool.acquire().await?;
        update_on(&mut conn, row, columns).await
    }

    /// Write only the named columns of several rows in one transaction.
    pub async fn set_fields_many(&self, rows: &[E], columns: &[&str]) -> DbResult<()> {
        if let Some(row) = rows.iter().find(|r| r.id() == 0) {
            return Err(zero_id_error::<E>(row.id()));
        }
        let mut tx = self.pool.begin().await?;
        for row in rows {
            update_on(&mut tx, row, columns).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete the row with `id` (no error when it does not exist).
    pub async fn delete(&self, id: i32) -> DbResult<()> {
        let sql = format!("DELETE FROM \"{}\" WHERE \"Id\" = ?", E::TABLE);
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Delete the rows with these ids.
    pub async fn delete_many(&self, ids: &[i32]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for chunk in ids.chunks(MAX_IDS_PER_STATEMENT) {
            let sql = format!(
                "DELETE FROM \"{}\" WHERE \"Id\" IN ({})",
                E::TABLE,
                placeholders(chunk.len())
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for id in chunk {
                query = query.bind(*id);
            }
            query.execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Delete every row (upstream `Purge`, without the optional vacuum).
    pub async fn purge(&self) -> DbResult<()> {
        let sql = format!("DELETE FROM \"{}\"", E::TABLE);
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Rows matching a raw `WHERE` clause (which may carry an `ORDER BY`),
    /// with positional `?` parameters.
    pub(super) async fn fetch_where(&self, clause: &str, binds: Vec<SqlValue>) -> DbResult<Vec<E>> {
        let mut conn = self.pool.acquire().await?;
        fetch_where_on(&mut conn, clause, binds).await
    }
}

/// `SELECT "Id", <columns> FROM "<table>"`.
pub(super) fn select_sql<E: Entity>() -> String {
    let columns: Vec<String> = std::iter::once("Id")
        .chain(E::COLUMNS.iter().copied())
        .map(|c| format!("\"{c}\""))
        .collect();
    format!("SELECT {} FROM \"{}\"", columns.join(", "), E::TABLE)
}

pub(super) async fn fetch_where_on<E: Entity>(
    conn: &mut SqliteConnection,
    clause: &str,
    binds: Vec<SqlValue>,
) -> DbResult<Vec<E>> {
    let sql = format!("{} WHERE {}", select_sql::<E>(), clause);
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in binds {
        query = bind_value(query, value);
    }
    let rows = query.fetch_all(&mut *conn).await?;
    rows.iter().map(E::from_row).collect()
}

pub(super) async fn insert_on<E: Entity>(conn: &mut SqliteConnection, mut row: E) -> DbResult<E> {
    if row.id() != 0 {
        return Err(existing_id_error::<E>(row.id()));
    }
    let values = row.to_values()?;
    check_value_count::<E>(&values)?;
    let columns: Vec<String> = E::COLUMNS.iter().map(|c| format!("\"{c}\"")).collect();
    let sql = format!(
        "INSERT INTO \"{}\" ({}) VALUES ({})",
        E::TABLE,
        columns.join(", "),
        placeholders(values.len())
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in values {
        query = bind_value(query, value);
    }
    let result = query.execute(&mut *conn).await?;
    let id = i32::try_from(result.last_insert_rowid()).map_err(|_| DbError::InvalidValue {
        column: "Id",
        message: format!(
            "{} row id {} does not fit an int",
            E::TABLE,
            result.last_insert_rowid()
        ),
    })?;
    row.set_id(id);
    Ok(row)
}

pub(super) async fn update_on<E: Entity>(
    conn: &mut SqliteConnection,
    row: &E,
    columns: &[&str],
) -> DbResult<()> {
    if row.id() == 0 {
        return Err(zero_id_error::<E>(row.id()));
    }
    if columns.is_empty() {
        return Ok(());
    }
    let values = row.to_values()?;
    check_value_count::<E>(&values)?;

    let mut assignments = Vec::with_capacity(columns.len());
    let mut binds = Vec::with_capacity(columns.len() + 1);
    for column in columns {
        let index =
            E::COLUMNS
                .iter()
                .position(|c| c == column)
                .ok_or_else(|| DbError::InvalidValue {
                    column: E::TABLE,
                    message: format!("unknown column {column:?}"),
                })?;
        assignments.push(format!("\"{}\" = ?", E::COLUMNS[index]));
        binds.push(values[index].clone());
    }
    binds.push(SqlValue::from(row.id()));

    let sql = format!(
        "UPDATE \"{}\" SET {} WHERE \"Id\" = ?",
        E::TABLE,
        assignments.join(", ")
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for value in binds {
        query = bind_value(query, value);
    }
    let result = query.execute(&mut *conn).await?;
    if result.rows_affected() == 0 {
        return Err(DbError::NotFound {
            entity: E::TABLE,
            id: i64::from(row.id()),
        });
    }
    Ok(())
}

fn check_value_count<E: Entity>(values: &[SqlValue]) -> DbResult<()> {
    if values.len() == E::COLUMNS.len() {
        Ok(())
    } else {
        Err(DbError::InvalidValue {
            column: E::TABLE,
            message: format!(
                "row produced {} values for {} columns",
                values.len(),
                E::COLUMNS.len()
            ),
        })
    }
}

fn existing_id_error<E: Entity>(id: i32) -> DbError {
    DbError::InvalidValue {
        column: "Id",
        message: format!("can't insert {} row with existing id {id}", E::TABLE),
    }
}

fn zero_id_error<E: Entity>(id: i32) -> DbError {
    DbError::InvalidValue {
        column: "Id",
        message: format!("can't update {} row with id {id}", E::TABLE),
    }
}

pub(super) fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

pub(super) fn bind_value<'q>(
    query: Query<'q, Sqlite, SqliteArguments>,
    value: SqlValue,
) -> Query<'q, Sqlite, SqliteArguments> {
    match value {
        SqlValue::Null => query.bind(None::<i64>),
        SqlValue::Integer(v) => query.bind(v),
        SqlValue::Real(v) => query.bind(v),
        SqlValue::Text(v) => query.bind(v),
    }
}

// ---- row decoding helpers ----------------------------------------------

/// A plain column value.
pub(super) fn col<'r, T>(row: &'r SqliteRow, column: &str) -> DbResult<T>
where
    T: Decode<'r, Sqlite> + Type<Sqlite>,
{
    Ok(row.try_get(column)?)
}

/// A nullable boolean column read as `false` when NULL (Dapper leaves a
/// non-nullable `bool` property at its default). Text booleans tolerated.
pub(super) fn bool_or_false(row: &SqliteRow, column: &str) -> DbResult<bool> {
    let value: Option<DbBool> = row.try_get(column)?;
    Ok(value.is_some_and(|b| b.0))
}

/// A `double` column. Upstream declares these `NUMERIC`, so SQLite stores
/// integral values such as `1.0` as INTEGER; accept both storage classes.
pub(super) fn real_col(row: &SqliteRow, column: &str) -> DbResult<f64> {
    use sqlx::{TypeInfo, ValueRef};
    let raw = row.try_get_raw(column)?;
    if raw.type_info().name() == "INTEGER" {
        let value: i64 = row.try_get(column)?;
        // Integral doubles round-trip exactly up to 2^53.
        #[allow(clippy::cast_precision_loss)]
        return Ok(value as f64);
    }
    Ok(row.try_get(column)?)
}

/// A nullable integer column read as `0` when NULL.
pub(super) fn int_or_zero(row: &SqliteRow, column: &str) -> DbResult<i32> {
    let value: Option<i32> = row.try_get(column)?;
    Ok(value.unwrap_or(0))
}

/// A JSON document column (NOT NULL).
pub(super) fn json_col<T: DeserializeOwned>(row: &SqliteRow, column: &'static str) -> DbResult<T> {
    let text: String = row.try_get(column)?;
    from_db_json(&text, column)
}

/// A JSON document column where NULL or blank reads as the default value
/// (e.g. provider `Tags`, which upstream reads as an empty set).
pub(super) fn json_or_default<T: DeserializeOwned + Default>(
    row: &SqliteRow,
    column: &'static str,
) -> DbResult<T> {
    let text: Option<String> = row.try_get(column)?;
    match text {
        Some(t) if !t.trim().is_empty() => from_db_json(&t, column),
        _ => Ok(T::default()),
    }
}

/// A `List<string>` column with upstream's `StringListConverter` fallbacks
/// (NULL or blank reads as an empty list).
pub(super) fn string_list(row: &SqliteRow, column: &'static str) -> DbResult<Vec<String>> {
    let text: Option<String> = row.try_get(column)?;
    match text {
        None => Ok(Vec::new()),
        Some(t) => StringList::parse(&t)
            .map(|l| l.0)
            .map_err(|source| DbError::Json { column, source }),
    }
}
