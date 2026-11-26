//! Every command class of upstream v4 (`KnownTypes.GetImplementations(typeof
//! (Command))`): its namespace, its overridden scheduling properties and
//! how its own properties are read.

use serde_json::{Map, Value};

use super::model::{CommandBody, CommandTrigger};
use super::types::{self, CommandType};

/// One command class.
pub struct CommandSpec {
    /// Class name without `Command`, e.g. `RssSync`.
    pub name: &'static str,
    /// .NET namespace, e.g. `NzbDrone.Core.Indexers`.
    pub namespace: &'static str,
    /// `Some` when the class overrides `SendUpdatesToClient`.
    pub send_updates_to_client: Option<bool>,
    pub requires_disk_access: bool,
    pub is_exclusive: bool,
    pub is_long_running: bool,
    /// `CompletionMessage` (base: null).
    pub completion_message: Option<&'static str>,
    /// `UpdateScheduledTask` (base: true).
    pub update_scheduled_task: fn(&CommandBody) -> bool,
    /// Computed properties declared on the class (e.g. `BackupCommand.Type`).
    pub computed: fn(&CommandBody) -> Vec<(&'static str, Value)>,
    /// Public properties declared on the class, in declaration order,
    /// including overridden base properties (what `CommandEqualityComparer`
    /// walks).
    pub declared: &'static [&'static str],
    /// Reads the own properties through the typed body (defaults filled in).
    pub normalize: fn(Value) -> Result<Map<String, Value>, serde_json::Error>,
}

impl CommandSpec {
    /// Full .NET type name (`ScheduledTasks.TypeName`).
    pub fn type_name(&self) -> String {
        format!("{}.{}Command", self.namespace, self.name)
    }

    /// Whether `property` (camelCase) is one of the class's own properties.
    pub fn has_field(&self, property: &str) -> bool {
        self.declared
            .iter()
            .any(|d| d.eq_ignore_ascii_case(property))
    }

    /// Own property names (without overridden base properties).
    pub fn fields(&self) -> impl Iterator<Item = &'static str> {
        self.declared
            .iter()
            .copied()
            .filter(|d| !super::model::BASE_PROPERTIES.contains(d))
    }
}

impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSpec")
            .field("name", &self.name)
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

fn normalize<T: CommandType>(value: Value) -> Result<Map<String, Value>, serde_json::Error> {
    let typed: T = serde_json::from_value(value)?;
    match serde_json::to_value(typed)? {
        Value::Object(map) => Ok(map),
        _ => Ok(Map::new()),
    }
}

/// `RefreshSeriesCommand.SeriesId`: a write-only property that adds its
/// value to an empty `SeriesIds`.
fn normalize_refresh_series(value: Value) -> Result<Map<String, Value>, serde_json::Error> {
    let mut value = value;
    let series_id = value
        .as_object_mut()
        .and_then(|o| o.remove("seriesId"))
        .filter(|v| !v.is_null());
    let mut typed: types::RefreshSeries = serde_json::from_value(value)?;
    if let Some(id) = series_id {
        if typed.series_ids.is_empty() {
            typed.series_ids.push(serde_json::from_value(id)?);
        }
    }
    match serde_json::to_value(typed)? {
        Value::Object(map) => Ok(map),
        _ => Ok(Map::new()),
    }
}

fn always(_: &CommandBody) -> bool {
    true
}

fn no_computed(_: &CommandBody) -> Vec<(&'static str, Value)> {
    Vec::new()
}

fn refresh_series_updates_task(body: &CommandBody) -> bool {
    body.fields
        .get("seriesIds")
        .and_then(Value::as_array)
        .is_none_or(|ids| ids.is_empty())
}

fn import_list_sync_updates_task(body: &CommandBody) -> bool {
    body.fields.get("definitionId").is_none_or(Value::is_null)
}

/// `BackupCommand.Type`: `scheduled` when the trigger is scheduled, else
/// `manual`.
fn backup_type(body: &CommandBody) -> &'static str {
    if body.trigger == CommandTrigger::Scheduled {
        "scheduled"
    } else {
        "manual"
    }
}

fn backup_updates_task(body: &CommandBody) -> bool {
    backup_type(body) == "scheduled"
}

fn backup_computed(body: &CommandBody) -> Vec<(&'static str, Value)> {
    vec![("type", Value::String(backup_type(body).into()))]
}

const SEND: &str = "sendUpdatesToClient";
const DISK: &str = "requiresDiskAccess";
const LONG: &str = "isLongRunning";
const EXCLUSIVE: &str = "isExclusive";
const UPDATE_TASK: &str = "updateScheduledTask";
const COMPLETION: &str = "completionMessage";

macro_rules! spec {
    ($ty:ident, $ns:literal $(, $key:ident = $value:expr)* ; [$($declared:expr),* $(,)?]) => {{
        #[allow(unused_mut)]
        let mut spec = CommandSpec {
            name: <types::$ty as CommandType>::NAME,
            namespace: $ns,
            send_updates_to_client: None,
            requires_disk_access: false,
            is_exclusive: false,
            is_long_running: false,
            completion_message: None,
            update_scheduled_task: always,
            computed: no_computed,
            declared: &[$($declared),*],
            normalize: normalize::<types::$ty>,
        };
        $(spec.$key = $value;)*
        spec
    }};
}

/// Every known command, in no particular order.
pub static COMMANDS: std::sync::LazyLock<Vec<CommandSpec>> = std::sync::LazyLock::new(|| {
    vec![
        spec!(Backup, "NzbDrone.Core.Backup",
            send_updates_to_client = Some(true),
            update_scheduled_task = backup_updates_task,
            computed = backup_computed;
            ["type", SEND, UPDATE_TASK]),
        spec!(ClearBlocklist, "NzbDrone.Core.Blocklisting",
            send_updates_to_client = Some(true); [SEND]),
        spec!(ResetApiKey, "NzbDrone.Core.Configuration",
            send_updates_to_client = Some(true); [SEND]),
        spec!(UpdateSceneMapping, "NzbDrone.Core.DataAugmentation.Scene"; []),
        spec!(CheckForFinishedDownload, "NzbDrone.Core.Download"; []),
        spec!(ProcessMonitoredDownloads, "NzbDrone.Core.Download",
            requires_disk_access = true,
            is_long_running = true; [DISK, LONG]),
        spec!(RefreshMonitoredDownloads, "NzbDrone.Core.Download"; []),
        spec!(CheckHealth, "NzbDrone.Core.HealthCheck"; []),
        spec!(Housekeeping, "NzbDrone.Core.Housekeeping"; []),
        spec!(ImportListSync, "NzbDrone.Core.ImportLists",
            send_updates_to_client = Some(true),
            update_scheduled_task = import_list_sync_updates_task;
            ["definitionId", SEND, UPDATE_TASK]),
        spec!(CutoffUnmetEpisodeSearch, "NzbDrone.Core.IndexerSearch",
            send_updates_to_client = Some(true); ["seriesId", "monitored", SEND]),
        spec!(EpisodeSearch, "NzbDrone.Core.IndexerSearch",
            send_updates_to_client = Some(true); ["episodeIds", SEND]),
        spec!(MissingEpisodeSearch, "NzbDrone.Core.IndexerSearch",
            send_updates_to_client = Some(true); ["seriesId", "monitored", SEND]),
        spec!(SeasonSearch, "NzbDrone.Core.IndexerSearch",
            send_updates_to_client = Some(true); ["seriesId", "seasonNumber", SEND]),
        spec!(SeriesSearch, "NzbDrone.Core.IndexerSearch",
            send_updates_to_client = Some(true); ["seriesId", SEND]),
        spec!(RssSync, "NzbDrone.Core.Indexers",
            send_updates_to_client = Some(true),
            is_long_running = true; [SEND, LONG]),
        spec!(ClearLog, "NzbDrone.Core.Instrumentation.Commands",
            send_updates_to_client = Some(true); [SEND]),
        spec!(DeleteLogFiles, "NzbDrone.Core.Instrumentation.Commands",
            send_updates_to_client = Some(true); [SEND]),
        spec!(DeleteUpdateLogFiles, "NzbDrone.Core.Instrumentation.Commands",
            send_updates_to_client = Some(true); [SEND]),
        spec!(Restart, "NzbDrone.Core.Lifecycle.Commands"; []),
        spec!(Shutdown, "NzbDrone.Core.Lifecycle.Commands"; []),
        spec!(CleanUpRecycleBin, "NzbDrone.Core.MediaFiles.Commands"; []),
        spec!(DownloadedEpisodesScan, "NzbDrone.Core.MediaFiles.Commands",
            requires_disk_access = true,
            is_long_running = true;
            ["path", "downloadClientId", "importMode", DISK, LONG]),
        spec!(RenameFiles, "NzbDrone.Core.MediaFiles.Commands",
            send_updates_to_client = Some(true),
            requires_disk_access = true; ["seriesId", "files", SEND, DISK]),
        spec!(RenameSeries, "NzbDrone.Core.MediaFiles.Commands",
            send_updates_to_client = Some(true),
            requires_disk_access = true; ["seriesIds", SEND, DISK]),
        spec!(RescanSeries, "NzbDrone.Core.MediaFiles.Commands",
            send_updates_to_client = Some(true); ["seriesId", SEND]),
        spec!(ManualImport, "NzbDrone.Core.MediaFiles.EpisodeImport.Manual",
            send_updates_to_client = Some(true),
            requires_disk_access = true; ["files", SEND, DISK, "importMode"]),
        spec!(MessagingCleanup, "NzbDrone.Core.Messaging.Commands"; []),
        spec!(Test, "NzbDrone.Core.Messaging.Commands",
            send_updates_to_client = Some(true); ["duration", SEND]),
        spec!(ResetQualityDefinitions, "NzbDrone.Core.Qualities.Commands"; ["resetTitles"]),
        spec!(BulkMoveSeries, "NzbDrone.Core.Tv.Commands",
            send_updates_to_client = Some(true),
            requires_disk_access = true;
            ["series", "destinationRootFolder", SEND, DISK]),
        spec!(MoveSeries, "NzbDrone.Core.Tv.Commands",
            send_updates_to_client = Some(true),
            requires_disk_access = true;
            ["seriesId", "sourcePath", "destinationPath", SEND, DISK]),
        spec!(RefreshSeries, "NzbDrone.Core.Tv.Commands",
            send_updates_to_client = Some(true),
            update_scheduled_task = refresh_series_updates_task,
            is_long_running = true,
            completion_message = Some("Completed"),
            normalize = normalize_refresh_series;
            ["seriesIds", "isNewSeries", SEND, UPDATE_TASK, LONG, COMPLETION]),
        spec!(ApplicationUpdateCheck, "NzbDrone.Core.Update.Commands",
            send_updates_to_client = Some(true);
            [SEND, COMPLETION, "installMajorUpdate"]),
        spec!(ApplicationUpdate, "NzbDrone.Core.Update.Commands",
            send_updates_to_client = Some(true),
            is_exclusive = true; ["installMajorUpdate", SEND, EXCLUSIVE]),
    ]
});

/// Looks a command up by name, ignoring case. Accepts the bare name
/// (`RssSync`), the class name (`RssSyncCommand`) or the full type name
/// (`NzbDrone.Core.Indexers.RssSyncCommand`), as upstream's `GetCommand`
/// and `CommandController.StartCommand` do.
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    let short = name.rsplit('.').next().unwrap_or(name).trim();
    let without_suffix = strip_suffix_ci(short, "Command").unwrap_or(short);
    COMMANDS
        .iter()
        .find(|spec| spec.name.eq_ignore_ascii_case(without_suffix))
}

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() > suffix.len() && s.is_char_boundary(s.len() - suffix.len()) {
        let (head, tail) = s.split_at(s.len() - suffix.len());
        if tail.eq_ignore_ascii_case(suffix) {
            return Some(head);
        }
    }
    None
}

/// Every known command name (without `Command`), sorted.
pub fn names() -> Vec<&'static str> {
    let mut names: Vec<_> = COMMANDS.iter().map(|s| s.name).collect();
    names.sort_unstable();
    names
}
