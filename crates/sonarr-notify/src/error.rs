use crate::common::ValidationFailure;

/// Errors returned by notifications.
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// Transport-level HTTP failure.
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    /// The service answered with an unexpected HTTP status.
    #[error("unexpected http status {status}: {message}")]
    HttpStatus { status: u16, message: String },

    /// Invalid credentials, token or API key.
    #[error("authentication failed: {0}")]
    Auth(String),

    /// The connection's settings are invalid.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Field-level validation failures (upstream `ValidationResult` with
    /// failures), from settings validation or a test.
    #[error("{}", join_failures(.0))]
    Validation(Vec<ValidationFailure>),

    /// Filesystem or process error (custom scripts).
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    /// Settings JSON could not be read.
    #[error("invalid settings: {0}")]
    Settings(String),

    /// The implementation name is not known to the registry.
    #[error("unknown notification implementation '{0}'")]
    UnknownImplementation(String),

    /// Any other failure.
    #[error("{0}")]
    Other(String),
}

fn join_failures(failures: &[ValidationFailure]) -> String {
    failures
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

impl NotifyError {
    /// The error as upstream `ValidationResult` failures: field failures
    /// as they are, anything else as one failure without a field (upstream
    /// test methods catch exceptions into `new ValidationFailure("", ...)`).
    pub fn into_validation_failures(self) -> Vec<ValidationFailure> {
        match self {
            NotifyError::Validation(failures) => failures,
            NotifyError::Auth(m) | NotifyError::InvalidConfig(m) | NotifyError::Other(m) => {
                vec![ValidationFailure::general(m)]
            }
            other => vec![ValidationFailure::general(other.to_string())],
        }
    }
}
