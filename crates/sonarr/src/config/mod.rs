//! Application configuration: reading upstream's `/config/config.xml`
//! (port, URL base, API key, auth settings), `SONARR__SECTION__KEY`
//! environment-variable overrides and command-line options.
//!
//! Behaviour follows upstream's `ConfigFileProvider`:
//!
//! * every setting is an element under `<Config>`, read case-sensitively and trimmed;
//! * a `SONARR__<SECTION>__<KEY>` environment variable wins over the file and is
//!   never written back to it;
//! * a missing setting falls back to upstream's default, and the settings upstream
//!   persists (`BindAddress`, `Port`, `ApiKey`, `UrlBase`, ...) are then written to
//!   the file, so a fresh `config.xml` looks like one upstream would create;
//! * an existing API key is never changed; a missing or blank one is generated
//!   (32 lowercase hex characters, a GUID without dashes);
//! * keys this implementation does not know are kept on rewrite. (Upstream deletes
//!   them on startup; keeping them is the safer choice for going back and forth.)
//!   The two legacy keys upstream migrates away (`AuthenticationEnabled`,
//!   `SslCertHash`) are removed once migrated.
//!
//! Typical startup:
//!
//! ```ignore
//! let parsed = config::StartupArgs::from_process();
//! let env = config::Env::from_process();
//! let loaded = config::load(&parsed.args, &env)?;
//! let port = loaded.file.config().port;
//! ```
//!
//! Everything here does blocking file I/O: call it before the async runtime
//! starts serving, or through `tokio::task::spawn_blocking`.


// Parts of this module (saving settings, `reset_api_key`, the upstream
// config dictionary, restore paths) are for the config/host API endpoints
// and the restart path, which are not wired up yet.
#![allow(dead_code)]

mod cli;
mod env;
mod folders;
mod types;
mod xml;

use std::io::Write as _;
use std::path::{Path, PathBuf};

#[allow(unused_imports)]
pub use cli::{ParsedArgs, StartupArgs};
pub use env::{Env, EnvOverrides};
pub use folders::{AppFolders, APP_NAME};
#[allow(unused_imports)]
pub use types::{
    AuthenticationRequiredType, AuthenticationType, ConsoleLogFormat, LogLevel, ParseEnumError,
    Secret, UpdateMechanism,
};
#[allow(unused_imports)]
pub use xml::{ConfigDocument, CONFIG_ELEMENT_NAME};

/// Configuration errors.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{} {reason}", path.display())]
    InvalidConfigFile { path: PathBuf, reason: String },

    #[error("invalid value '{value}' for {key} in config.xml: expected {expected}")]
    InvalidValue {
        key: &'static str,
        value: String,
        expected: &'static str,
    },

    #[error("invalid value for environment variable {name}: expected {expected}")]
    InvalidEnvValue {
        name: String,
        expected: &'static str,
    },

    #[error("unknown setting '{0}'")]
    UnknownSetting(String),

    #[error(
        "could not determine the app data folder: neither -data, XDG_CONFIG_HOME nor HOME is set"
    )]
    NoAppDataFolder,

    #[error("I/O error on {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Postgres settings (`Sonarr:Postgres` / `Postgres*` keys). This implementation
/// uses SQLite only; these are exposed so startup can refuse a Postgres setup clearly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostgresConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Secret,
    pub main_db: String,
    pub log_db: String,
    pub main_db_connection_string: Secret,
    pub log_db_connection_string: Secret,
}

impl PostgresConfig {
    /// Whether Postgres is configured (upstream switches databases when a host or
    /// connection string is set).
    pub fn is_configured(&self) -> bool {
        !self.host.trim().is_empty() || !self.main_db_connection_string.expose().trim().is_empty()
    }
}

/// The resolved configuration (file values, overridden by environment variables,
/// with upstream's defaults and normalisation applied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    // Server
    /// `*` means all interfaces.
    pub bind_address: String,
    pub port: u16,
    pub ssl_port: u16,
    pub enable_ssl: bool,
    pub ssl_cert_path: String,
    pub ssl_key_path: String,
    pub ssl_cert_password: Secret,
    /// Normalised: empty, or `/` followed by the base without surrounding slashes.
    pub url_base: String,
    /// Comma-separated host names.
    pub allowed_hosts: String,
    /// Comma-separated networks.
    pub trusted_networks: String,

    // Auth
    pub api_key: Secret,
    pub authentication_method: AuthenticationType,
    pub authentication_required: AuthenticationRequiredType,
    pub trust_cgnat_ip_addresses: bool,
    pub oidc_authority: String,
    pub oidc_client_id: String,
    pub oidc_client_secret: Secret,
    pub oidc_user_identifier: String,
    pub oidc_scopes: String,
    /// `SONARR__AUTH__INITIALUSERNAME` (environment only).
    pub initial_username: Option<String>,
    /// `SONARR__AUTH__INITIALPASSWORD` (environment only).
    pub initial_password: Option<Secret>,
    /// `SONARR__AUTH__RESETTOKEN` (environment only).
    pub reset_token: Option<Secret>,

    // App
    pub launch_browser: bool,
    pub instance_name: String,
    pub theme: String,
    pub profiler_enabled: bool,
    pub profiler_position: String,

    // Log
    pub log_level: LogLevel,
    /// `None` when not set; see [`AppConfig::effective_console_log_level`].
    pub console_log_level: Option<LogLevel>,
    pub console_log_format: ConsoleLogFormat,
    pub log_sql: bool,
    pub log_rotate: i32,
    /// Clamped to `0..=10` (MB).
    pub log_size_limit: i32,
    pub filter_sentry_events: bool,
    pub analytics_enabled: bool,
    pub syslog_server: String,
    pub syslog_port: u16,
    pub syslog_level: LogLevel,
    pub log_db_enabled: bool,

    // Update
    pub branch: String,
    pub update_automatically: bool,
    pub update_mechanism: UpdateMechanism,
    pub update_script_path: String,

    pub postgres: PostgresConfig,
}

impl AppConfig {
    /// The console log level as upstream's `ReconfigureLogging` computes it:
    /// `ConsoleLogLevel` when set, else the log level when it is above `Info`, else `Info`.
    pub fn effective_console_log_level(&self) -> LogLevel {
        match self.console_log_level {
            Some(level) => level,
            None if self.log_level > LogLevel::Info => self.log_level,
            None => LogLevel::Info,
        }
    }

    /// Upstream's `GetConfigDictionary()`: every setting under its `config.xml`
    /// name, in upstream's string form (`True`/`False`, PascalCase enums).
    ///
    /// Contains secrets (API key, passwords). Never log it.
    pub fn to_upstream_dictionary(&self) -> Vec<(&'static str, String)> {
        let b = |v: bool| bool_str(v).to_string();
        let opt_level = |l: Option<LogLevel>| l.map(|l| l.as_str().to_string()).unwrap_or_default();
        vec![
            ("BindAddress", self.bind_address.clone()),
            ("Port", self.port.to_string()),
            ("SslPort", self.ssl_port.to_string()),
            ("EnableSsl", b(self.enable_ssl)),
            ("LaunchBrowser", b(self.launch_browser)),
            ("ApiKey", self.api_key.expose().to_string()),
            (
                "AuthenticationMethod",
                self.authentication_method.to_string(),
            ),
            (
                "AuthenticationRequired",
                self.authentication_required.to_string(),
            ),
            ("TrustCgnatIpAddresses", b(self.trust_cgnat_ip_addresses)),
            ("AllowedHosts", self.allowed_hosts.clone()),
            ("OidcAuthority", self.oidc_authority.clone()),
            ("OidcClientId", self.oidc_client_id.clone()),
            (
                "OidcClientSecret",
                self.oidc_client_secret.expose().to_string(),
            ),
            ("OidcUserIdentifier", self.oidc_user_identifier.clone()),
            ("OidcScopes", self.oidc_scopes.clone()),
            ("AnalyticsEnabled", b(self.analytics_enabled)),
            ("Branch", self.branch.clone()),
            ("LogLevel", self.log_level.as_str().to_string()),
            ("ConsoleLogLevel", opt_level(self.console_log_level)),
            ("ConsoleLogFormat", self.console_log_format.to_string()),
            ("Theme", self.theme.clone()),
            ("PostgresHost", self.postgres.host.clone()),
            ("PostgresUser", self.postgres.user.clone()),
            (
                "PostgresPassword",
                self.postgres.password.expose().to_string(),
            ),
            ("PostgresMainDb", self.postgres.main_db.clone()),
            ("PostgresLogDb", self.postgres.log_db.clone()),
            ("PostgresPort", self.postgres.port.to_string()),
            (
                "PostgresMainDbConnectionString",
                self.postgres.main_db_connection_string.expose().to_string(),
            ),
            (
                "PostgresLogDbConnectionString",
                self.postgres.log_db_connection_string.expose().to_string(),
            ),
            ("LogDbEnabled", b(self.log_db_enabled)),
            ("LogSql", b(self.log_sql)),
            ("LogRotate", self.log_rotate.to_string()),
            ("LogSizeLimit", self.log_size_limit.to_string()),
            ("FilterSentryEvents", b(self.filter_sentry_events)),
            ("SslCertPath", self.ssl_cert_path.clone()),
            ("SslKeyPath", self.ssl_key_path.clone()),
            (
                "SslCertPassword",
                self.ssl_cert_password.expose().to_string(),
            ),
            ("UrlBase", self.url_base.clone()),
            ("TrustedNetworks", self.trusted_networks.clone()),
            ("InstanceName", self.instance_name.clone()),
            ("UpdateAutomatically", b(self.update_automatically)),
            ("UpdateMechanism", self.update_mechanism.to_string()),
            ("UpdateScriptPath", self.update_script_path.clone()),
            ("SyslogServer", self.syslog_server.clone()),
            ("SyslogPort", self.syslog_port.to_string()),
            ("SyslogLevel", self.syslog_level.as_str().to_string()),
            ("ProfilerEnabled", b(self.profiler_enabled)),
            ("ProfilerPosition", self.profiler_position.clone()),
        ]
    }
}

fn bool_str(v: bool) -> &'static str {
    if v {
        "True"
    } else {
        "False"
    }
}

/// Upstream's `GenerateApiKey`: a random GUID without dashes (32 lowercase hex chars).
pub fn generate_api_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Upstream's `UrlBase` normalisation: strip surrounding `/`, then prefix one.
pub fn normalize_url_base(raw: &str) -> String {
    let trimmed = raw.trim_matches('/');
    if trimmed.trim().is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

/// Applies upstream's getters to a document plus environment overrides,
/// persisting defaults into the document where upstream does.
struct Resolver<'a> {
    doc: &'a mut ConfigDocument,
    env: &'a EnvOverrides,
    changed: bool,
}

fn parse_bool(value: &str) -> Option<bool> {
    let v = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if v.eq_ignore_ascii_case("true") {
        Some(true)
    } else if v.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_port(value: i64) -> Option<u16> {
    u16::try_from(value).ok()
}

fn env_name(section: &str, key: &str) -> String {
    format!(
        "SONARR__{}__{}",
        section.to_ascii_uppercase(),
        key.to_ascii_uppercase()
    )
}

impl Resolver<'_> {
    // --- file -------------------------------------------------------------

    /// Upstream's `GetValue(key, default, persist)`.
    fn file(&mut self, key: &str, default: &str, persist: bool) -> String {
        if let Some(v) = self.doc.get(key) {
            return v.to_string();
        }
        if persist {
            self.changed |= self.doc.set(key, default);
        }
        default.to_string()
    }

    fn file_bool(
        &mut self,
        key: &'static str,
        default: bool,
        persist: bool,
    ) -> Result<bool, ConfigError> {
        let raw = self.file(key, bool_str(default), persist);
        parse_bool(&raw).ok_or(ConfigError::InvalidValue {
            key,
            value: raw,
            expected: "True or False",
        })
    }

    fn file_int(
        &mut self,
        key: &'static str,
        default: i32,
        persist: bool,
    ) -> Result<i32, ConfigError> {
        let raw = self.file(key, &default.to_string(), persist);
        raw.trim()
            .parse::<i32>()
            .map_err(|_| ConfigError::InvalidValue {
                key,
                value: raw.clone(),
                expected: "an integer",
            })
    }

    fn file_port(
        &mut self,
        key: &'static str,
        default: u16,
        persist: bool,
    ) -> Result<u16, ConfigError> {
        let value = self.file_int(key, i32::from(default), persist)?;
        parse_port(i64::from(value)).ok_or(ConfigError::InvalidValue {
            key,
            value: value.to_string(),
            expected: "a port number (0-65535)",
        })
    }

    fn file_enum<T>(
        &mut self,
        key: &'static str,
        default: T,
        persist: bool,
    ) -> Result<T, ConfigError>
    where
        T: std::str::FromStr + std::fmt::Display,
    {
        let raw = self.file(key, &default.to_string(), persist);
        raw.parse::<T>().map_err(|_| ConfigError::InvalidValue {
            key,
            value: raw.clone(),
            expected: "a valid option",
        })
    }

    fn file_log_level(&mut self, key: &'static str, raw: &str) -> Result<LogLevel, ConfigError> {
        raw.parse().map_err(|_| ConfigError::InvalidValue {
            key,
            value: raw.to_string(),
            expected: "trace, debug, info, warn, error, fatal or off",
        })
    }

    // --- environment ------------------------------------------------------

    fn env_str(&self, section: &str, key: &str) -> Option<String> {
        self.env.get(section, key).map(str::to_string)
    }

    fn env_bool(&self, section: &str, key: &str) -> Result<Option<bool>, ConfigError> {
        self.env
            .get(section, key)
            .map(|v| {
                parse_bool(v).ok_or_else(|| ConfigError::InvalidEnvValue {
                    name: env_name(section, key),
                    expected: "true or false",
                })
            })
            .transpose()
    }

    fn env_int(&self, section: &str, key: &str) -> Result<Option<i32>, ConfigError> {
        self.env
            .get(section, key)
            .map(|v| {
                v.trim()
                    .parse::<i32>()
                    .map_err(|_| ConfigError::InvalidEnvValue {
                        name: env_name(section, key),
                        expected: "an integer",
                    })
            })
            .transpose()
    }

    fn env_port(&self, section: &str, key: &str) -> Result<Option<u16>, ConfigError> {
        self.env_int(section, key)?
            .map(|v| {
                parse_port(i64::from(v)).ok_or_else(|| ConfigError::InvalidEnvValue {
                    name: env_name(section, key),
                    expected: "a port number (0-65535)",
                })
            })
            .transpose()
    }

    /// Upstream uses `Enum.TryParse` for enum overrides: an unparseable value is
    /// ignored and the file value used instead. (Upstream's match is case-sensitive;
    /// this one is not.)
    fn env_enum<T: std::str::FromStr>(&self, section: &str, key: &str) -> Option<T> {
        self.env.get(section, key).and_then(|v| v.parse().ok())
    }

    fn env_log_level(&self, section: &str, key: &str, raw: &str) -> Result<LogLevel, ConfigError> {
        raw.parse().map_err(|_| ConfigError::InvalidEnvValue {
            name: env_name(section, key),
            expected: "trace, debug, info, warn, error, fatal or off",
        })
    }

    // --- settings ---------------------------------------------------------

    fn resolve(&mut self) -> Result<AppConfig, ConfigError> {
        // Property order matches upstream's ConfigFileProvider, so defaults are
        // appended to a fresh config.xml in the same order upstream writes them.
        let bind_address = match self.env_str("Server", "BindAddress") {
            Some(v) => v,
            None => self.file("BindAddress", "*", true),
        };
        let bind_address = if bind_address.trim().is_empty() {
            "*".to_string()
        } else {
            bind_address
        };

        let port = match self.env_port("Server", "Port")? {
            Some(v) => v,
            None => self.file_port("Port", 8989, true)?,
        };
        let ssl_port = match self.env_port("Server", "SslPort")? {
            Some(v) => v,
            None => self.file_port("SslPort", 9898, true)?,
        };
        let enable_ssl = match self.env_bool("Server", "EnableSsl")? {
            Some(v) => v,
            None => self.file_bool("EnableSsl", false, true)?,
        };
        let launch_browser = match self.env_bool("App", "LaunchBrowser")? {
            Some(v) => v,
            None => self.file_bool("LaunchBrowser", true, true)?,
        };

        // An empty SONARR__AUTH__APIKEY is ignored rather than generating a
        // fresh key on every read as upstream would.
        let api_key = match self
            .env_str("Auth", "ApiKey")
            .filter(|k| !k.trim().is_empty())
        {
            Some(v) => v,
            None => match self.doc.get("ApiKey").filter(|k| !k.is_empty()) {
                Some(v) => v.to_string(),
                None => {
                    let key = generate_api_key();
                    self.changed |= self.doc.set("ApiKey", &key);
                    key
                }
            },
        };

        let authentication_method = self.authentication_method()?;

        let authentication_required = match self.env_enum("Auth", "Required") {
            Some(v) => v,
            None => self.file_enum(
                "AuthenticationRequired",
                AuthenticationRequiredType::Enabled,
                true,
            )?,
        };
        let trust_cgnat_ip_addresses = match self.env_bool("Auth", "TrustCgnatIpAddresses")? {
            Some(v) => v,
            None => self.file_bool("TrustCgnatIpAddresses", false, false)?,
        };
        let allowed_hosts = match self.env_str("Server", "AllowedHosts") {
            Some(v) => v,
            None => self.file("AllowedHosts", "", true),
        };
        let oidc =
            |r: &mut Self, key: &str, file_key: &str, default: &str| match r.env_str("Auth", key) {
                Some(v) => v,
                None => r.file(file_key, default, false),
            };
        let oidc_authority = oidc(self, "OidcAuthority", "OidcAuthority", "");
        let oidc_client_id = oidc(self, "OidcClientId", "OidcClientId", "");
        let oidc_client_secret =
            Secret::new(oidc(self, "OidcClientSecret", "OidcClientSecret", ""));
        let oidc_user_identifier = oidc(self, "OidcUserIdentifier", "OidcUserIdentifier", "");
        let oidc_scopes = oidc(self, "OidcScopes", "OidcScopes", "openid profile email");

        let analytics_enabled = match self.env_bool("Log", "AnalyticsEnabled")? {
            Some(v) => v,
            None => self.file_bool("AnalyticsEnabled", true, false)?,
        };
        // Note: upstream lowercases only the file value, not the override.
        let branch = match self.env_str("Update", "Branch") {
            Some(v) => v,
            None => self.file("Branch", "main", true).to_lowercase(),
        };
        let log_level_raw = match self.env_str("Log", "Level") {
            Some(v) => v,
            None => self.file("LogLevel", "debug", true).to_lowercase(),
        };
        let log_level = if self.env.get("Log", "Level").is_some() {
            self.env_log_level("Log", "Level", &log_level_raw)?
        } else {
            self.file_log_level("LogLevel", &log_level_raw)?
        };
        let console_log_level = match self.env_str("Log", "ConsoleLevel") {
            Some(v) if v.trim().is_empty() => None,
            Some(v) => Some(self.env_log_level("Log", "ConsoleLevel", &v)?),
            None => {
                let v = self.file("ConsoleLogLevel", "", false);
                if v.trim().is_empty() {
                    None
                } else {
                    Some(self.file_log_level("ConsoleLogLevel", &v)?)
                }
            }
        };
        let console_log_format = match self.env_enum("Log", "ConsoleFormat") {
            Some(v) => v,
            None => self.file_enum("ConsoleLogFormat", ConsoleLogFormat::Standard, false)?,
        };
        let theme = match self.env_str("App", "Theme") {
            Some(v) => v,
            None => self.file("Theme", "auto", false),
        };

        let postgres = self.postgres()?;

        let log_db_enabled = match self.env_bool("Log", "DbEnabled")? {
            Some(v) => v,
            None => self.file_bool("LogDbEnabled", true, false)?,
        };
        let log_sql = match self.env_bool("Log", "Sql")? {
            Some(v) => v,
            None => self.file_bool("LogSql", false, false)?,
        };
        let log_rotate = match self.env_int("Log", "Rotate")? {
            Some(v) => v,
            None => self.file_int("LogRotate", 50, false)?,
        };
        let log_size_limit = match self.env_int("Log", "SizeLimit")? {
            Some(v) => v,
            None => self.file_int("LogSizeLimit", 1, false)?,
        }
        .clamp(0, 10);
        let filter_sentry_events = match self.env_bool("Log", "FilterSentryEvents")? {
            Some(v) => v,
            None => self.file_bool("FilterSentryEvents", true, false)?,
        };
        let ssl_cert_path = match self.env_str("Server", "SslCertPath") {
            Some(v) => v,
            None => self.file("SslCertPath", "", true),
        };
        let ssl_key_path = match self.env_str("Server", "SslKeyPath") {
            Some(v) => v,
            None => self.file("SslKeyPath", "", true),
        };
        let ssl_cert_password = Secret::new(match self.env_str("Server", "SslCertPassword") {
            Some(v) => v,
            None => self.file("SslCertPassword", "", true),
        });
        let url_base = normalize_url_base(&match self.env_str("Server", "UrlBase") {
            Some(v) => v,
            None => self.file("UrlBase", "", true),
        });
        let trusted_networks = match self.env_str("Server", "TrustedNetworks") {
            Some(v) => v,
            None => self.file("TrustedNetworks", "", true),
        };
        let instance_name = match self.env_str("App", "InstanceName") {
            Some(v) => v,
            None => self.file("InstanceName", APP_NAME, true),
        };
        let instance_name =
            if instance_name.starts_with(APP_NAME) || instance_name.ends_with(APP_NAME) {
                instance_name
            } else {
                APP_NAME.to_string()
            };

        // Upstream's default is `OsInfo.IsWindows`.
        let update_automatically = match self.env_bool("Update", "Automatically")? {
            Some(v) => v,
            None => self.file_bool("UpdateAutomatically", cfg!(windows), false)?,
        };
        let update_mechanism = match self.env_enum("Update", "Mechanism") {
            Some(v) => v,
            None => self.file_enum("UpdateMechanism", UpdateMechanism::BuiltIn, false)?,
        };
        let update_script_path = match self.env_str("Update", "ScriptPath") {
            Some(v) => v,
            None => self.file("UpdateScriptPath", "", false),
        };
        let syslog_server = match self.env_str("Log", "SyslogServer") {
            Some(v) => v,
            None => self.file("SyslogServer", "", false),
        };
        let syslog_port = match self.env_port("Log", "SyslogPort")? {
            Some(v) => v,
            None => self.file_port("SyslogPort", 514, false)?,
        };
        let syslog_level = match self.env_str("Log", "SyslogLevel") {
            Some(v) => self.env_log_level("Log", "SyslogLevel", &v)?,
            None => {
                let v = self
                    .file("SyslogLevel", &log_level_raw, false)
                    .to_lowercase();
                self.file_log_level("SyslogLevel", &v)?
            }
        };
        let profiler_enabled = match self.env_bool("App", "ProfilerEnabled")? {
            Some(v) => v,
            None => self.file_bool("ProfilerEnabled", false, false)?,
        };
        let profiler_position = match self.env_str("App", "ProfilerPosition") {
            Some(v) => v,
            None => self.file("ProfilerPosition", "bottom-right", false),
        };

        Ok(AppConfig {
            bind_address,
            port,
            ssl_port,
            enable_ssl,
            ssl_cert_path,
            ssl_key_path,
            ssl_cert_password,
            url_base,
            allowed_hosts,
            trusted_networks,
            api_key: Secret::new(api_key),
            authentication_method,
            authentication_required,
            trust_cgnat_ip_addresses,
            oidc_authority,
            oidc_client_id,
            oidc_client_secret,
            oidc_user_identifier,
            oidc_scopes,
            initial_username: self.env_str("Auth", "InitialUsername"),
            initial_password: self.env_str("Auth", "InitialPassword").map(Secret::new),
            reset_token: self.env_str("Auth", "ResetToken").map(Secret::new),
            launch_browser,
            instance_name,
            theme,
            profiler_enabled,
            profiler_position,
            log_level,
            console_log_level,
            console_log_format,
            log_sql,
            log_rotate,
            log_size_limit,
            filter_sentry_events,
            analytics_enabled,
            syslog_server,
            syslog_port,
            syslog_level,
            log_db_enabled,
            branch,
            update_automatically,
            update_mechanism,
            update_script_path,
            postgres,
        })
    }

    /// Upstream's `AuthenticationMethod` getter.
    fn authentication_method(&mut self) -> Result<AuthenticationType, ConfigError> {
        let enabled = match self.env_bool("Auth", "Enabled")? {
            Some(v) => v,
            None => self.file_bool("AuthenticationEnabled", false, false)?,
        };
        if enabled {
            // Upstream writes the enum overload's lowercase form here.
            self.changed |= self.doc.set("AuthenticationMethod", "forms");
            return Ok(AuthenticationType::Forms);
        }

        if let Some(method) = self.env_enum::<AuthenticationType>("Auth", "Method") {
            return Ok(match method {
                AuthenticationType::Basic => AuthenticationType::Forms,
                other => other,
            });
        }

        let value = self.file_enum("AuthenticationMethod", AuthenticationType::Forms, true)?;
        if matches!(value, AuthenticationType::Basic | AuthenticationType::None) {
            self.changed |= self.doc.set("AuthenticationMethod", "forms");
            return Ok(AuthenticationType::Forms);
        }
        Ok(value)
    }

    fn postgres(&mut self) -> Result<PostgresConfig, ConfigError> {
        let s = |r: &mut Self, key: &str, file_key: &str, default: &str| match r
            .env_str("Postgres", key)
        {
            Some(v) => v,
            None => r.file(file_key, default, false),
        };
        let host = s(self, "Host", "PostgresHost", "");
        let user = s(self, "User", "PostgresUser", "");
        let password = Secret::new(s(self, "Password", "PostgresPassword", ""));
        let main_db = s(self, "MainDb", "PostgresMainDb", "sonarr-main");
        let log_db = s(self, "LogDb", "PostgresLogDb", "sonarr-log");
        // `PostgresOptions.Port` is a non-nullable int: 0 (unset) falls back to the file.
        let port = match self.env_port("Postgres", "Port")? {
            Some(p) if p != 0 => p,
            _ => self.file_port("PostgresPort", 5432, false)?,
        };
        let main_db_connection_string = Secret::new(s(
            self,
            "MainDbConnectionString",
            "PostgresMainDbConnectionString",
            "",
        ));
        let log_db_connection_string = Secret::new(s(
            self,
            "LogDbConnectionString",
            "PostgresLogDbConnectionString",
            "",
        ));
        Ok(PostgresConfig {
            host,
            port,
            user,
            password,
            main_db,
            log_db,
            main_db_connection_string,
            log_db_connection_string,
        })
    }
}

/// Resolves `doc` + `env` into an [`AppConfig`], persisting defaults into
/// `doc` like upstream. Returns whether `doc` changed.
fn resolve(doc: &mut ConfigDocument, env: &EnvOverrides) -> Result<(AppConfig, bool), ConfigError> {
    let mut r = Resolver {
        doc,
        env,
        changed: false,
    };
    let config = r.resolve()?;
    Ok((config, r.changed))
}

/// Upstream's `MigrateConfigFile`, run on startup for an existing file.
fn migrate(doc: &mut ConfigDocument, config: &AppConfig) -> bool {
    let mut changed = false;
    // SSL with a legacy certificate hash (Windows cert store) or without a
    // certificate path cannot work: disable it.
    let has_cert_hash = doc.get("SslCertHash").is_some_and(|h| !h.trim().is_empty());
    if config.enable_ssl && (has_cert_hash || config.ssl_cert_path.trim().is_empty()) {
        changed |= doc.set("EnableSsl", bool_str(false));
    }
    // Legacy keys upstream's `DeleteOldValues` removes once they are migrated.
    changed |= doc.remove("SslCertHash");
    changed |= doc.remove("AuthenticationEnabled");
    changed
}

/// Writes `contents` to `path` atomically (temp file + rename), keeping the
/// existing file's permissions. Falls back to writing in place when the
/// rename is not possible (e.g. `config.xml` bind-mounted as a single file).
fn write_file(path: &Path, contents: &str) -> Result<(), ConfigError> {
    let io = |source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io)?;

    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    tmp_name.push(".tmp");
    let tmp = dir.join(tmp_name);

    let attempt = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, path)
    };
    if attempt().is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, contents).map_err(io)?;
    }
    Ok(())
}

/// `config.xml` together with the environment overrides and the resolved settings.
#[derive(Debug, Clone)]
pub struct ConfigFile {
    path: PathBuf,
    doc: ConfigDocument,
    env: EnvOverrides,
    config: AppConfig,
}

impl ConfigFile {
    /// Loads `path`, creating it with upstream's defaults (and a new API key)
    /// when missing, applies upstream's startup migration, and writes the file
    /// back if anything had to be added or migrated.
    pub fn load(path: impl Into<PathBuf>, env: &Env) -> Result<Self, ConfigError> {
        let path = path.into();
        let overrides = env.sonarr_overrides();

        let (mut doc, existed) = match std::fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                (ConfigDocument::parse(&text, &path)?, true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (ConfigDocument::new(), false),
            Err(source) => return Err(ConfigError::Io { path, source }),
        };

        let (config, mut changed) = resolve(&mut doc, &overrides)?;
        let config = if existed && migrate(&mut doc, &config) {
            changed = true;
            resolve(&mut doc, &overrides)?.0
        } else {
            config
        };

        if changed || !existed {
            write_file(&path, &doc.to_xml_string())?;
        }

        Ok(ConfigFile {
            path,
            doc,
            env: overrides,
            config,
        })
    }

    /// The resolved settings.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The raw document (including keys this implementation does not know).
    pub fn document(&self) -> &ConfigDocument {
        &self.doc
    }

    /// Upstream's `SaveConfigDictionary`: writes the given settings (matched by
    /// name case-insensitively, values in upstream's string form) when they
    /// differ from the current resolved value. `ApiKey` is skipped; unknown
    /// names are rejected. Values are validated before anything is written.
    /// Returns whether the file changed.
    pub fn save_values<K, V>(
        &mut self,
        values: impl IntoIterator<Item = (K, V)>,
    ) -> Result<bool, ConfigError>
    where
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let current = self.config.to_upstream_dictionary();
        let mut doc = self.doc.clone();
        let mut changed = false;

        for (key, value) in values {
            let key = key.as_ref();
            let value = value.as_ref();
            let Some((name, current_value)) =
                current.iter().find(|(n, _)| n.eq_ignore_ascii_case(key))
            else {
                return Err(ConfigError::UnknownSetting(key.to_string()));
            };
            if *name == "ApiKey" {
                continue;
            }
            if value != current_value {
                changed |= doc.set(name, value);
            }
        }

        if !changed {
            return Ok(false);
        }
        let (config, _) = resolve(&mut doc, &self.env)?;
        write_file(&self.path, &doc.to_xml_string())?;
        self.doc = doc;
        self.config = config;
        Ok(true)
    }

    /// Upstream's `ResetApiKeyCommand`: generates and stores a new API key.
    /// (A `SONARR__AUTH__APIKEY` override still wins afterwards.)
    pub fn reset_api_key(&mut self) -> Result<&Secret, ConfigError> {
        let mut doc = self.doc.clone();
        doc.set("ApiKey", &generate_api_key());
        let (config, _) = resolve(&mut doc, &self.env)?;
        write_file(&self.path, &doc.to_xml_string())?;
        self.doc = doc;
        self.config = config;
        Ok(&self.config.api_key)
    }
}

/// Everything startup needs: folders and the loaded `config.xml`.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub args: StartupArgs,
    pub folders: AppFolders,
    pub file: ConfigFile,
}

impl LoadedConfig {
    /// Whether to open a browser: `LaunchBrowser` and not `-nobrowser`.
    pub fn launch_browser(&self) -> bool {
        self.file.config().launch_browser && !self.args.no_browser
    }
}

/// Resolves the app data folder from `args`/`env`, creates it, and loads
/// (or creates) its `config.xml`.
pub fn load(args: &StartupArgs, env: &Env) -> Result<LoadedConfig, ConfigError> {
    let folders = AppFolders::resolve(args.data.as_deref(), env)?;
    folders.create_app_data_folder()?;
    let file = ConfigFile::load(folders.config_file(), env)?;
    Ok(LoadedConfig {
        args: args.clone(),
        folders,
        file,
    })
}

#[cfg(test)]
mod tests;
