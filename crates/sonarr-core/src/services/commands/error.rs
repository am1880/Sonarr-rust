//! Errors of the command subsystem.

/// Why a command could not be created or did not complete.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CommandError {
    /// No command class has this name (upstream `.Single()` throws).
    #[error("Sequence contains no matching element")]
    UnknownCommand(String),

    /// The body does not deserialise into the command's type.
    #[error("Invalid command body: {0}")]
    InvalidBody(String),

    /// Upstream `CommandFailedException`: the command fails with this
    /// message (shown in the UI).
    #[error("{0}")]
    Failed(String),

    /// Any other failure: the command fails with the message `"Failed"` and
    /// this text as its exception.
    #[error("{0}")]
    Other(String),

    /// No handler is registered for this command yet.
    #[error("{0} is not implemented yet")]
    NotImplemented(String),

    /// `DELETE /command/{id}` on a command that is no longer queued.
    #[error("Unable to cancel task")]
    CannotCancel,

    /// A database failure.
    #[error("database error: {0}")]
    Database(String),
}

impl CommandError {
    /// A [`CommandError::Failed`] with this message.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    /// A [`CommandError::Other`] from any error.
    pub fn other(error: impl std::fmt::Display) -> Self {
        Self::Other(error.to_string())
    }

    /// The `Message` upstream gives a command failing with this error.
    pub fn status_message(&self) -> String {
        match self {
            Self::Failed(message) => message.clone(),
            Self::NotImplemented(_) => self.to_string(),
            _ => "Failed".to_string(),
        }
    }
}

impl From<sonarr_db::DbError> for CommandError {
    fn from(e: sonarr_db::DbError) -> Self {
        Self::Database(e.to_string())
    }
}

impl From<sqlx::Error> for CommandError {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e.to_string())
    }
}
