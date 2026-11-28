//! Test results (upstream FluentValidation `ValidationFailure` /
//! `NzbDroneValidationFailure`) and the shared `DownloadClientBase.TestFolder`
//! check.

use std::fmt;

use crate::DownloadClientError;

/// One failed check from a client's [`validate`](crate::DownloadClient::validate)
/// (upstream `NzbDroneValidationFailure`). Warnings do not make the test
/// fail.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationFailure {
    /// The settings property the failure refers to, as upstream names it
    /// (C# property name, e.g. `"TvCategory"`, `"Host"`), or empty for a
    /// general failure. The API layer serialises it as `propertyName`.
    pub property_name: String,
    pub message: String,
    pub detailed_description: Option<String>,
    pub info_link: Option<String>,
    /// Upstream `IsWarning`.
    pub is_warning: bool,
}

impl ValidationFailure {
    /// An error (test fails).
    pub fn error(property: &str, message: impl Into<String>) -> Self {
        Self {
            property_name: property.to_string(),
            message: message.into(),
            ..Self::default()
        }
    }

    /// A warning (test passes, the UI shows it).
    pub fn warning(property: &str, message: impl Into<String>) -> Self {
        Self {
            is_warning: true,
            ..Self::error(property, message)
        }
    }

    /// Upstream `DetailedDescription`.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detailed_description = Some(detail.into());
        self
    }

    /// Upstream `InfoLink`.
    pub fn link(mut self, link: impl Into<String>) -> Self {
        self.info_link = Some(link.into());
        self
    }

    /// Upstream `DownloadClientBase.Test()`'s catch-all: the test could not
    /// run to completion.
    pub fn aborted(err: &DownloadClientError) -> Self {
        Self::error(
            "",
            format!("Test was aborted due to an error: {}", err.message()),
        )
    }
}

impl fmt::Display for ValidationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(detail) = &self.detailed_description {
            write!(f, " ({detail})")?;
        }
        Ok(())
    }
}

/// Whether any failure is an error (upstream `ValidationResult.IsValid`
/// with warnings ignored).
pub fn has_errors(failures: &[ValidationFailure]) -> bool {
    failures.iter().any(|f| !f.is_warning)
}

/// Converts failures into a pass/fail result:
/// [`DownloadClientError::Validation`] when any failure is not a warning.
pub fn failures_to_result(failures: Vec<ValidationFailure>) -> Result<(), DownloadClientError> {
    if has_errors(&failures) {
        Err(DownloadClientError::Validation(failures))
    } else {
        Ok(())
    }
}

/// Upstream `DownloadClientBase.TestFolder`: the folder must exist and, when
/// `must_be_writable`, be writable by Sonarr.
pub async fn test_folder(
    folder: &str,
    property: &str,
    must_be_writable: bool,
) -> Option<ValidationFailure> {
    let user = std::env::var("USER").unwrap_or_else(|_| "sonarr".to_string());

    let exists = tokio::fs::metadata(folder)
        .await
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if !exists {
        return Some(ValidationFailure::error(property, "Folder does not exist").detail(format!(
            "The folder you specified does not exist or is inaccessible. Please verify the folder permissions for the user account '{user}', which is used to execute Sonarr."
        )));
    }

    if must_be_writable && !folder_writable(folder).await {
        tracing::error!("Folder '{folder}' is not writable.");
        return Some(ValidationFailure::error(property, "Unable to write to folder").detail(format!(
            "The folder you specified is not writable. Please verify the folder permissions for the user account '{user}', which is used to execute Sonarr."
        )));
    }

    None
}

/// Upstream `DiskProviderBase.FolderWritable`: tries to create and delete a
/// probe file.
async fn folder_writable(folder: &str) -> bool {
    let probe =
        std::path::Path::new(folder).join(format!("sonarr_write_test.{}", super::new_guid_n()));
    match tokio::fs::write(&probe, b"").await {
        Ok(()) => {
            let _ = tokio::fs::remove_file(&probe).await;
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_do_not_fail() {
        let warn = vec![ValidationFailure::warning("TvCategory", "recommended")];
        assert!(failures_to_result(warn).is_ok());

        let err = vec![
            ValidationFailure::warning("TvCategory", "recommended"),
            ValidationFailure::error("Host", "Unable to connect").detail("check the port"),
        ];
        let e = failures_to_result(err).unwrap_err();
        assert!(
            e.to_string().contains("Unable to connect (check the port)"),
            "{e}"
        );
        assert!(matches!(e, DownloadClientError::Validation(f) if f.len() == 2));
    }

    #[tokio::test]
    async fn test_folder_checks_existence_and_writability() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        assert!(test_folder(&path, "WatchFolder", true).await.is_none());

        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        let failure = test_folder(&missing, "WatchFolder", false).await.unwrap();
        assert_eq!(failure.property_name, "WatchFolder");
        assert_eq!(failure.message, "Folder does not exist");
    }
}
