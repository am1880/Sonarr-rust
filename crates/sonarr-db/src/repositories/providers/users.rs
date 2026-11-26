//! `Users` (upstream `Authentication/UserRepository.cs`) and `OidcLogouts`
//! (upstream `Authentication/OidcLogoutRepository.cs`).

use chrono::{DateTime, Utc};

use super::base::{table_row, Plain, Repository, Utc_};
use crate::error::DbResult;

/// A row of `Users` (upstream `User`).
///
/// Password hashing is not done here. Upstream stores `Password` as the
/// base64 PBKDF2-HMAC-SHA512 hash with a base64 `Salt` and the `Iterations`
/// count; rows from before salted hashes have a hex SHA256 `Password` and
/// NULL `Salt` / `Iterations`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserRow {
    pub id: i32,
    /// GUID text, lowercase hyphenated (`Guid.ToString()`).
    pub identifier: String,
    /// Upstream's `UserService` stores it lower-cased.
    pub username: String,
    pub password: String,
    pub salt: Option<String>,
    pub iterations: Option<i32>,
}

table_row!(UserRow, "Users", {
    identifier: "Identifier" => Plain,
    username: "Username" => Plain,
    password: "Password" => Plain,
    salt: "Salt" => Plain,
    iterations: "Iterations" => Plain,
});

/// Upstream `UserRepository`.
pub type UserRepository = Repository<UserRow>;

impl Repository<UserRow> {
    /// The user with exactly this username (case-sensitive, as upstream's
    /// repository; `UserService` lower-cases the name before calling it).
    pub async fn find_by_username(&self, username: &str) -> DbResult<Option<UserRow>> {
        let username = username.to_owned();
        Ok(self
            .query_where("\"Username\" = ?", "", |q| q.bind(username))
            .await?
            .into_iter()
            .next())
    }

    /// The user with this identifier GUID. The text is lower-cased first,
    /// since upstream binds `Guid.ToString()` (lowercase) and so matches any
    /// spelling of the same GUID.
    pub async fn find_by_identifier(&self, identifier: &str) -> DbResult<Option<UserRow>> {
        let identifier = identifier.trim().to_ascii_lowercase();
        Ok(self
            .query_where("\"Identifier\" = ?", "", |q| q.bind(identifier))
            .await?
            .into_iter()
            .next())
    }
}

/// A row of `OidcLogouts` (upstream `OidcLogout`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OidcLogoutRow {
    pub id: i32,
    pub session_id: Option<String>,
    pub subject: Option<String>,
    pub timestamp: DateTime<Utc>,
}

table_row!(OidcLogoutRow, "OidcLogouts", {
    session_id: "SessionId" => Plain,
    subject: "Subject" => Plain,
    timestamp: "Timestamp" => Utc_,
});

/// Upstream `OidcLogoutRepository` (basic CRUD only).
pub type OidcLogoutRepository = Repository<OidcLogoutRow>;
