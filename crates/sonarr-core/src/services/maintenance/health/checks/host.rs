//! Checks over `config.xml` and the host: `AllowedHostsCheck`,
//! `ApiKeyValidationCheck`, `AppDataLocationCheck`,
//! `PackageGlobalMessageCheck`, `UpdateCheck` (the folder part; updates
//! come with the container image, so "update available" never fires), and
//! from upstream's develop branch `PasswordResetTokenCheck` and
//! `OidcConfigurationCheck` (configuration part).

use std::net::IpAddr;
use std::path::Path;

use async_trait::async_trait;

use super::super::{
    failed, ok, CheckContext, CheckOn, EventKind, HealthCheck, HealthCheckProvider,
    HealthCheckResult,
};
use crate::services::maintenance::host::HostSettings;
use crate::services::maintenance::strings::localized;

const API_KEY_MINIMUM_LENGTH: usize = 20;
const RESET_TOKEN_MINIMUM_LENGTH: usize = 20;

const CONFIG_FILE_SAVED: &[CheckOn] = &[CheckOn::always(EventKind::ConfigFileSaved)];

/// `AllowedHostsParser.Parse`: split on `,`/`;`, trim, bracket bare IPv6
/// addresses, de-duplicate.
pub fn parse_allowed_hosts(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for host in value
        .split([',', ';'])
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        let bracketed = host.starts_with('[') && host.ends_with(']');
        let host = match host.parse::<IpAddr>() {
            Ok(IpAddr::V6(_)) if !bracketed => format!("[{host}]"),
            _ => host.to_string(),
        };
        if !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

/// `AllowedHostsCheck`.
pub struct AllowedHostsCheck;

#[async_trait]
impl HealthCheckProvider for AllowedHostsCheck {
    fn source(&self) -> &'static str {
        "AllowedHostsCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CONFIG_FILE_SAVED
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        allowed_hosts(self.source(), &h)
    }
}

fn allowed_hosts(source: &str, h: &HostSettings) -> HealthCheck {
    let hosts = parse_allowed_hosts(&h.allowed_hosts);
    if !hosts.is_empty() && !hosts.iter().any(|h| h == "*") {
        return ok(source);
    }
    if !h.authentication_required.eq_ignore_ascii_case("Enabled") {
        tracing::warn!("Allowed Hosts is not configured, requests for any hostname will be accepted. You can set this via settings or the config file");
        return failed(
            source,
            HealthCheckResult::Warning,
            localized("AllowedHostsNotConfiguredHealthCheckMessage", &[]),
            Some("#allowed-hosts-not-configured"),
        );
    }
    ok(source)
}

/// `ApiKeyValidationCheck`.
pub struct ApiKeyValidationCheck;

#[async_trait]
impl HealthCheckProvider for ApiKeyValidationCheck {
    fn source(&self) -> &'static str {
        "ApiKeyValidationCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ConfigSaved),
            CheckOn::always(EventKind::ConfigFileSaved),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        if h.api_key.chars().count() < API_KEY_MINIMUM_LENGTH {
            tracing::warn!(
                "Please update your API key to be at least {API_KEY_MINIMUM_LENGTH} characters long. You can do this via settings or the config file"
            );
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized(
                    "ApiKeyValidationHealthCheckMessage",
                    &[("length", API_KEY_MINIMUM_LENGTH.to_string())],
                ),
                Some("#invalid-api-key"),
            );
        }
        ok(self.source())
    }
}

/// `AppDataLocationCheck`: the data folder is inside the program folder.
pub struct AppDataLocationCheck;

#[async_trait]
impl HealthCheckProvider for AppDataLocationCheck {
    fn source(&self) -> &'static str {
        "AppDataLocationCheck"
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        if h.startup_folder.as_os_str().is_empty() || !h.app_data.starts_with(&h.startup_folder) {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized("AppDataLocationHealthCheckMessage", &[]),
            Some("#updating-will-not-be-possible-to-prevent-deleting-appdata-on-update"),
        )
    }
}

/// `PackageGlobalMessageCheck`: the package maintainer's message.
pub struct PackageGlobalMessageCheck;

#[async_trait]
impl HealthCheckProvider for PackageGlobalMessageCheck {
    fn source(&self) -> &'static str {
        "PackageGlobalMessageCheck"
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        let Some(message) = h
            .package_global_message
            .as_deref()
            .filter(|m| !m.trim().is_empty())
        else {
            return ok(self.source());
        };
        let (kind, text) = if let Some(rest) = message.strip_prefix("Error:") {
            (HealthCheckResult::Error, rest)
        } else if let Some(rest) = message.strip_prefix("Warn:") {
            (HealthCheckResult::Warning, rest)
        } else {
            (HealthCheckResult::Notice, message)
        };
        failed(
            self.source(),
            kind,
            text.to_string(),
            Some("#package-maintainer-message"),
        )
    }
}

/// `PasswordResetTokenCheck` (upstream develop).
pub struct PasswordResetTokenCheck;

#[async_trait]
impl HealthCheckProvider for PasswordResetTokenCheck {
    fn source(&self) -> &'static str {
        "PasswordResetTokenCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CONFIG_FILE_SAVED
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        let Some(token) = h.reset_token.as_deref().filter(|t| !t.trim().is_empty()) else {
            return ok(self.source());
        };
        if token.chars().count() < RESET_TOKEN_MINIMUM_LENGTH {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized(
                    "PasswordResetTokenTooShortHealthCheckMessage",
                    &[("length", RESET_TOKEN_MINIMUM_LENGTH.to_string())],
                ),
                Some("#password-reset-token"),
            );
        }
        failed(
            self.source(),
            HealthCheckResult::Notice,
            localized("PasswordResetTokenConfiguredHealthCheckMessage", &[]),
            Some("#password-reset-token"),
        )
    }
}

/// `OidcConfigurationCheck` (upstream develop; the discovery part needs the
/// OIDC client, which is not ported).
pub struct OidcConfigurationCheck;

#[async_trait]
impl HealthCheckProvider for OidcConfigurationCheck {
    fn source(&self) -> &'static str {
        "OidcConfigurationCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CONFIG_FILE_SAVED
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(c) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        if !c.authentication_method.eq_ignore_ascii_case("Oidc") {
            return ok(self.source());
        }
        let scopes_have_openid = c
            .oidc_scopes
            .split([' ', ','])
            .map(str::trim)
            .any(|s| s == "openid");
        let configured = !c.oidc_authority.trim().is_empty()
            && !c.oidc_client_id.trim().is_empty()
            && !c.oidc_client_secret.trim().is_empty()
            && !c.oidc_user_identifier.trim().is_empty()
            && scopes_have_openid;
        if !configured {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("OidcNotConfiguredHealthCheckMessage", &[]),
                Some("#oidc-not-configured"),
            );
        }
        let secure = c
            .oidc_authority
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
        if !secure {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("OidcAuthorityNotSecureHealthCheckMessage", &[]),
                Some("#oidc-authority-not-secure"),
            );
        }
        ok(self.source())
    }
}

/// `UpdateCheck`: with built-in updates outside Docker, the program and UI
/// folders must be writable.
pub struct UpdateCheck;

#[async_trait]
impl HealthCheckProvider for UpdateCheck {
    fn source(&self) -> &'static str {
        "UpdateCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CONFIG_FILE_SAVED
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let Some(h) = cx.env.host.settings().await else {
            return ok(self.source());
        };
        if !(h.update_automatically
            && h.update_mechanism.eq_ignore_ascii_case("BuiltIn")
            && !h.is_docker)
        {
            return ok(self.source());
        }
        let startup = h.startup_folder.clone();
        let ui = startup.join("UI");
        let (startup_ok, ui_ok) = {
            let (s, u) = (startup.clone(), ui.clone());
            cx.disk(move |d| {
                let w = |p: &Path| d.folder_writable(&p.to_string_lossy());
                (w(&s), w(&u))
            })
            .await
            .unwrap_or((true, true))
        };
        if !startup_ok {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "UpdateStartupNotWritableHealthCheckMessage",
                    &[
                        ("startupFolder", startup.display().to_string()),
                        ("userName", h.user_name.clone()),
                    ],
                ),
                Some("#cannot-install-update-because-startup-folder-is-not-writable-by-the-user"),
            );
        }
        if !ui_ok {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "UpdateUiNotWritableHealthCheckMessage",
                    &[
                        ("uiFolder", ui.display().to_string()),
                        ("userName", h.user_name.clone()),
                    ],
                ),
                Some("#cannot-install-update-because-ui-folder-is-not-writable-by-the-user"),
            );
        }
        ok(self.source())
    }
}
