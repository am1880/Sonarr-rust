//! Enums and small value types used by the configuration, with upstream's
//! string forms (`NzbDrone.Core.Authentication.AuthenticationType`,
//! `AuthenticationRequiredType`, `NzbDrone.Core.Update.UpdateMechanism`,
//! `NzbDrone.Common.Instrumentation.ConsoleLogFormat` and NLog's log levels).

use std::fmt;
use std::str::FromStr;

/// Parses an upstream .NET enum value the way `Enum.Parse(type, value, ignoreCase: true)`
/// does: by (case-insensitive) name, or by its numeric value.
fn parse_dotnet_enum<T: Copy>(value: &str, table: &[(&str, i64, T)]) -> Option<T> {
    let value = value.trim();
    if let Ok(number) = value.parse::<i64>() {
        return table
            .iter()
            .find(|(_, n, _)| *n == number)
            .map(|(_, _, v)| *v);
    }
    table
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, _, v)| *v)
}

/// Error returned when a string is not a valid value of a configuration enum.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("'{value}' is not a valid {kind}")]
pub struct ParseEnumError {
    pub kind: &'static str,
    pub value: String,
}

macro_rules! dotnet_enum {
    (
        $(#[$meta:meta])*
        $name:ident, $kind:literal {
            $( $(#[$vmeta:meta])* $variant:ident = $num:literal => $text:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant ),+
        }

        impl $name {
            const TABLE: &'static [(&'static str, i64, $name)] =
                &[ $( ($text, $num, $name::$variant) ),+ ];

            /// Upstream's `ToString()` form (PascalCase), as written to `config.xml`.
            pub fn as_str(self) -> &'static str {
                match self { $( $name::$variant => $text ),+ }
            }

            /// Upstream's numeric value of the enum member.
            pub fn as_i32(self) -> i32 {
                match self { $( $name::$variant => $num ),+ }
            }
        }

        impl FromStr for $name {
            type Err = ParseEnumError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                parse_dotnet_enum(s, Self::TABLE).ok_or_else(|| ParseEnumError {
                    kind: $kind,
                    value: s.to_string(),
                })
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

dotnet_enum! {
    /// `AuthenticationType` (`AuthenticationMethod` in `config.xml`).
    AuthenticationType, "authentication method" {
        None = 0 => "None",
        /// Obsolete upstream; always converted to [`AuthenticationType::Forms`].
        Basic = 1 => "Basic",
        Forms = 2 => "Forms",
        External = 3 => "External",
        Oidc = 4 => "Oidc",
    }
}

dotnet_enum! {
    /// `AuthenticationRequiredType` (`AuthenticationRequired` in `config.xml`).
    AuthenticationRequiredType, "authentication required type" {
        Enabled = 0 => "Enabled",
        DisabledForLocalAddresses = 1 => "DisabledForLocalAddresses",
        DisabledForLocalhost = 2 => "DisabledForLocalhost",
    }
}

dotnet_enum! {
    /// `UpdateMechanism` (`UpdateMechanism` in `config.xml`).
    UpdateMechanism, "update mechanism" {
        BuiltIn = 0 => "BuiltIn",
        Script = 1 => "Script",
        External = 10 => "External",
        Apt = 11 => "Apt",
        Docker = 12 => "Docker",
    }
}

dotnet_enum! {
    /// `ConsoleLogFormat` (`ConsoleLogFormat` in `config.xml`).
    ConsoleLogFormat, "console log format" {
        Standard = 0 => "Standard",
        Clef = 1 => "Clef",
    }
}

/// NLog log level, as used for `LogLevel`, `ConsoleLogLevel` and `SyslogLevel`.
///
/// Upstream stores these as lowercase strings (`"info"`, `"debug"`, `"trace"`)
/// and parses them with NLog's `LogLevel.FromString`, which is case-insensitive.
/// Ordering follows NLog: `Trace < Debug < Info < Warn < Error < Fatal < Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
    Off,
}

impl LogLevel {
    /// The lowercase form upstream writes to `config.xml`.
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
            LogLevel::Fatal => "fatal",
            LogLevel::Off => "off",
        }
    }
}

impl FromStr for LogLevel {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // NLog's LogLevel.FromString also accepts the Microsoft.Extensions.Logging aliases.
        let level = match s.trim().to_ascii_lowercase().as_str() {
            "trace" | "verbose" => LogLevel::Trace,
            "debug" => LogLevel::Debug,
            "info" | "information" => LogLevel::Info,
            "warn" | "warning" => LogLevel::Warn,
            "error" => LogLevel::Error,
            "fatal" | "critical" => LogLevel::Fatal,
            "off" | "none" => LogLevel::Off,
            _ => {
                return Err(ParseEnumError {
                    kind: "log level",
                    value: s.to_string(),
                })
            }
        };
        Ok(level)
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A secret configuration value (API key, password, ...).
///
/// `Debug` and `Display` are redacted so the value cannot end up in logs by
/// accident; use [`Secret::expose`] where the real value is needed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    /// The secret value. Never log the result.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("Secret(\"\")")
        } else {
            f.write_str("Secret(<redacted>)")
        }
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_parse_by_name_case_insensitively_and_by_number() {
        assert_eq!("forms".parse(), Ok(AuthenticationType::Forms));
        assert_eq!("FORMS".parse(), Ok(AuthenticationType::Forms));
        assert_eq!("2".parse(), Ok(AuthenticationType::Forms));
        assert_eq!(
            "disabledForLocalAddresses".parse(),
            Ok(AuthenticationRequiredType::DisabledForLocalAddresses)
        );
        assert_eq!("12".parse(), Ok(UpdateMechanism::Docker));
        assert_eq!("docker".parse(), Ok(UpdateMechanism::Docker));
        assert_eq!("clef".parse(), Ok(ConsoleLogFormat::Clef));
        assert!("7".parse::<AuthenticationType>().is_err());
        assert!("bogus".parse::<UpdateMechanism>().is_err());
    }

    #[test]
    fn enums_render_upstream_strings() {
        assert_eq!(AuthenticationType::External.to_string(), "External");
        assert_eq!(UpdateMechanism::BuiltIn.as_str(), "BuiltIn");
        assert_eq!(UpdateMechanism::Docker.as_i32(), 12);
        assert_eq!(
            AuthenticationRequiredType::DisabledForLocalhost.as_str(),
            "DisabledForLocalhost"
        );
    }

    #[test]
    fn log_levels() {
        assert_eq!("Info".parse(), Ok(LogLevel::Info));
        assert_eq!("TRACE".parse(), Ok(LogLevel::Trace));
        assert_eq!("warning".parse(), Ok(LogLevel::Warn));
        assert!("loud".parse::<LogLevel>().is_err());
        assert!(LogLevel::Debug < LogLevel::Info);
        assert_eq!(LogLevel::Debug.to_string(), "debug");
    }

    #[test]
    fn secrets_are_redacted() {
        let s = Secret::new("abc123");
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
        assert_eq!(format!("{s}"), "<redacted>");
        assert_eq!(s.expose(), "abc123");
    }
}
