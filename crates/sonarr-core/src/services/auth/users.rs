//! `UserService` (upstream v4 `NzbDrone.Core/Authentication/UserService.cs`)
//! over the `Users` table.
//!
//! Hashing is CPU-heavy (PBKDF2), so it runs on the blocking pool.

use sonarr_db::repositories::providers::{UserRepository, UserRow};
use sonarr_db::Database;

use super::password::{self, PasswordMatch};
use super::AuthError;

/// A user without its password columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i32,
    /// GUID, lowercase hyphenated.
    pub identifier: String,
    pub username: String,
    /// Whether a password hash is stored.
    pub has_password: bool,
}

impl From<&UserRow> for User {
    fn from(row: &UserRow) -> Self {
        Self {
            id: row.id,
            identifier: row.identifier.clone(),
            username: row.username.clone(),
            has_password: !row.password.trim().is_empty(),
        }
    }
}

/// Upstream `IUserService`.
#[derive(Debug, Clone)]
pub struct UserService {
    repo: UserRepository,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AuthError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AuthError::Task(e.to_string()))
}

async fn hashed(password: String) -> Result<(String, String, i32), AuthError> {
    blocking(move || password::new_hash(&password))
        .await?
        .map_err(|e| AuthError::Random(e.to_string()))
}

impl UserService {
    pub fn new(db: &Database) -> Self {
        Self {
            repo: UserRepository::new(db.pool()),
        }
    }

    /// `FindUser()`: the single user, if any.
    pub async fn find_user(&self) -> Result<Option<User>, AuthError> {
        Ok(self
            .repo
            .single_or_default()
            .await?
            .as_ref()
            .map(User::from))
    }

    /// `FindUser(Guid)`.
    pub async fn find_by_identifier(&self, identifier: &str) -> Result<Option<User>, AuthError> {
        Ok(self
            .repo
            .find_by_identifier(identifier)
            .await?
            .as_ref()
            .map(User::from))
    }

    /// `FindUser(username, password)`: the user when the credentials match.
    /// A legacy SHA256 password is re-hashed (salted PBKDF2) on success, as
    /// upstream does.
    pub async fn find_user_by_credentials(
        &self,
        username: &str,
        password: &str,
    ) -> Result<Option<User>, AuthError> {
        if username.trim().is_empty() || password.trim().is_empty() {
            return Ok(None);
        }
        let Some(mut row) = self.repo.find_by_username(&username.to_lowercase()).await? else {
            return Ok(None);
        };
        let (stored, salt, iterations, pw) = (
            row.password.clone(),
            row.salt.clone(),
            row.iterations,
            password.to_string(),
        );
        let matched =
            blocking(move || password::verify(&stored, salt.as_deref(), iterations, &pw)).await?;
        match matched {
            PasswordMatch::NoMatch => Ok(None),
            PasswordMatch::Salted => Ok(Some(User::from(&row))),
            PasswordMatch::Legacy => {
                let (hash, salt, iterations) = hashed(password.to_string()).await?;
                row.password = hash;
                row.salt = Some(salt);
                row.iterations = Some(iterations);
                self.repo.update(&row).await?;
                Ok(Some(User::from(&row)))
            }
        }
    }

    /// `Add`: a new user with a random identifier; the name is lower-cased.
    pub async fn add(&self, username: &str, password: &str) -> Result<User, AuthError> {
        let (hash, salt, iterations) = hashed(password.to_string()).await?;
        let mut row = UserRow {
            id: 0,
            identifier: uuid::Uuid::new_v4().to_string(),
            username: username.to_lowercase(),
            password: hash,
            salt: Some(salt),
            iterations: Some(iterations),
        };
        self.repo.insert(&mut row).await?;
        Ok(User::from(&row))
    }

    /// `Upsert`: creates the user, or renames it and (when `password` is
    /// `Some`) sets a new password. `None` keeps the stored password (the
    /// API's `********` placeholder); with no user, `None` creates nothing.
    pub async fn upsert(
        &self,
        username: &str,
        password: Option<&str>,
    ) -> Result<Option<User>, AuthError> {
        let Some(mut row) = self.repo.single_or_default().await? else {
            return match password {
                Some(p) => Ok(Some(self.add(username, p).await?)),
                None => Ok(None),
            };
        };
        if let Some(p) = password {
            let (hash, salt, iterations) = hashed(p.to_string()).await?;
            row.password = hash;
            row.salt = Some(salt);
            row.iterations = Some(iterations);
        }
        row.username = username.to_lowercase();
        self.repo.update(&row).await?;
        Ok(Some(User::from(&row)))
    }
}
