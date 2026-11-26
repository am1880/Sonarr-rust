//! Upstream `Messaging/Commands/Command.cs`, `CommandModel.cs` and the
//! status / priority / trigger / result enums.

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Map, Value};
use sonarr_db::repositories::providers::CommandRow;

use super::catalog::{self, CommandSpec};
use super::error::CommandError;
use crate::ids::CommandId;

macro_rules! command_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = ($wire:literal, $val:expr)),+ $(,)? } default $default:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            /// Every variant, in upstream declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The camelCase name upstream writes in JSON.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $wire,)+
                }
            }

            /// The integer upstream stores in the database.
            pub fn as_i32(self) -> i32 {
                match self {
                    $($name::$variant => $val,)+
                }
            }

            /// Inverse of [`Self::as_i32`].
            pub fn from_i32(value: i32) -> Option<Self> {
                $(if value == $val {
                    return Some($name::$variant);
                })+
                None
            }

            /// A name (any case) or integer, as `JsonStringEnumConverter`
            /// reads it.
            pub fn parse(value: &Value) -> Option<Self> {
                match value {
                    Value::String(s) => {
                        let s = s.trim();
                        $(if s.eq_ignore_ascii_case($wire) {
                            return Some($name::$variant);
                        })+
                        s.parse::<i32>().ok().and_then(Self::from_i32)
                    }
                    Value::Number(n) => n
                        .as_i64()
                        .and_then(|v| i32::try_from(v).ok())
                        .and_then(Self::from_i32),
                    _ => None,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                $name::$default
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

command_enum! {
    /// Upstream `CommandStatus`.
    CommandStatus {
        Queued = ("queued", 0),
        Started = ("started", 1),
        Completed = ("completed", 2),
        Failed = ("failed", 3),
        Aborted = ("aborted", 4),
        Cancelled = ("cancelled", 5),
        Orphaned = ("orphaned", 6),
    } default Queued
}

command_enum! {
    /// Upstream `CommandPriority`.
    CommandPriority {
        Normal = ("normal", 0),
        High = ("high", 1),
        Low = ("low", -1),
    } default Normal
}

command_enum! {
    /// Upstream `CommandTrigger`.
    CommandTrigger {
        Unspecified = ("unspecified", 0),
        Manual = ("manual", 1),
        Scheduled = ("scheduled", 2),
    } default Unspecified
}

command_enum! {
    /// Upstream `CommandResult` (v4 has no `Indeterminate`, but the column
    /// may hold it if the database was written by a newer upstream).
    CommandResult {
        Unknown = ("unknown", 0),
        Successful = ("successful", 1),
        Unsuccessful = ("unsuccessful", 2),
        Indeterminate = ("indeterminate", 3),
    } default Unknown
}

/// Names of the properties declared on upstream's abstract `Command`
/// (read case-insensitively; never part of a command's own fields).
pub(crate) const BASE_PROPERTIES: &[&str] = &[
    "sendUpdatesToClient",
    "updateScheduledTask",
    "completionMessage",
    "requiresDiskAccess",
    "isExclusive",
    "isLongRunning",
    "name",
    "lastExecutionTime",
    "lastStartTime",
    "trigger",
    "suppressMessages",
    "clientUserAgent",
];

/// A command object (upstream `Command` and its subclasses): the base
/// properties plus the command's own properties as camelCase JSON.
///
/// Use [`CommandBody::typed`] to read the command's own properties into a
/// typed struct (e.g. [`super::types::RefreshSeries`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandBody {
    /// Class name without `Command`, e.g. `RefreshSeries`.
    pub name: String,
    /// The command's own properties (camelCase keys), normalised through
    /// its typed body.
    pub fields: Map<String, Value>,
    /// Backing value of the settable `SendUpdatesToClient`; ignored when the
    /// command overrides it.
    pub send_updates_to_client_value: bool,
    pub last_execution_time: Option<DateTime<Utc>>,
    pub last_start_time: Option<DateTime<Utc>>,
    pub trigger: CommandTrigger,
    pub suppress_messages: bool,
    pub client_user_agent: Option<String>,
}

impl CommandBody {
    /// A command with default property values, as upstream's
    /// `Json.Deserialize("{}", commandType)`. Fails for unknown names.
    pub fn new(name: &str) -> Result<Self, CommandError> {
        Self::from_json(&Value::Object(Map::new()), Some(name))
    }

    /// Builds a command from a typed body.
    pub fn from_typed<T: super::types::CommandType>(body: &T) -> Result<Self, CommandError> {
        let value = serde_json::to_value(body)
            .map_err(|e| CommandError::InvalidBody(format!("{}: {e}", T::NAME)))?;
        Self::from_json(&value, Some(T::NAME))
    }

    /// Reads a command object. `name` overrides the JSON's `name` property
    /// (the API selects the class from the resource's `name`). Unknown names
    /// fail with [`CommandError::UnknownCommand`].
    pub fn from_json(value: &Value, name: Option<&str>) -> Result<Self, CommandError> {
        let empty = Map::new();
        let object = value.as_object().unwrap_or(&empty);
        let name = match name {
            Some(n) => n.to_string(),
            None => get_ci(object, "name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        };
        let spec =
            catalog::find(&name).ok_or_else(|| CommandError::UnknownCommand(name.clone()))?;
        Self::with_spec(spec, object)
    }

    /// Reads a stored command body (`Commands.Body`). Unknown names are kept
    /// as they are (upstream loads them as `UnknownCommand`, which is skipped
    /// when executed).
    pub fn from_stored(name: &str, value: &Value) -> Self {
        match Self::from_json(value, Some(name)) {
            Ok(body) => body,
            Err(_) => {
                let empty = Map::new();
                let object = value.as_object().unwrap_or(&empty);
                let mut body = Self::base_only(name, object);
                body.fields = object
                    .iter()
                    .filter(|(k, _)| !is_base_property(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                body
            }
        }
    }

    fn with_spec(
        spec: &'static CommandSpec,
        object: &Map<String, Value>,
    ) -> Result<Self, CommandError> {
        let mut own = Map::new();
        for (key, value) in object {
            if is_base_property(key) {
                continue;
            }
            // Read property names case-insensitively, as STJson does.
            let canonical = spec
                .fields()
                .find(|f| f.eq_ignore_ascii_case(key))
                .map(str::to_string)
                .unwrap_or_else(|| key.clone());
            own.insert(canonical, value.clone());
        }
        let fields = (spec.normalize)(Value::Object(own))
            .map_err(|e| CommandError::InvalidBody(format!("{}: {e}", spec.name)))?;
        let mut body = Self::base_only(spec.name, object);
        body.fields = fields;
        if spec.send_updates_to_client.is_some() {
            // A get-only override; the JSON value cannot set it.
            body.send_updates_to_client_value = false;
        }
        Ok(body)
    }

    fn base_only(name: &str, object: &Map<String, Value>) -> Self {
        let date = |key: &str| {
            get_ci(object, key)
                .and_then(Value::as_str)
                .and_then(parse_utc)
        };
        Self {
            name: name.to_string(),
            fields: Map::new(),
            send_updates_to_client_value: get_ci(object, "sendUpdatesToClient")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            last_execution_time: date("lastExecutionTime"),
            last_start_time: date("lastStartTime"),
            trigger: get_ci(object, "trigger")
                .and_then(CommandTrigger::parse)
                .unwrap_or_default(),
            suppress_messages: get_ci(object, "suppressMessages")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            client_user_agent: get_ci(object, "clientUserAgent")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }

    /// The command's definition; `None` for an unknown (stored) name.
    pub fn spec(&self) -> Option<&'static CommandSpec> {
        catalog::find(&self.name)
    }

    /// Whether the name matched no known command (upstream `UnknownCommand`).
    pub fn is_unknown(&self) -> bool {
        self.spec().is_none()
    }

    /// The command's own properties as a typed struct.
    pub fn typed<T: serde::de::DeserializeOwned>(&self) -> Result<T, CommandError> {
        serde_json::from_value(Value::Object(self.fields.clone()))
            .map_err(|e| CommandError::InvalidBody(format!("{}: {e}", self.name)))
    }

    /// Upstream `SendUpdatesToClient`.
    pub fn send_updates_to_client(&self) -> bool {
        match self.spec() {
            Some(spec) => spec
                .send_updates_to_client
                .unwrap_or(self.send_updates_to_client_value),
            // UnknownCommand overrides it with false.
            None => false,
        }
    }

    /// Sets the settable `SendUpdatesToClient` (no effect on overrides).
    pub fn set_send_updates_to_client(&mut self, value: bool) {
        self.send_updates_to_client_value = value;
    }

    /// Upstream `UpdateScheduledTask`.
    pub fn update_scheduled_task(&self) -> bool {
        match self.spec() {
            Some(spec) => (spec.update_scheduled_task)(self),
            None => true,
        }
    }

    /// Upstream `CompletionMessage`.
    pub fn completion_message(&self) -> Option<&'static str> {
        match self.spec() {
            Some(spec) => spec.completion_message,
            None => Some("Skipped"),
        }
    }

    /// Upstream `RequiresDiskAccess`.
    pub fn requires_disk_access(&self) -> bool {
        self.spec().is_some_and(|s| s.requires_disk_access)
    }

    /// Upstream `IsExclusive`.
    pub fn is_exclusive(&self) -> bool {
        self.spec().is_some_and(|s| s.is_exclusive)
    }

    /// Upstream `IsLongRunning`.
    pub fn is_long_running(&self) -> bool {
        self.spec().is_some_and(|s| s.is_long_running)
    }

    /// Full .NET type name (`NzbDrone.Core.Indexers.RssSyncCommand`), the
    /// value `ScheduledTasks.TypeName` holds.
    pub fn type_name(&self) -> String {
        match self.spec() {
            Some(spec) => spec.type_name(),
            None => "NzbDrone.Core.Messaging.Commands.UnknownCommand".to_string(),
        }
    }

    /// Computed properties declared on the command class itself (e.g.
    /// `BackupCommand.Type`).
    pub(crate) fn computed_fields(&self) -> Vec<(&'static str, Value)> {
        match self.spec() {
            Some(spec) => (spec.computed)(self),
            None => Vec::new(),
        }
    }

    /// The command object as upstream serialises it (polymorphic STJson:
    /// own properties, then the base properties; nulls omitted). This is
    /// both `Commands.Body` and `CommandResource.body`.
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        for (key, value) in &self.fields {
            if !value.is_null() {
                out.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in self.computed_fields() {
            out.insert(key.to_string(), value);
        }
        out.insert(
            "sendUpdatesToClient".into(),
            Value::Bool(self.send_updates_to_client()),
        );
        out.insert(
            "updateScheduledTask".into(),
            Value::Bool(self.update_scheduled_task()),
        );
        if let Some(message) = self.completion_message() {
            out.insert("completionMessage".into(), Value::String(message.into()));
        }
        out.insert(
            "requiresDiskAccess".into(),
            Value::Bool(self.requires_disk_access()),
        );
        out.insert("isExclusive".into(), Value::Bool(self.is_exclusive()));
        out.insert("isLongRunning".into(), Value::Bool(self.is_long_running()));
        out.insert("name".into(), Value::String(self.name.clone()));
        if let Some(t) = &self.last_execution_time {
            out.insert("lastExecutionTime".into(), Value::String(format_utc(t)));
        }
        if let Some(t) = &self.last_start_time {
            out.insert("lastStartTime".into(), Value::String(format_utc(t)));
        }
        out.insert(
            "trigger".into(),
            Value::String(self.trigger.as_str().into()),
        );
        out.insert(
            "suppressMessages".into(),
            Value::Bool(self.suppress_messages),
        );
        if let Some(agent) = &self.client_user_agent {
            out.insert("clientUserAgent".into(), Value::String(agent.clone()));
        }
        Value::Object(out)
    }
}

fn is_base_property(key: &str) -> bool {
    BASE_PROPERTIES.iter().any(|p| p.eq_ignore_ascii_case(key))
}

fn get_ci<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    object
        .get(key)
        .or_else(|| {
            object
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v)
        })
        .filter(|v| !v.is_null())
}

/// `yyyy-MM-ddTHH:mm:ssZ`, upstream's JSON date-time format.
pub fn format_utc(value: &DateTime<Utc>) -> String {
    value.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Reads an RFC 3339 date-time, or a zone-less one as UTC.
pub fn parse_utc(value: &str) -> Option<DateTime<Utc>> {
    let value = value.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(value) {
        return Some(dt.with_timezone(&Utc));
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
        .iter()
        .find_map(|fmt| chrono::NaiveDateTime::parse_from_str(value, fmt).ok())
        .map(|dt| dt.and_utc())
}

/// A tracked command (upstream `CommandModel`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandModel {
    pub id: CommandId,
    pub name: String,
    pub body: CommandBody,
    pub priority: CommandPriority,
    pub status: CommandStatus,
    pub result: CommandResult,
    pub queued_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration: Option<TimeDelta>,
    pub exception: Option<String>,
    pub trigger: CommandTrigger,
    /// Progress / completion message; not persisted.
    pub message: Option<String>,
}

impl CommandModel {
    /// The `Commands` row for this command.
    pub fn to_row(&self) -> CommandRow {
        CommandRow {
            id: self.id.get(),
            name: self.name.clone(),
            body: self.body.to_json(),
            priority: self.priority.as_i32(),
            status: self.status.as_i32(),
            result: self.result.as_i32(),
            queued_at: self.queued_at,
            started_at: self.started_at,
            ended_at: self.ended_at,
            duration: self.duration,
            exception: self.exception.clone(),
            trigger: self.trigger.as_i32(),
        }
    }

    /// Reads a `Commands` row.
    pub fn from_row(row: &CommandRow) -> Self {
        Self {
            id: CommandId::new(row.id),
            name: row.name.clone(),
            body: CommandBody::from_stored(&row.name, &row.body),
            priority: CommandPriority::from_i32(row.priority).unwrap_or_default(),
            status: CommandStatus::from_i32(row.status).unwrap_or_default(),
            result: CommandResult::from_i32(row.result).unwrap_or_default(),
            queued_at: row.queued_at,
            started_at: row.started_at,
            ended_at: row.ended_at,
            duration: row.duration,
            exception: row.exception.clone(),
            trigger: CommandTrigger::from_i32(row.trigger).unwrap_or_default(),
            message: None,
        }
    }
}

/// Upstream `string.SplitCamelCase()`: a space before every upper-case
/// letter except the first character (`RssSync` → `Rss Sync`).
pub fn split_camel_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    for (i, c) in input.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}
