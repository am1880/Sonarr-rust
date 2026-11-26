//! Services for the `auth` feature area: users and password hashes as
//! upstream stores them, Forms-login session tickets, and the host
//! settings kept in the `Config` table.

pub mod host_settings;
pub mod password;
pub mod session;
pub mod users;

pub use host_settings::HostDbSettings;
pub use session::{cookie_name, SessionCodec, SessionTicket, SESSION_LIFETIME_DAYS};
pub use users::{User, UserService};

/// Errors from the auth services. Messages never contain secrets.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("database error: {0}")]
    Db(#[from] sonarr_db::DbError),
    #[error("random number generator failed: {0}")]
    Random(String),
    #[error("background task failed: {0}")]
    Task(String),
    #[error("{0}")]
    Io(String),
}
