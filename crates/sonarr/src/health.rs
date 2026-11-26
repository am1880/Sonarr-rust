//! Health checks that need no repositories, ported from upstream
//! `NzbDrone.Core/HealthCheck/Checks/`: `AppDataLocationCheck`,
//! `ApiKeyValidationCheck`, `AllowedHostsCheck`, `PasswordResetTokenCheck`,
//! `PackageGlobalMessageCheck`, `OidcConfigurationCheck` (configuration
//! part) and `UpdateCheck` (folder-writable part).
//!
//! Messages come from upstream's `en.json`, wiki links are
//! `https://wiki.servarr.com/sonarr/system#<fragment>`. Only failing checks
//! are returned, as upstream's `HealthCheckService.Results()`.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use async_trait::async_trait;
use sonarr_api::resources::HealthCheckResult;
use sonarr_api::services::{HealthCheck, HealthProvider, ServiceError, ENGLISH_STRINGS_JSON};

use crate::config::{AppConfig, AuthenticationRequiredType, AuthenticationType, UpdateMechanism};
use crate::system::HostInfo;

const WIKI: &str = "https://wiki.servarr.com/sonarr/system";
const API_KEY_MINIMUM_LENGTH: usize = 20;
const RESET_TOKEN_MINIMUM_LENGTH: usize = 20;

fn strings() -> &'static BTreeMap<String, String> {
    static STRINGS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    STRINGS.get_or_init(|| serde_json::from_str(ENGLISH_STRINGS_JSON).unwrap_or_default())
}

/// `ILocalizationService.GetLocalizedString(key, tokens)`; `appName` is
/// always `Sonarr`.
fn localized(key: &str, tokens: &[(&str, String)]) -> String {
    let mut text = strings()
        .get(key)
        .cloned()
        .unwrap_or_else(|| key.to_string());
    for (name, value) in tokens
        .iter()
        .map(|(n, v)| (*n, v.as_str()))
        .chain(std::iter::once(("appName", "Sonarr")))
    {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

fn check(source: &str, kind: HealthCheckResult, message: String, fragment: &str) -> HealthCheck {
    HealthCheck {
        source: source.to_string(),
        kind,
        message,
        wiki_url: Some(format!("{WIKI}{fragment}")),
    }
}

/// Everything the checks read.
#[derive(Debug, Clone)]
pub struct HealthInputs {
    pub config: AppConfig,
    pub startup_folder: PathBuf,
    pub app_data: PathBuf,
    pub is_docker: bool,
    pub package_global_message: Option<String>,
}

impl HealthInputs {
    pub fn new(config: AppConfig, host: &HostInfo) -> Self {
        Self {
            config,
            startup_folder: host.startup_folder.clone(),
            app_data: host.app_data.clone(),
            is_docker: host.os.is_docker,
            package_global_message: host.deployment.package_global_message.clone(),
        }
    }
}

/// Runs every check; returns the failing ones.
pub fn run_checks(inputs: &HealthInputs) -> Vec<HealthCheck> {
    [
        app_data_location(inputs),
        api_key_validation(inputs),
        allowed_hosts(inputs),
        password_reset_token(inputs),
        package_global_message(inputs),
        oidc_configuration(inputs),
        update_folders(inputs, folder_writable),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn app_data_location(i: &HealthInputs) -> Option<HealthCheck> {
    // StartUpFolder.IsParentPath(AppDataFolder) || PathEquals
    (i.app_data.starts_with(&i.startup_folder)).then(|| {
        check(
            "AppDataLocationCheck",
            HealthCheckResult::Warning,
            localized("AppDataLocationHealthCheckMessage", &[]),
            "#updating-will-not-be-possible-to-prevent-deleting-appdata-on-update",
        )
    })
}

fn api_key_validation(i: &HealthInputs) -> Option<HealthCheck> {
    (i.config.api_key.expose().chars().count() < API_KEY_MINIMUM_LENGTH).then(|| {
        tracing::warn!(
            "Please update your API key to be at least {API_KEY_MINIMUM_LENGTH} characters long. You can do this via settings or the config file"
        );
        check(
            "ApiKeyValidationCheck",
            HealthCheckResult::Warning,
            localized(
                "ApiKeyValidationHealthCheckMessage",
                &[("length", API_KEY_MINIMUM_LENGTH.to_string())],
            ),
            "#invalid-api-key",
        )
    })
}

/// `AllowedHostsParser.Parse`: split on `,`/`;`, trim, bracket bare IPv6
/// addresses, de-duplicate.
pub fn parse_allowed_hosts(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for host in value
        .split([',', ';'])
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        let host = match host.parse::<IpAddr>() {
            Ok(IpAddr::V6(v6)) => format!("[{v6}]"),
            _ => host.to_string(),
        };
        if !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

fn allowed_hosts(i: &HealthInputs) -> Option<HealthCheck> {
    let hosts: Vec<String> = parse_allowed_hosts(&i.config.allowed_hosts)
        .into_iter()
        .filter(|h| h != "0.0.0.0" && h != "[::]")
        .collect();
    if !hosts.is_empty() && !hosts.iter().any(|h| h == "*") {
        return None;
    }
    (i.config.authentication_required != AuthenticationRequiredType::Enabled).then(|| {
        tracing::warn!("Allowed Hosts is not configured, requests for any hostname will be accepted. You can set this via settings or the config file");
        check(
            "AllowedHostsCheck",
            HealthCheckResult::Warning,
            localized("AllowedHostsNotConfiguredHealthCheckMessage", &[]),
            "#allowed-hosts-not-configured",
        )
    })
}

fn password_reset_token(i: &HealthInputs) -> Option<HealthCheck> {
    let token = i.config.reset_token.as_ref()?;
    if token.expose().trim().is_empty() {
        return None;
    }
    Some(
        if token.expose().chars().count() < RESET_TOKEN_MINIMUM_LENGTH {
            check(
                "PasswordResetTokenCheck",
                HealthCheckResult::Warning,
                localized(
                    "PasswordResetTokenTooShortHealthCheckMessage",
                    &[("length", RESET_TOKEN_MINIMUM_LENGTH.to_string())],
                ),
                "#password-reset-token",
            )
        } else {
            check(
                "PasswordResetTokenCheck",
                HealthCheckResult::Notice,
                localized("PasswordResetTokenConfiguredHealthCheckMessage", &[]),
                "#password-reset-token",
            )
        },
    )
}

fn package_global_message(i: &HealthInputs) -> Option<HealthCheck> {
    let message = i.package_global_message.as_ref()?;
    if message.trim().is_empty() {
        return None;
    }
    let (kind, text) = if let Some(rest) = message.strip_prefix("Error:") {
        (HealthCheckResult::Error, rest)
    } else if let Some(rest) = message.strip_prefix("Warn:") {
        (HealthCheckResult::Warning, rest)
    } else {
        (HealthCheckResult::Notice, message.as_str())
    };
    Some(check(
        "PackageGlobalMessageCheck",
        kind,
        text.to_string(),
        "#package-maintainer-message",
    ))
}

fn oidc_configuration(i: &HealthInputs) -> Option<HealthCheck> {
    let c = &i.config;
    if c.authentication_method != AuthenticationType::Oidc {
        return None;
    }
    let scopes_have_openid = c
        .oidc_scopes
        .split([' ', ','])
        .map(str::trim)
        .any(|s| s == "openid");
    let configured = !c.oidc_authority.trim().is_empty()
        && !c.oidc_client_id.trim().is_empty()
        && !c.oidc_client_secret.expose().trim().is_empty()
        && !c.oidc_user_identifier.trim().is_empty()
        && scopes_have_openid;
    if !configured {
        return Some(check(
            "OidcConfigurationCheck",
            HealthCheckResult::Error,
            localized("OidcNotConfiguredHealthCheckMessage", &[]),
            "#oidc-not-configured",
        ));
    }
    let secure = c
        .oidc_authority
        .get(..8)
        .map(|p| p.eq_ignore_ascii_case("https://"))
        .unwrap_or(false);
    if !secure {
        return Some(check(
            "OidcConfigurationCheck",
            HealthCheckResult::Error,
            localized("OidcAuthorityNotSecureHealthCheckMessage", &[]),
            "#oidc-authority-not-secure",
        ));
    }
    // Discovery (`OidcDiscoveryFailed`) needs the OIDC service; not ported yet.
    None
}

/// `DiskProvider.FolderWritable`.
fn folder_writable(path: &Path) -> bool {
    rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok()
}

fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| rustix::process::geteuid().as_raw().to_string())
}

fn update_folders(i: &HealthInputs, writable: impl Fn(&Path) -> bool) -> Option<HealthCheck> {
    let c = &i.config;
    if !(c.update_automatically && c.update_mechanism == UpdateMechanism::BuiltIn && !i.is_docker) {
        // The "update available" part needs the update service; not ported yet.
        return None;
    }
    let startup = &i.startup_folder;
    let ui = startup.join("UI");
    if !writable(startup) {
        return Some(check(
            "UpdateCheck",
            HealthCheckResult::Error,
            localized(
                "UpdateStartupNotWritableHealthCheckMessage",
                &[
                    ("startupFolder", startup.display().to_string()),
                    ("userName", user_name()),
                ],
            ),
            "#cannot-install-update-because-startup-folder-is-not-writable-by-the-user",
        ));
    }
    if !writable(&ui) {
        return Some(check(
            "UpdateCheck",
            HealthCheckResult::Error,
            localized(
                "UpdateUiNotWritableHealthCheckMessage",
                &[
                    ("uiFolder", ui.display().to_string()),
                    ("userName", user_name()),
                ],
            ),
            "#cannot-install-update-because-ui-folder-is-not-writable-by-the-user",
        ));
    }
    None
}

/// [`HealthProvider`] serving the results of the last [`ConfigHealth::refresh`].
///
/// Upstream runs checks on startup, on events and on a schedule rather than
/// per request; these checks only read configuration and the file system, so
/// they run at startup; call `refresh` after a config change.
pub struct ConfigHealth {
    inputs: RwLock<HealthInputs>,
    results: RwLock<Vec<HealthCheck>>,
}

impl ConfigHealth {
    pub fn new(inputs: HealthInputs) -> Self {
        let health = Self {
            inputs: RwLock::new(inputs),
            results: RwLock::new(Vec::new()),
        };
        health.refresh();
        health
    }

    /// Re-runs the checks.
    pub fn refresh(&self) {
        let results = match self.inputs.read() {
            Ok(inputs) => run_checks(&inputs),
            Err(_) => return,
        };
        if let Ok(mut guard) = self.results.write() {
            *guard = results;
        }
    }
}

#[async_trait]
impl HealthProvider for ConfigHealth {
    async fn health_checks(&self) -> Result<Vec<HealthCheck>, ServiceError> {
        Ok(match self.results.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigFile, Env, Secret};

    fn inputs() -> HealthInputs {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::load(dir.path().join("config.xml"), &Env::default()).unwrap();
        HealthInputs {
            config: file.config().clone(),
            startup_folder: PathBuf::from("/app/sonarr/bin"),
            app_data: PathBuf::from("/config"),
            is_docker: true,
            package_global_message: None,
        }
    }

    #[test]
    fn healthy_defaults() {
        assert_eq!(run_checks(&inputs()), Vec::new());
    }

    #[test]
    fn app_data_inside_startup_folder() {
        let mut i = inputs();
        i.app_data = PathBuf::from("/app/sonarr/bin/data");
        let c = app_data_location(&i).unwrap();
        assert_eq!(c.source, "AppDataLocationCheck");
        assert_eq!(c.kind, HealthCheckResult::Warning);
        assert_eq!(
            c.message,
            "Updating will not be possible to prevent deleting AppData on Update"
        );
        assert_eq!(
            c.wiki_url.as_deref(),
            Some("https://wiki.servarr.com/sonarr/system#updating-will-not-be-possible-to-prevent-deleting-appdata-on-update")
        );
        i.app_data = PathBuf::from("/app/sonarr/bin");
        assert!(app_data_location(&i).is_some());
        i.app_data = PathBuf::from("/app/sonarr/binary");
        assert!(app_data_location(&i).is_none());
    }

    #[test]
    fn short_api_key() {
        let mut i = inputs();
        i.config.api_key = Secret::new("short");
        let c = api_key_validation(&i).unwrap();
        assert_eq!(
            c.message,
            "Please update your API key to be at least 20 characters long. You can do this via settings or the config file"
        );
        assert_eq!(
            c.wiki_url.as_deref(),
            Some("https://wiki.servarr.com/sonarr/system#invalid-api-key")
        );
    }

    #[test]
    fn allowed_hosts_when_auth_disabled_for_local() {
        let mut i = inputs();
        i.config.authentication_required = AuthenticationRequiredType::DisabledForLocalAddresses;
        let c = allowed_hosts(&i).unwrap();
        assert!(c
            .message
            .starts_with("Allowed Hosts is not configured, Sonarr will accept"));
        i.config.allowed_hosts = "0.0.0.0, sonarr.local".into();
        assert!(allowed_hosts(&i).is_none());
        i.config.allowed_hosts = "*".into();
        assert!(allowed_hosts(&i).is_some());
        i.config.allowed_hosts = "::".into();
        assert!(allowed_hosts(&i).is_some());
    }

    #[test]
    fn allowed_hosts_parser() {
        assert_eq!(
            parse_allowed_hosts("sonarr.local, 192.168.1.5; myhost"),
            ["sonarr.local", "192.168.1.5", "myhost"]
        );
        assert_eq!(
            parse_allowed_hosts("::1, 2001:db8::1, [fe80::1]"),
            ["[::1]", "[2001:db8::1]", "[fe80::1]"]
        );
        assert_eq!(parse_allowed_hosts("::1,[::1]"), ["[::1]"]);
        assert_eq!(parse_allowed_hosts("a,,b, a "), ["a", "b"]);
        assert!(parse_allowed_hosts("  ").is_empty());
    }

    #[test]
    fn reset_token() {
        let mut i = inputs();
        i.config.reset_token = Some(Secret::new("short"));
        let c = password_reset_token(&i).unwrap();
        assert_eq!(c.kind, HealthCheckResult::Warning);
        assert!(c.message.contains("shorter than 20 characters"));
        i.config.reset_token = Some(Secret::new("x".repeat(20)));
        assert_eq!(
            password_reset_token(&i).unwrap().kind,
            HealthCheckResult::Notice
        );
    }

    #[test]
    fn package_message() {
        let mut i = inputs();
        i.package_global_message = Some("Error:Broken package".into());
        let c = package_global_message(&i).unwrap();
        assert_eq!(c.kind, HealthCheckResult::Error);
        assert_eq!(c.message, "Broken package");
        i.package_global_message = Some("Warn:Careful".into());
        assert_eq!(
            package_global_message(&i).unwrap().kind,
            HealthCheckResult::Warning
        );
        i.package_global_message = Some("Hi".into());
        assert_eq!(
            package_global_message(&i).unwrap().kind,
            HealthCheckResult::Notice
        );
    }

    #[test]
    fn oidc() {
        let mut i = inputs();
        i.config.authentication_method = AuthenticationType::Oidc;
        assert_eq!(
            oidc_configuration(&i).unwrap().wiki_url.as_deref(),
            Some("https://wiki.servarr.com/sonarr/system#oidc-not-configured")
        );
        i.config.oidc_authority = "http://idp".into();
        i.config.oidc_client_id = "id".into();
        i.config.oidc_client_secret = Secret::new("s");
        i.config.oidc_user_identifier = "sub".into();
        i.config.oidc_scopes = "openid profile".into();
        assert_eq!(
            oidc_configuration(&i).unwrap().message,
            "The OIDC Authority must start with 'https://'"
        );
        i.config.oidc_authority = "HTTPS://idp".into();
        assert!(oidc_configuration(&i).is_none());
    }

    #[test]
    fn update_folder_not_writable() {
        let mut i = inputs();
        i.is_docker = false;
        i.config.update_automatically = true;
        i.config.update_mechanism = UpdateMechanism::BuiltIn;
        let c = update_folders(&i, |_| false).unwrap();
        assert!(c
            .message
            .starts_with("Cannot install update because startup folder '/app/sonarr/bin'"));
        let c = update_folders(&i, |p| !p.ends_with("UI")).unwrap();
        assert!(c.message.contains("UI folder '/app/sonarr/bin/UI'"));
        assert!(update_folders(&i, |_| true).is_none());
        i.is_docker = true;
        assert!(update_folders(&i, |_| false).is_none());
    }
}
