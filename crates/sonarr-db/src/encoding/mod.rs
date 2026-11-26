//! Value encodings used by upstream's Dapper type handlers
//! (`src/NzbDrone.Core/Datastore/Converters`, registered in `TableMapping.cs`).
//!
//! | C# type | Column | Stored as | Helper |
//! |---|---|---|---|
//! | `int`, `long` | INTEGER | integer | `i32` / `i64` |
//! | `bool` | INTEGER | `0` / `1` (a few rows hold `'true'`/`'false'` text) | `bool`, [`DbBool`] |
//! | `enum` (top-level column) | INTEGER | the enum's integer value | `i32` + `TryFrom` |
//! | `DateTime` / `DateTime?` | DATETIME | text `yyyy-MM-dd HH:mm:ss.fffffffZ` (UTC) | [`DbDateTime`] |
//! | `TimeSpan` | TEXT | `[d.]hh:mm:ss[.fffffff]` | [`DbTimeSpan`] |
//! | `Guid` | TEXT | lowercase `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` | `String` |
//! | `System.Version` | TEXT | `4.0.0.1` | `String` |
//! | `OsPath` | TEXT | the full path string | `String` |
//! | `Quality` (column) | INTEGER | quality id | `i32` |
//! | `Language` (column) | INTEGER | language id (NULL reads as Unknown = 0) | `i32` |
//! | `List<int>`, `HashSet<int>` | TEXT | JSON array, e.g. `[1, 2]` | `Json<Vec<i32>>`, `Json<BTreeSet<i32>>` |
//! | `List<Language>` | TEXT | JSON array of language ids | `Json<Vec<i32>>` |
//! | `List<string>` | TEXT | JSON array (comma-separated tolerated) | [`StringList`] |
//! | `IEmbeddedDocument`, dictionaries | TEXT | indented camelCase JSON | [`Json`] |
//! | provider `Settings` | TEXT | camelCase JSON of the class named by `ConfigContract` | [`Json`] |
//! | `Command` (`Commands.Body`) | TEXT | camelCase JSON; `name` selects `<name>Command` | [`Json`] |
//!
//! See the crate's `SCHEMA.md` for the per-column mapping.

pub mod datetime;
pub mod json;
pub mod values;

pub use datetime::{
    format_db_datetime, format_json_datetime, json_utc, parse_datetime, DbDateTime,
};
pub use json::{from_db_json, to_db_json, Json, StringList};
pub use values::{format_timespan, parse_bool_text, parse_timespan, DbBool, DbTimeSpan};
