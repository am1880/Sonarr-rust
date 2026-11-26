//! Errors raised by disk operations (upstream throws `IOException` and a
//! handful of specialised exceptions; here they are one enum).

use std::io;

/// A disk / filesystem error.
#[derive(Debug, thiserror::Error)]
pub enum DiskError {
    /// An underlying I/O error, with the operation and path it concerned.
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },

    /// Upstream `IOException("Source and destination can't be the same ...")`.
    #[error("Source and destination can't be the same {0}")]
    SameSourceAndDestination(String),

    /// Upstream `IOException("Destination cannot be a child of the source ...")`.
    #[error("Destination cannot be a child of the source [{source_path}] => [{target_path}]")]
    DestinationIsChildOfSource {
        source_path: String,
        target_path: String,
    },

    /// Upstream `DestinationAlreadyExistsException` (an `IOException`).
    #[error("Destination {0} already exists.")]
    DestinationAlreadyExists(String),

    /// Upstream `FileAlreadyExistsException` (raised by a plain move onto an
    /// existing file; never rolled back).
    #[error("File already exists: {0}")]
    FileAlreadyExists(String),

    /// Hardlink-only transfer failed.
    #[error("Hardlinking from '{source_path}' to '{target_path}' failed.")]
    HardLinkFailed {
        source_path: String,
        target_path: String,
    },

    /// Size verification after a copy / move failed.
    #[error("File {action} incomplete, data loss may have occurred. [{path}] was {actual} bytes long instead of the expected {expected}.")]
    TransferIncomplete {
        action: &'static str,
        path: String,
        actual: u64,
        expected: u64,
    },

    /// A folder move left large files behind; the source is not deleted.
    #[error("Large files still exist in {0} after folder move, not deleting source folder")]
    LargeFilesRemain(String),

    /// File or folder does not exist.
    #[error("{0}")]
    NotFound(String),

    /// Upstream `Ensure.That(path).IsValidPath()` failure.
    #[error("Path is not valid: {0}")]
    InvalidPath(String),

    /// Upstream `NotParentException`.
    #[error("{child} is not a child of {parent}")]
    NotParent { parent: String, child: String },

    /// Upstream `LinuxPermissionsException`.
    #[error("{0}")]
    Permissions(String),

    /// Upstream `RecycleBinException`.
    #[error("{message}")]
    RecycleBin {
        message: String,
        #[source]
        source: Box<DiskError>,
    },

    /// Anything else (for example an `OsPath` combination of two different
    /// platforms, or a background task that could not be joined).
    #[error("{0}")]
    Other(String),
}

impl DiskError {
    /// Wraps an [`io::Error`] with a short description of what was attempted.
    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// The underlying [`io::ErrorKind`], if this is an I/O error.
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Io { source, .. } => Some(source.kind()),
            _ => None,
        }
    }
}

/// Result alias for disk operations.
pub type DiskResult<T> = Result<T, DiskError>;
