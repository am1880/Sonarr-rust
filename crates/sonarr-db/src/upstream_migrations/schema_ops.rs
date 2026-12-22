//! Schema operations with the semantics of FluentMigrator's SQLite generator
//! and upstream's `NzbDroneSQLiteProcessor` / `SqliteSchemaDumper`
//! (`src/NzbDrone.Core/Datastore/Migration/Framework`), as also encoded in
//! `tools/emulate.py`.
//!
//! SQLite cannot alter or drop a column in place, so upstream rebuilds the
//! table: it reads the current definition back (the dumper does not parse
//! `DEFAULT` clauses, so every column of a rebuilt table loses its default),
//! creates `<table>_temp` with the new column list, copies the rows, drops the
//! old table, renames the new one and recreates the indexes.

use sqlx::{Row, SqliteConnection};

use crate::error::{DbError, DbResult};

/// Quote an identifier the way FluentMigrator's `SQLiteQuoter` does.
pub(crate) fn q(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A column as FluentMigrator's generator writes it.
#[derive(Debug, Clone)]
pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) sql_type: Option<String>,
    pub(crate) nullable: bool,
    /// SQL literal of the default, e.g. `0` or `'[]'`.
    pub(crate) default: Option<String>,
    pub(crate) primary_key: bool,
    pub(crate) identity: bool,
}

impl Column {
    /// `"Name" TYPE [PRIMARY KEY AUTOINCREMENT] [NOT NULL] [DEFAULT x]`.
    pub(crate) fn ddl(&self) -> String {
        let mut parts = vec![q(&self.name)];
        if let Some(t) = &self.sql_type {
            parts.push(t.clone());
        }
        if self.primary_key && self.identity {
            parts.push("PRIMARY KEY AUTOINCREMENT".to_owned());
        }
        if !self.nullable {
            parts.push("NOT NULL".to_owned());
        }
        if let Some(d) = &self.default {
            parts.push(format!("DEFAULT {d}"));
        }
        parts.join(" ")
    }
}

/// An index as upstream's schema dumper reads it back.
#[derive(Debug, Clone)]
struct Index {
    name: String,
    unique: bool,
    /// `(column, descending)`.
    columns: Vec<(String, bool)>,
}

pub(crate) async fn exec(conn: &mut SqliteConnection, sql: &str) -> DbResult<()> {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// `CREATE [UNIQUE] INDEX "name" ON "table" ("col" ASC, ...)`.
pub(crate) async fn create_index(
    conn: &mut SqliteConnection,
    name: &str,
    table: &str,
    columns: &[(&str, bool)],
    unique: bool,
) -> DbResult<()> {
    let cols = columns
        .iter()
        .map(|(c, desc)| format!("{} {}", q(c), if *desc { "DESC" } else { "ASC" }))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "CREATE {}INDEX {} ON {} ({cols})",
        if unique { "UNIQUE " } else { "" },
        q(name),
        q(table)
    );
    exec(conn, &sql).await
}

/// `Alter.Table(t).AddColumn(...)`: `ALTER TABLE "t" ADD COLUMN <ddl>`.
pub(crate) async fn add_column(
    conn: &mut SqliteConnection,
    table: &str,
    column_ddl: &str,
) -> DbResult<()> {
    exec(
        conn,
        &format!("ALTER TABLE {} ADD COLUMN {column_ddl}", q(table)),
    )
    .await
}

/// Read a table back like upstream's `SqliteSchemaDumper`: columns without
/// their defaults, plus its (non-automatic) indexes in creation order.
async fn read_table(
    conn: &mut SqliteConnection,
    table: &str,
) -> DbResult<(Vec<Column>, Vec<Index>)> {
    let sql: Option<String> =
        sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?")
            .bind(table)
            .fetch_optional(&mut *conn)
            .await?;
    let sql = sql.ok_or_else(|| schema_error(format!("table {table} does not exist")))?;
    let autoincrement = sql.to_uppercase().contains("AUTOINCREMENT");

    let rows =
        sqlx::query("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?) ORDER BY cid")
            .bind(table)
            .fetch_all(&mut *conn)
            .await?;
    let mut columns = Vec::with_capacity(rows.len());
    for row in rows {
        let sql_type: String = row.try_get("type")?;
        let notnull: i64 = row.try_get("notnull")?;
        let pk: i64 = row.try_get("pk")?;
        columns.push(Column {
            name: row.try_get("name")?,
            sql_type: (!sql_type.is_empty()).then_some(sql_type),
            nullable: notnull == 0 && pk == 0,
            default: None,
            primary_key: pk != 0,
            identity: pk != 0 && autoincrement,
        });
    }

    let index_rows = sqlx::query(
        "SELECT name, sql FROM sqlite_master \
         WHERE tbl_name = ? AND type = 'index' AND name NOT LIKE 'sqlite_auto%'",
    )
    .bind(table)
    .fetch_all(&mut *conn)
    .await?;
    let mut indexes = Vec::with_capacity(index_rows.len());
    for row in index_rows {
        let name: String = row.try_get("name")?;
        let sql: Option<String> = row.try_get("sql")?;
        let unique = sql
            .as_deref()
            .is_some_and(|s| s.trim_start().to_uppercase().starts_with("CREATE UNIQUE"));
        let key_cols = sqlx::query(
            "SELECT name, \"desc\" FROM pragma_index_xinfo(?) WHERE key = 1 ORDER BY seqno",
        )
        .bind(&name)
        .fetch_all(&mut *conn)
        .await?;
        let mut columns = Vec::with_capacity(key_cols.len());
        for c in key_cols {
            let col: Option<String> = c.try_get("name")?;
            let desc: i64 = c.try_get("desc")?;
            // Upstream's dumper cannot carry an expression index through a
            // rebuild; refuse rather than silently lose or mangle it.
            let col = col.ok_or_else(|| {
                schema_error(format!(
                    "index {name} on {table} is an expression index and cannot be rebuilt"
                ))
            })?;
            columns.push((col, desc != 0));
        }
        indexes.push(Index {
            name,
            unique,
            columns,
        });
    }
    Ok((columns, indexes))
}

fn schema_error(message: String) -> DbError {
    DbError::InvalidValue {
        column: "sqlite_master",
        message,
    }
}

/// `NzbDroneSQLiteProcessor.ProcessAlterTable`.
async fn rebuild(
    conn: &mut SqliteConnection,
    table: &str,
    columns: &[Column],
    indexes: &[Index],
) -> DbResult<()> {
    let mut temp = format!("{table}_temp");
    let mut uid = 0;
    loop {
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        )
        .bind(&temp)
        .fetch_one(&mut *conn)
        .await?;
        if exists == 0 {
            break;
        }
        temp = format!("{table}_temp{uid}");
        uid += 1;
    }

    let defs = columns
        .iter()
        .map(Column::ddl)
        .collect::<Vec<_>>()
        .join(", ");
    exec(conn, &format!("CREATE TABLE {} ({defs})", q(&temp))).await?;

    let names = columns
        .iter()
        .map(|c| q(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    exec(
        conn,
        &format!(
            "INSERT INTO {} ({names}) SELECT {names} FROM {}",
            q(&temp),
            q(table)
        ),
    )
    .await?;
    exec(conn, &format!("DROP TABLE {}", q(table))).await?;
    exec(
        conn,
        &format!("ALTER TABLE {} RENAME TO {}", q(&temp), q(table)),
    )
    .await?;
    for index in indexes {
        let cols: Vec<(&str, bool)> = index
            .columns
            .iter()
            .map(|(c, d)| (c.as_str(), *d))
            .collect();
        create_index(conn, &index.name, table, &cols, index.unique).await?;
    }
    Ok(())
}

/// `Delete.Column(name).FromTable(table)`: rebuild without the column and
/// without any index that covers it.
pub(crate) async fn delete_column(
    conn: &mut SqliteConnection,
    table: &str,
    column: &str,
) -> DbResult<()> {
    let (columns, indexes) = read_table(conn, table).await?;
    if !columns.iter().any(|c| c.name == column) {
        return Err(schema_error(format!(
            "column {column} does not exist on table {table}"
        )));
    }
    let columns: Vec<Column> = columns.into_iter().filter(|c| c.name != column).collect();
    let indexes: Vec<Index> = indexes
        .into_iter()
        .filter(|i| !i.columns.iter().any(|(c, _)| c == column))
        .collect();
    rebuild(conn, table, &columns, &indexes).await
}

/// `Alter.Table(table).AlterColumn(...)`: rebuild with the column replaced
/// by `column` (in place).
pub(crate) async fn alter_column(
    conn: &mut SqliteConnection,
    table: &str,
    column: Column,
) -> DbResult<()> {
    let (mut columns, indexes) = read_table(conn, table).await?;
    let slot = columns
        .iter_mut()
        .find(|c| c.name == column.name)
        .ok_or_else(|| {
            schema_error(format!(
                "column {} does not exist on table {table}",
                column.name
            ))
        })?;
    *slot = column;
    rebuild(conn, table, &columns, &indexes).await
}
