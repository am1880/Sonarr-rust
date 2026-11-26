//! Typed bodies of upstream v4's commands (the own properties of each
//! `*Command` class, camelCase, nulls omitted).
//!
//! Handlers read them with [`super::CommandBody::typed`]; code that queues a
//! command builds one and passes it to [`super::CommandBody::from_typed`].

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};

/// A typed command body; `NAME` is the class name without `Command`.
pub trait CommandType: Serialize + DeserializeOwned + Default {
    const NAME: &'static str;
}

/// Upstream `ImportMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportMode {
    #[default]
    Auto,
    Move,
    Copy,
}

impl ImportMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Move => "move",
            Self::Copy => "copy",
        }
    }
}

impl Serialize for ImportMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ImportMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let parsed = match &value {
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "auto" | "0" => Some(Self::Auto),
                "move" | "1" => Some(Self::Move),
                "copy" | "2" => Some(Self::Copy),
                _ => None,
            },
            Value::Number(n) => match n.as_i64() {
                Some(0) => Some(Self::Auto),
                Some(1) => Some(Self::Move),
                Some(2) => Some(Self::Copy),
                _ => None,
            },
            _ => None,
        };
        parsed.ok_or_else(|| serde::de::Error::custom(format!("unknown ImportMode {value}")))
    }
}

macro_rules! unit_commands {
    ($($(#[$meta:meta])* $name:ident),+ $(,)?) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
            pub struct $name {}

            impl CommandType for $name {
                const NAME: &'static str = stringify!($name);
            }
        )+
    };
}

unit_commands!(
    /// `BackupCommand` (its computed `type` is added by the catalog).
    Backup,
    ClearBlocklist,
    ResetApiKey,
    UpdateSceneMapping,
    CheckForFinishedDownload,
    ProcessMonitoredDownloads,
    RefreshMonitoredDownloads,
    CheckHealth,
    Housekeeping,
    RssSync,
    ClearLog,
    DeleteLogFiles,
    DeleteUpdateLogFiles,
    Restart,
    Shutdown,
    CleanUpRecycleBin,
    MessagingCleanup,
);

macro_rules! command {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        command!(@impl [Default] $(#[$meta])* $name { $($(#[$fmeta])* $field: $ty),* });
    };
    (custom_default $(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        command!(@impl [] $(#[$meta])* $name { $($(#[$fmeta])* $field: $ty),* });
    };
    (@impl [$($default:ident)?] $(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty),* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize $(, $default)?)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name {
            $($(#[$fmeta])* pub $field: $ty,)*
        }

        impl CommandType for $name {
            const NAME: &'static str = stringify!($name);
        }
    };
}

command!(
    /// `ImportListSyncCommand`.
    ImportListSync {
        #[serde(skip_serializing_if = "Option::is_none")]
        definition_id: Option<i32>,
    }
);

command!(
    custom_default
    /// `CutoffUnmetEpisodeSearchCommand` (`monitored` defaults to true).
    CutoffUnmetEpisodeSearch {
        #[serde(skip_serializing_if = "Option::is_none")]
        series_id: Option<SeriesId>,
        monitored: bool,
    }
);

command!(
    custom_default
    /// `MissingEpisodeSearchCommand` (`monitored` defaults to true).
    MissingEpisodeSearch {
        #[serde(skip_serializing_if = "Option::is_none")]
        series_id: Option<SeriesId>,
        monitored: bool,
    }
);

impl Default for CutoffUnmetEpisodeSearch {
    fn default() -> Self {
        Self {
            series_id: None,
            monitored: true,
        }
    }
}

impl Default for MissingEpisodeSearch {
    fn default() -> Self {
        Self {
            series_id: None,
            monitored: true,
        }
    }
}

command!(
    /// `EpisodeSearchCommand`.
    EpisodeSearch {
        #[serde(skip_serializing_if = "Option::is_none")]
        episode_ids: Option<Vec<EpisodeId>>,
    }
);

command!(
    /// `SeasonSearchCommand`.
    SeasonSearch {
        series_id: SeriesId,
        season_number: i32,
    }
);

command!(
    /// `SeriesSearchCommand`.
    SeriesSearch { series_id: SeriesId }
);

command!(
    /// `DownloadedEpisodesScanCommand` (properties used by third-party apps).
    DownloadedEpisodesScan {
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        download_client_id: Option<String>,
        import_mode: ImportMode,
    }
);

command!(
    /// `RenameFilesCommand`.
    RenameFiles {
        series_id: SeriesId,
        #[serde(skip_serializing_if = "Option::is_none")]
        files: Option<Vec<EpisodeFileId>>,
    }
);

command!(
    /// `RenameSeriesCommand`.
    RenameSeries { series_ids: Vec<SeriesId> }
);

command!(
    /// `RescanSeriesCommand`.
    RescanSeries {
        #[serde(skip_serializing_if = "Option::is_none")]
        series_id: Option<SeriesId>,
    }
);

/// Upstream `ManualImportFile` (equal when the paths are equal). Nested
/// documents are kept as JSON.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ManualImportFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_name: Option<String>,
    pub series_id: SeriesId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode_ids: Option<Vec<EpisodeId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode_file_id: Option<EpisodeFileId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub languages: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    pub indexer_flags: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_type: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_id: Option<String>,
}

command!(
    /// `ManualImportCommand`.
    ManualImport {
        #[serde(skip_serializing_if = "Option::is_none")]
        files: Option<Vec<ManualImportFile>>,
        import_mode: ImportMode,
    }
);

command!(
    /// `ResetQualityDefinitionsCommand`.
    ResetQualityDefinitions { reset_titles: bool }
);

/// Upstream `BulkMoveSeries` (equal when the series ids are equal).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BulkMoveSeriesItem {
    pub series_id: SeriesId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
}

command!(
    /// `BulkMoveSeriesCommand`.
    BulkMoveSeries {
        #[serde(skip_serializing_if = "Option::is_none")]
        series: Option<Vec<BulkMoveSeriesItem>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        destination_root_folder: Option<String>,
    }
);

command!(
    /// `MoveSeriesCommand`.
    MoveSeries {
        series_id: SeriesId,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        destination_path: Option<String>,
    }
);

command!(
    /// `RefreshSeriesCommand`. On input, a `seriesId` is added to an empty
    /// `seriesIds` (upstream's write-only `SeriesId` property).
    RefreshSeries {
        series_ids: Vec<SeriesId>,
        is_new_series: bool,
    }
);

command!(
    /// `ApplicationUpdateCheckCommand`.
    ApplicationUpdateCheck { install_major_update: bool }
);

command!(
    /// `ApplicationUpdateCommand`.
    ApplicationUpdate { install_major_update: bool }
);

command!(
    custom_default
    /// `TestCommand` (sleeps `duration` milliseconds).
    Test { duration: i32 }
);

impl Default for Test {
    fn default() -> Self {
        Self { duration: 4000 }
    }
}
