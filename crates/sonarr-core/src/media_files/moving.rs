//! The filesystem side of upstream `MediaFiles/EpisodeFileMovingService.cs`
//! as functions over explicit inputs: transfer-mode selection, creating
//! the series / season / episode folders, and moving / copying an episode
//! file into place. Building the destination path (naming), root-folder
//! lookup, script imports and event publishing belong to the callers.

use chrono::{DateTime, Utc};

use crate::disk::os_path::OsPath;
use crate::disk::path_ext::{
    combine, get_directory_name, get_relative_path, is_path_valid, PathValidation,
};
use crate::disk::{DiskError, DiskProvider, FileTransfer, TransferMode};

use super::attributes::{self, PermissionSettings};
use super::file_date::{change_file_date, AirDate, FileDateType};

/// Errors from moving an episode file into place.
#[derive(Debug, thiserror::Error)]
pub enum MoveEpisodeFileError {
    /// Upstream `RootFolderNotFoundException`.
    #[error("{0}")]
    RootFolderNotFound(String),
    /// Upstream `FileNotFoundException`.
    #[error("Episode file path does not exist: {0}")]
    FileNotFound(String),
    /// Upstream `SameFilenameException`.
    #[error("File not moved, source and destination are the same: {0}")]
    SameFilename(String),
    #[error("Invalid destination path: {0}")]
    InvalidPath(String),
    /// Upstream `ScriptImportException`.
    #[error("{0}")]
    ScriptImport(String),
    #[error(transparent)]
    Disk(#[from] DiskError),
}

/// Which transfer an import uses (upstream `MoveEpisodeFile` vs
/// `CopyEpisodeFile` with the `CopyUsingHardlinks` setting).
pub fn select_transfer_mode(copy: bool, copy_using_hardlinks: bool) -> TransferMode {
    match (copy, copy_using_hardlinks) {
        (false, _) => TransferMode::MOVE,
        (true, true) => TransferMode::HARD_LINK_OR_COPY,
        (true, false) => TransferMode::COPY,
    }
}

/// The folders [`ensure_episode_folder`] had to create (upstream
/// `EpisodeFolderCreatedEvent`; publish it when [`Self::changed`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EpisodeFolderCreated {
    pub series_folder: Option<String>,
    pub season_folder: Option<String>,
    pub episode_folder: Option<String>,
}

impl EpisodeFolderCreated {
    /// Whether any folder was created.
    pub fn changed(&self) -> bool {
        self.series_folder.is_some()
            || self.season_folder.is_some()
            || self.episode_folder.is_some()
    }
}

/// Inputs for [`ensure_episode_folder`].
#[derive(Debug, Clone, Copy)]
pub struct EpisodeFolderPaths<'a> {
    /// Destination file path (from the file name builder).
    pub file_path: &'a str,
    /// Season folder (upstream `BuildSeasonPath`).
    pub season_folder: &'a str,
    /// Series folder.
    pub series_folder: &'a str,
    /// Best matching root folder for the series (upstream
    /// `GetBestRootFolderPath`); `None` when there is none.
    pub root_folder: Option<&'a str>,
}

/// Upstream `EnsureEpisodeFolder`: checks the root folder exists and
/// creates the series, season and episode folders as needed (applying the
/// configured folder permissions).
pub fn ensure_episode_folder(
    disk: &dyn DiskProvider,
    permissions: &PermissionSettings,
    paths: EpisodeFolderPaths<'_>,
) -> Result<EpisodeFolderCreated, MoveEpisodeFileError> {
    let episode_folder = get_directory_name(paths.file_path).unwrap_or_default();
    let season_folder = paths.season_folder;
    let series_folder = paths.series_folder;

    let Some(root_folder) = paths.root_folder.filter(|r| !r.trim().is_empty()) else {
        return Err(MoveEpisodeFileError::RootFolderNotFound(format!(
            "Root folder was not found, '{series_folder}' is not a subdirectory of a defined root folder."
        )));
    };

    if !disk.folder_exists(root_folder) {
        return Err(MoveEpisodeFileError::RootFolderNotFound(format!(
            "Root folder '{root_folder}' was not found."
        )));
    }

    let mut created = EpisodeFolderCreated::default();

    if !disk.folder_exists(series_folder) {
        create_folder(disk, permissions, series_folder);
        created.series_folder = Some(series_folder.to_string());
    }

    if series_folder != season_folder && !disk.folder_exists(season_folder) {
        create_folder(disk, permissions, season_folder);
        created.season_folder = Some(season_folder.to_string());
    }

    if season_folder != episode_folder && !disk.folder_exists(&episode_folder) {
        create_folder(disk, permissions, &episode_folder);
        created.episode_folder = Some(episode_folder);
    }

    Ok(created)
}

/// Upstream private `CreateFolder`: creates missing parents first, logs
/// (does not fail on) creation errors, and applies folder permissions.
pub fn create_folder(disk: &dyn DiskProvider, permissions: &PermissionSettings, directory: &str) {
    if directory.trim().is_empty() {
        return;
    }

    let parent = OsPath::new(directory).directory();
    if !parent.is_empty() && !disk.folder_exists(parent.full_path()) {
        create_folder(disk, permissions, parent.full_path());
    }

    if let Err(e) = disk.create_folder(directory) {
        tracing::error!("Unable to create directory: {directory}: {e}");
    }

    attributes::set_folder_permissions(disk, permissions, directory);
}

/// Inputs for [`transfer_episode_file`].
#[derive(Debug, Clone)]
pub struct EpisodeFileTransfer<'a> {
    /// Current location of the file.
    pub source_path: &'a str,
    /// Where it goes.
    pub destination_path: &'a str,
    /// The series folder (the new relative path is computed against it).
    pub series_path: &'a str,
    /// The series uses season folders.
    pub season_folder: bool,
    /// `EpisodeFile.DateAdded`.
    pub date_added: DateTime<Utc>,
    pub mode: TransferMode,
    /// Air date of the first episode in the file.
    pub air_date: AirDate,
    /// Configured `FileDate`.
    pub file_date: FileDateType,
    pub permissions: &'a PermissionSettings,
}

/// The outcome of [`transfer_episode_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferredEpisodeFile {
    /// New `EpisodeFile.RelativePath`.
    pub relative_path: String,
    /// The transfer that actually happened.
    pub mode: TransferMode,
}

/// Upstream private `TransferFile` (without script imports): moves /
/// copies the file, then fixes its date and permissions.
pub fn transfer_episode_file(
    disk: &dyn DiskProvider,
    transfer: &dyn FileTransfer,
    input: &EpisodeFileTransfer<'_>,
) -> Result<TransferredEpisodeFile, MoveEpisodeFileError> {
    let source = input.source_path;
    let destination = input.destination_path;

    if !is_path_valid(destination, PathValidation::CurrentOs) {
        return Err(MoveEpisodeFileError::InvalidPath(destination.to_string()));
    }

    if !disk.file_exists(source) {
        return Err(MoveEpisodeFileError::FileNotFound(source.to_string()));
    }

    if source == destination {
        return Err(MoveEpisodeFileError::SameFilename(source.to_string()));
    }

    let relative_path = get_relative_path(input.series_path, destination)?;

    let mode = transfer.transfer_file(source, destination, input.mode, false)?;

    finish_transfer(disk, input, destination);

    Ok(TransferredEpisodeFile {
        relative_path,
        mode,
    })
}

/// Upstream `ValidatePath` plus the source checks of `TransferFile`, done
/// before a script import too.
pub fn check_transfer(
    disk: &dyn DiskProvider,
    input: &EpisodeFileTransfer<'_>,
) -> Result<(), MoveEpisodeFileError> {
    let (source, destination) = (input.source_path, input.destination_path);
    if !is_path_valid(destination, PathValidation::CurrentOs) {
        return Err(MoveEpisodeFileError::InvalidPath(destination.to_string()));
    }
    if !disk.file_exists(source) {
        return Err(MoveEpisodeFileError::FileNotFound(source.to_string()));
    }
    if source == destination {
        return Err(MoveEpisodeFileError::SameFilename(source.to_string()));
    }
    Ok(())
}

/// The end of upstream `TransferFile`, also after a script import: the
/// file date of `media_file`, the folders' last-write times and the
/// destination's permissions.
pub fn finish_transfer(disk: &dyn DiskProvider, input: &EpisodeFileTransfer<'_>, media_file: &str) {
    let destination = input.destination_path;
    change_file_date(disk, media_file, input.air_date, input.file_date);

    attributes::set_folder_last_write_time(disk, input.series_path, input.date_added);
    if input.season_folder {
        if let Some(season_folder) = get_directory_name(destination) {
            attributes::set_folder_last_write_time(disk, &season_folder, input.date_added);
        }
    }

    attributes::set_file_permissions(disk, input.permissions, destination);
}

/// The absolute path of an episode file (upstream
/// `episodeFile.Path ?? Path.Combine(series.Path, episodeFile.RelativePath)`).
pub fn episode_file_path(path: Option<&str>, series_path: &str, relative_path: &str) -> String {
    match path {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => combine(series_path, relative_path),
    }
}
