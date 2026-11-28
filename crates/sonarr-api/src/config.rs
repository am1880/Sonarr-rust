//! Settings the HTTP layer needs (upstream `IConfigFileProvider` members
//! and `BuildInfo`), supplied by the binary from `config.xml` /
//! `SONARR__*` overrides.

use std::net::IpAddr;

use chrono::{DateTime, Utc};

use crate::net::IpNetwork;
use crate::resources::{AuthenticationRequiredType, AuthenticationType};

/// HTTP-facing configuration. `Debug` redacts the API key.
#[derive(Clone, PartialEq)]
pub struct ApiConfig {
    /// `ApiKey`. Never log it.
    pub api_key: String,
    /// `UrlBase`, normalised by [`normalize_url_base`] (`""` or `/sonarr`).
    pub url_base: String,
    /// `InstanceName` (default `Sonarr`).
    pub instance_name: String,
    /// `AuthenticationMethod`.
    pub authentication_method: AuthenticationType,
    /// `AuthenticationRequired`.
    pub authentication_required: AuthenticationRequiredType,
    /// `TrustCgnatIpAddresses`.
    pub trust_cgnat_ip_addresses: bool,
    /// `TrustedNetworks`: proxies whose `X-Forwarded-*` headers are honoured
    /// in addition to loopback (ASP.NET's default known proxy/network).
    pub trusted_networks: Vec<IpNetwork>,
    /// `BuildInfo.Version`, e.g. `4.0.0.0`.
    pub version: String,
    /// `Branch` (e.g. `main`).
    pub branch: String,
    /// `BuildInfo.BuildDateTime`.
    pub build_time: DateTime<Utc>,
    /// `BuildInfo.IsDebug`.
    pub is_debug: bool,
    /// `RuntimeInfo.IsProduction`.
    pub is_production: bool,
    /// `Theme` (`auto`, `light`, `dark`).
    pub theme: String,
    /// `AnalyticsEnabled` (upstream `AnalyticsService.IsEnabled` also
    /// requires production).
    pub analytics_enabled: bool,
    /// `HashUtil.AnonymousToken()`; see [`anonymous_token`].
    pub user_hash: String,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            url_base: String::new(),
            instance_name: "Sonarr".to_string(),
            authentication_method: AuthenticationType::None,
            authentication_required: AuthenticationRequiredType::Enabled,
            trust_cgnat_ip_addresses: false,
            trusted_networks: Vec::new(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            branch: "main".to_string(),
            build_time: DateTime::<Utc>::default(),
            is_debug: cfg!(debug_assertions),
            is_production: true,
            theme: "auto".to_string(),
            analytics_enabled: false,
            user_hash: String::new(),
        }
    }
}

impl std::fmt::Debug for ApiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiConfig")
            .field("api_key", &"<redacted>")
            .field("url_base", &self.url_base)
            .field("instance_name", &self.instance_name)
            .field("authentication_method", &self.authentication_method)
            .field("authentication_required", &self.authentication_required)
            .field("version", &self.version)
            .field("branch", &self.branch)
            .finish_non_exhaustive()
    }
}

impl ApiConfig {
    /// `BuildInfo.Release`: `{version}-{branch}`.
    pub fn release(&self) -> String {
        format!("{}-{}", self.version, self.branch)
    }

    /// `EffectiveAuthenticationMethod()`. OIDC is not implemented here, so
    /// it falls back to Forms as upstream does for an unconfigured OIDC
    /// provider; the obsolete Basic method is treated as Forms too.
    pub fn effective_authentication_method(&self) -> AuthenticationType {
        match self.authentication_method {
            AuthenticationType::Oidc | AuthenticationType::Basic => AuthenticationType::Forms,
            other => other,
        }
    }

    /// What the UI is told about analytics. Always off: upstream's frontend
    /// reports errors to the Sonarr team's Sentry project when this is on,
    /// and errors from this rewrite are not theirs to receive. The
    /// `AnalyticsEnabled` setting itself is still stored and shown.
    pub fn analytics_active(&self) -> bool {
        false
    }
}

/// Normalises a URL base as upstream's `ConfigFileProvider.UrlBase` does:
/// trimmed of whitespace and slashes, then prefixed with `/` unless empty.
pub fn normalize_url_base(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

/// `HashUtil.AnonymousToken()`: CRC-32 (hex, 8 chars) of
/// `"{processorCount}_{platform}_{machineName}_{userName}"`.
pub fn anonymous_token(
    processor_count: usize,
    platform: &str,
    machine: &str,
    user: &str,
) -> String {
    crc32_hex(format!("{processor_count}_{platform}_{machine}_{user}").as_bytes())
}

/// `HashUtil.CalculateCrc`: `{crc:x8}` of the bytes (IEEE polynomial).
pub fn crc32_hex(bytes: &[u8]) -> String {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (!(crc & 1)).wrapping_add(1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    format!("{:08x}", !crc)
}

/// Whether `ip` is a trusted forwarding proxy: loopback (ASP.NET's default
/// `KnownProxies`/`KnownNetworks`) or one of `trusted`.
pub fn is_trusted_proxy(ip: IpAddr, trusted: &[IpNetwork]) -> bool {
    let ip = crate::net::unmap(ip);
    ip.is_loopback() || trusted.iter().any(|n| n.contains(ip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_base_normalisation() {
        assert_eq!(normalize_url_base(""), "");
        assert_eq!(normalize_url_base("/"), "");
        assert_eq!(normalize_url_base("sonarr"), "/sonarr");
        assert_eq!(normalize_url_base(" /sonarr/ "), "/sonarr");
        assert_eq!(normalize_url_base("/a/b/"), "/a/b");
    }

    #[test]
    fn crc_matches_reference() {
        assert_eq!(crc32_hex(b"123456789"), "cbf43926");
        assert_eq!(crc32_hex(b""), "00000000");
    }

    #[test]
    fn effective_method() {
        let mut c = ApiConfig {
            authentication_method: AuthenticationType::Oidc,
            ..Default::default()
        };
        assert_eq!(
            c.effective_authentication_method(),
            AuthenticationType::Forms
        );
        c.authentication_method = AuthenticationType::External;
        assert_eq!(
            c.effective_authentication_method(),
            AuthenticationType::External
        );
        assert_eq!(c.release(), format!("{}-main", c.version));
    }
}
