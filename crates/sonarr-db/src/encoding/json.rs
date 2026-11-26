//! Embedded JSON document columns.
//!
//! Upstream stores every `IEmbeddedDocument`, list, dictionary and provider
//! settings object as TEXT through `EmbeddedDocumentConverter`, which uses
//! System.Text.Json with:
//!
//! * camelCase property names and dictionary keys,
//! * nulls omitted when writing (`WhenWritingNull`),
//! * indented output (2 spaces),
//! * enums as camelCase **strings** (`JsonStringEnumConverter`, integers
//!   still accepted when reading). Exceptions registered in `TableMapping`:
//!   `Quality` and `Language` are written as their integer ids, and a
//!   `CustomFormat` inside a profile's `FormatItems` is its integer id,
//! * date-times as `yyyy-MM-ddTHH:mm:ssZ`, time spans as `[d.]hh:mm:ss[.fffffff]`,
//! * case-insensitive property matching and trailing commas when reading.
//!
//! Model the document with serde (`#[serde(rename_all = "camelCase")]`,
//! `skip_serializing_if = "Option::is_none"`) and wrap it in [`Json`].

use serde::de::DeserializeOwned;
use serde::Serialize;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{Sqlite, SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type};

use crate::error::{DbError, DbResult};

/// Serialise a document the way upstream does (indented JSON).
pub fn to_db_json<T: Serialize + ?Sized>(value: &T, column: &'static str) -> DbResult<String> {
    serde_json::to_string_pretty(value).map_err(|source| DbError::Json { column, source })
}

/// Deserialise a stored document.
pub fn from_db_json<T: DeserializeOwned>(text: &str, column: &'static str) -> DbResult<T> {
    serde_json::from_str(text).map_err(|source| DbError::Json { column, source })
}

/// A column holding a JSON document of type `T`.
///
/// `Option<Json<T>>` maps SQL NULL to `None`. Typical uses:
/// `Json<QualityModel>`, `Json<Vec<i32>>` (`EpisodeIds`, `List<int>`),
/// `Json<BTreeSet<i32>>` (`Tags` and other `HashSet<int>`), `Json<Vec<i32>>`
/// for `Languages` (language ids), `Json<BTreeMap<String, String>>` (`History.Data`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Json<T>(pub T);

impl<T> Json<T> {
    /// Unwrap the document.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> From<T> for Json<T> {
    fn from(value: T) -> Self {
        Json(value)
    }
}

impl<T> std::ops::Deref for Json<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> Type<Sqlite> for Json<T> {
    fn type_info() -> SqliteTypeInfo {
        <String as Type<Sqlite>>::type_info()
    }

    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <String as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q, T: Serialize> Encode<'q, Sqlite> for Json<T> {
    fn encode_by_ref(&self, buf: &mut Vec<SqliteArgumentValue<'q>>) -> Result<IsNull, BoxDynError> {
        let text = serde_json::to_string_pretty(&self.0)?;
        <String as Encode<'q, Sqlite>>::encode(text, buf)
    }
}

impl<'r, T: DeserializeOwned> Decode<'r, Sqlite> for Json<T> {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        let text = <&str as Decode<'r, Sqlite>>::decode(value)?;
        Ok(Json(serde_json::from_str(text)?))
    }
}

/// `List<string>` columns (`ReleaseProfiles.Required` / `Ignored`).
///
/// Upstream's `StringListConverter` reads a JSON array, but falls back to a
/// comma-separated string (left behind by downgrades), and treats NULL or
/// blank as no list. Written as a JSON array.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct StringList(pub Vec<String>);

impl StringList {
    /// Parse a stored value with upstream's fallbacks.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(StringList(Vec::new()));
        }
        if !(trimmed.starts_with('[') && trimmed.ends_with(']')) {
            return Ok(StringList(text.split(',').map(str::to_owned).collect()));
        }
        serde_json::from_str(trimmed).map(StringList)
    }
}

impl Type<Sqlite> for StringList {
    fn type_info() -> SqliteTypeInfo {
        <String as Type<Sqlite>>::type_info()
    }

    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <String as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q> Encode<'q, Sqlite> for StringList {
    fn encode_by_ref(&self, buf: &mut Vec<SqliteArgumentValue<'q>>) -> Result<IsNull, BoxDynError> {
        let text = serde_json::to_string_pretty(&self.0)?;
        <String as Encode<'q, Sqlite>>::encode(text, buf)
    }
}

impl<'r> Decode<'r, Sqlite> for StringList {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        let text = <&str as Decode<'r, Sqlite>>::decode(value)?;
        Ok(StringList::parse(text)?)
    }
}
