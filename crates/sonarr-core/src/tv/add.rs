//! Upstream `Tv/AddSeriesService.cs` and `AddSeriesValidator.cs` (with the
//! path validators it chains: `PathValidator`, `RootFolderValidator`,
//! `SeriesPathValidator`, `SeriesAncestorValidator`, plus
//! `SeriesExistsValidator`).

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use sonarr_metadata::SeriesMetadataSource;
use sonarr_parser::Language;

use super::error::{TvError, TvResult};
use super::mapping::{map_metadata_error, map_series, metadata_language_code};
use super::ports::{RootFolderLookup, SeriesFolderNamer};
use super::series_service::SeriesService;
use super::title::{clean_title, normalize_sort_title};
use crate::disk::path_ext::{combine, is_parent_path, is_path_valid, path_equals, PathValidation};
use crate::ids::SeriesId;
use crate::models::{MonitorType, Series};

/// One failed rule, with upstream's property name and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddSeriesValidationFailure {
    /// The metadata source does not know the TVDB id.
    SeriesNotFound { tvdb_id: i32, path: String },
    /// `PathValidator`.
    InvalidPath { path: String },
    /// `RootFolderValidator`.
    PathIsRootFolder { path: String },
    /// `SeriesPathValidator`.
    PathUsedByOtherSeries { path: String },
    /// `SeriesAncestorValidator`.
    PathIsAncestorOfSeries { path: String },
    /// `SeriesExistsValidator`.
    SeriesExists { tvdb_id: i32 },
}

impl AddSeriesValidationFailure {
    /// Upstream `ValidationFailure.PropertyName`.
    pub fn property(&self) -> &'static str {
        match self {
            Self::SeriesNotFound { .. } | Self::SeriesExists { .. } => "TvdbId",
            _ => "Path",
        }
    }
}

impl fmt::Display for AddSeriesValidationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SeriesNotFound { path, .. } => {
                write!(f, "A series with this ID was not found. Path: {path}")
            }
            Self::InvalidPath { path } => write!(f, "Invalid Path: '{path}'"),
            Self::PathIsRootFolder { path } => {
                write!(f, "Path '{path}' is already configured as a root folder")
            }
            Self::PathUsedByOtherSeries { path } => {
                write!(f, "Path '{path}' is already configured for another series")
            }
            Self::PathIsAncestorOfSeries { path } => {
                write!(f, "Path '{path}' is an ancestor of an existing series")
            }
            Self::SeriesExists { .. } => write!(f, "This series has already been added"),
        }
    }
}

/// Upstream `AddSeriesValidator`: the path rules, stopping at the first
/// failure (`CascadeMode.Stop`).
pub fn validate_series_path(
    series_id: SeriesId,
    path: &str,
    root_folder_paths: &[String],
    existing_series_paths: &[(SeriesId, String)],
) -> Option<AddSeriesValidationFailure> {
    let owned = || path.to_string();

    if !is_path_valid(path, PathValidation::CurrentOs) {
        return Some(AddSeriesValidationFailure::InvalidPath { path: owned() });
    }

    if root_folder_paths
        .iter()
        .any(|r| is_path_valid(r, PathValidation::CurrentOs) && path_equals(r, path))
    {
        return Some(AddSeriesValidationFailure::PathIsRootFolder { path: owned() });
    }

    if existing_series_paths.iter().any(|(id, p)| {
        *id != series_id && is_path_valid(p, PathValidation::CurrentOs) && path_equals(p, path)
    }) {
        return Some(AddSeriesValidationFailure::PathUsedByOtherSeries { path: owned() });
    }

    if existing_series_paths
        .iter()
        .any(|(_, p)| is_parent_path(path, p))
    {
        return Some(AddSeriesValidationFailure::PathIsAncestorOfSeries { path: owned() });
    }

    None
}

/// Upstream `Series.ApplyChanges`: the user-chosen fields of `new_series`
/// applied over the metadata result.
pub fn apply_new_series_choices(mut from_metadata: Series, new_series: &Series) -> Series {
    from_metadata.tvdb_id = new_series.tvdb_id;
    // Seasons passed in win, otherwise the metadata seasons are kept.
    if !new_series.seasons.is_empty() {
        from_metadata.seasons.clone_from(&new_series.seasons);
    }
    from_metadata.path.clone_from(&new_series.path);
    from_metadata.quality_profile_id = new_series.quality_profile_id;
    from_metadata.season_folder = new_series.season_folder;
    from_metadata.monitored = new_series.monitored;
    from_metadata.monitor_new_items = new_series.monitor_new_items;
    from_metadata.series_type = new_series.series_type;
    from_metadata
        .root_folder_path
        .clone_from(&new_series.root_folder_path);
    from_metadata.tags.clone_from(&new_series.tags);
    from_metadata.add_options = new_series.add_options;
    from_metadata
        .season_type
        .clone_from(&new_series.season_type);
    from_metadata
}

/// Upstream `SetPropertiesAndValidate` without the validation: path from
/// root folder + series folder when none was given, clean and sort titles,
/// `Added`, and `Monitored = false` for monitor type `None`.
pub fn set_add_defaults(series: &mut Series, namer: &dyn SeriesFolderNamer, now: DateTime<Utc>) {
    if series.path.trim().is_empty() {
        let folder = namer.series_folder(series);
        series.path = combine(
            series.root_folder_path.as_deref().unwrap_or_default(),
            &folder,
        );
    }

    series.clean_title = clean_title(&series.title);
    series.sort_title = normalize_sort_title(&series.title, series.tvdb_id);
    series.added = now;

    if series
        .add_options
        .is_some_and(|o| o.monitor == MonitorType::None)
    {
        series.monitored = false;
    }
}

/// Upstream `AddSeriesService`.
pub struct AddSeriesService {
    pub metadata: Arc<dyn SeriesMetadataSource>,
    pub series_service: Arc<SeriesService>,
    pub root_folders: Arc<dyn RootFolderLookup>,
    pub namer: Arc<dyn SeriesFolderNamer>,
}

impl AddSeriesService {
    async fn add_metadata(&self, new_series: &Series, language: Language) -> TvResult<Series> {
        let season_type = new_series
            .season_type
            .clone()
            .unwrap_or_else(|| sonarr_metadata::SEASON_TYPE_OFFICIAL.to_string());

        let info = self
            .metadata
            .get_series_info(
                new_series.tvdb_id,
                metadata_language_code(language),
                &season_type,
            )
            .await
            .map_err(map_metadata_error);

        let info = match info {
            Ok(info) => info,
            Err(TvError::MetadataSeriesNotFound(_)) => {
                tracing::error!(
                    "Series {} with TVDB ID {} was not found, it may have been removed from TheTVDB. Path: {}",
                    new_series,
                    new_series.tvdb_id,
                    new_series.path
                );
                return Err(TvError::Validation(vec![
                    AddSeriesValidationFailure::SeriesNotFound {
                        tvdb_id: new_series.tvdb_id,
                        path: new_series.path.clone(),
                    },
                ]));
            }
            Err(e) => return Err(e),
        };

        Ok(apply_new_series_choices(
            map_series(&info.series),
            new_series,
        ))
    }

    async fn set_properties_and_validate(
        &self,
        mut series: Series,
        now: DateTime<Utc>,
    ) -> TvResult<Series> {
        set_add_defaults(&mut series, self.namer.as_ref(), now);

        let roots = self.root_folders.all_paths().await?;
        let paths = self.series_service.series.all_paths().await?;

        if let Some(failure) = validate_series_path(series.id, &series.path, &roots, &paths) {
            return Err(TvError::Validation(vec![failure]));
        }

        Ok(series)
    }

    /// Upstream `AddSeries(series)`. `language` is the metadata language
    /// (upstream `Series.Language`). Also rejects a TVDB id that is already
    /// in the library (upstream's API `SeriesExistsValidator`).
    pub async fn add_series(
        &self,
        new_series: Series,
        language: Language,
        now: DateTime<Utc>,
    ) -> TvResult<Series> {
        let existing = self.series_service.series.all_tvdb_ids().await?;
        if existing.iter().any(|(_, tvdb)| *tvdb == new_series.tvdb_id) {
            return Err(TvError::Validation(vec![
                AddSeriesValidationFailure::SeriesExists {
                    tvdb_id: new_series.tvdb_id,
                },
            ]));
        }

        let series = self.add_metadata(&new_series, language).await?;
        let series = self.set_properties_and_validate(series, now).await?;

        tracing::info!("Adding Series {} Path: [{}]", series, series.path);
        self.series_service.add_series(series).await
    }

    /// Upstream `AddSeries(list, ignoreErrors)`: series already in the
    /// library or repeated in the list are skipped; with `ignore_errors`,
    /// series failing validation are skipped too.
    pub async fn add_many_series(
        &self,
        new_series: Vec<(Series, Language)>,
        ignore_errors: bool,
        now: DateTime<Utc>,
    ) -> TvResult<Vec<Series>> {
        let existing = self.series_service.series.all_tvdb_ids().await?;
        let mut to_add: Vec<Series> = Vec::new();

        for (s, language) in new_series {
            let result = match self.add_metadata(&s, language).await {
                Ok(series) => self.set_properties_and_validate(series, now).await,
                Err(e) => Err(e),
            };

            let series = match result {
                Ok(series) => series,
                Err(TvError::Validation(failures)) if ignore_errors => {
                    tracing::debug!(
                        "Series {} with TVDB ID {} was not added due to validation failures. {:?}",
                        s,
                        s.tvdb_id,
                        failures
                    );
                    continue;
                }
                Err(e) => return Err(e),
            };

            if existing.iter().any(|(_, tvdb)| *tvdb == series.tvdb_id) {
                tracing::debug!(
                    "TVDB ID {} was not added due to validation failure: Series {} already exists in database",
                    s.tvdb_id,
                    s
                );
                continue;
            }

            if to_add.iter().any(|a| a.tvdb_id == series.tvdb_id) {
                tracing::trace!(
                    "TVDB ID {} was already added from another import list, not adding series {} again",
                    s.tvdb_id,
                    s
                );
                continue;
            }

            to_add.push(series);
        }

        self.series_service.add_many_series(to_add).await
    }
}
