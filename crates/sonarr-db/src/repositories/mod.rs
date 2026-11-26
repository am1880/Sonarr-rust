//! Repositories over the upstream schema, one module group per owner.
//!
//! Each repository takes a `&sqlx::SqlitePool` (see [`crate::Database::pool`])
//! and returns plain row structs defined next to it. Table and column names
//! and value encodings are documented in `SCHEMA.md`.

pub mod media;
pub mod profiles;
pub mod providers;
