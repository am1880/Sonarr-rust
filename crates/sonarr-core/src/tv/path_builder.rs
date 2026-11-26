//! Upstream `Tv/SeriesPathBuilder.cs`.

use std::sync::Arc;

use super::error::{TvError, TvResult};
use super::ports::{RootFolderLookup, SeriesFolderNamer};
use crate::disk::path_ext::{
    combine, get_directory_name_component, get_relative_path, is_parent_path,
};
use crate::models::Series;

/// The folder of `series_path` relative to its root folder (upstream
/// `GetExistingRelativePath`): relative to `best_root_folder` when it is a
/// parent, otherwise just the series folder's name.
pub fn existing_relative_path(series_path: &str, best_root_folder: Option<&str>) -> String {
    if let Some(root) = best_root_folder {
        if is_parent_path(root, series_path) {
            if let Ok(relative) = get_relative_path(root, series_path) {
                return relative;
            }
        }
    }

    let directory_name = get_directory_name_component(series_path).unwrap_or_default();
    tracing::warn!(
        "Unable to get relative path for series path {}, using series folder name {}",
        series_path,
        directory_name
    );
    directory_name
}

/// Upstream `IBuildSeriesPaths`: the series path under its
/// `RootFolderPath`.
#[derive(Clone)]
pub struct SeriesPathBuilder {
    pub namer: Arc<dyn SeriesFolderNamer>,
    pub root_folders: Arc<dyn RootFolderLookup>,
}

impl SeriesPathBuilder {
    pub fn new(namer: Arc<dyn SeriesFolderNamer>, root_folders: Arc<dyn RootFolderLookup>) -> Self {
        Self {
            namer,
            root_folders,
        }
    }

    /// Upstream `BuildPath`. With `use_existing_relative_folder` and an
    /// existing path, keeps the series' folder structure relative to its
    /// current root folder; otherwise builds the folder name.
    pub async fn build_path(
        &self,
        series: &Series,
        use_existing_relative_folder: bool,
    ) -> TvResult<String> {
        let root = series
            .root_folder_path
            .as_deref()
            .filter(|r| !r.trim().is_empty())
            .ok_or(TvError::RootFolderNotProvided)?;

        if use_existing_relative_folder && !series.path.trim().is_empty() {
            let best = self
                .root_folders
                .best_root_folder_path(&series.path)
                .await?;
            let relative = existing_relative_path(&series.path, best.as_deref());
            return Ok(combine(root, &relative));
        }

        Ok(combine(root, &self.namer.series_folder(series)))
    }
}
