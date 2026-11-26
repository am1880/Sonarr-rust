//! `Sonarr.Api.V3/Config/HostConfigController.cs` (v4): `GET config/host`,
//! `GET config/host/{id}`, `PUT config/host/{id}`.
//!
//! Settings come from `config.xml` (through [`HostConfigStore`]) and the
//! `Config` table (proxy, certificate validation, backups, application
//! URL); username and password from `Users`.
//!
//! Difference from v4: the stored password hash is never returned; the
//! password reads as `********` (as upstream's later versions do), and a
//! PUT carrying `********` keeps the stored password.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use sonarr_core::services::auth::{HostDbSettings, UserService};

use super::context::Frontend;
use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::net::IpNetwork;
use crate::resources::{
    AuthenticationRequiredType, AuthenticationType, HostConfigResource, UpdateMechanism,
};
use crate::state::AppState;

/// Upstream's placeholder for secrets that are not sent to the client.
pub const PRIVATE_VALUE: &str = "********";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/config/host", get(get_host_config))
        .route("/config/host/{id}", get(get_by_id).put(save_host_config))
}

fn store(
    frontend: &Option<Extension<Arc<Frontend>>>,
) -> ApiResult<Arc<dyn super::HostConfigStore>> {
    frontend
        .as_ref()
        .and_then(|f| f.host_config().cloned())
        .ok_or_else(|| ApiError::Internal("host configuration is not available".into()))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(e.to_string())
}

/// PascalCase `ToString()` of an enum from its camelCase wire name.
fn pascal(wire: &str) -> String {
    let mut c = wire.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn dotnet_bool(v: bool) -> String {
    if v { "True" } else { "False" }.to_string()
}

fn get_str(map: &BTreeMap<String, String>, key: &str) -> String {
    map.get(key).cloned().unwrap_or_default()
}

fn get_bool(map: &BTreeMap<String, String>, key: &str) -> bool {
    map.get(key)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn get_int(map: &BTreeMap<String, String>, key: &str, default: i32) -> i32 {
    map.get(key)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn get_enum<T: FromStr + Default>(map: &BTreeMap<String, String>, key: &str) -> T {
    map.get(key)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_default()
}

/// `HostConfigResourceMapper.ToResource` + the user fields of
/// `GetHostConfig`.
pub fn to_resource(
    file: &BTreeMap<String, String>,
    db: &BTreeMap<String, String>,
    user: Option<&sonarr_core::services::auth::User>,
) -> HostConfigResource {
    let s = |k: &str| Some(get_str(file, k));
    HostConfigResource {
        id: 1,
        bind_address: s("BindAddress"),
        port: get_int(file, "Port", 8989),
        ssl_port: get_int(file, "SslPort", 9898),
        enable_ssl: get_bool(file, "EnableSsl"),
        launch_browser: get_bool(file, "LaunchBrowser"),
        authentication_method: get_enum(file, "AuthenticationMethod"),
        authentication_required: get_enum(file, "AuthenticationRequired"),
        allowed_hosts: s("AllowedHosts"),
        analytics_enabled: get_bool(file, "AnalyticsEnabled"),
        username: Some(user.map(|u| u.username.clone()).unwrap_or_default()),
        password: Some(if user.is_some_and(|u| u.has_password) {
            PRIVATE_VALUE.to_string()
        } else {
            String::new()
        }),
        password_confirmation: Some(String::new()),
        log_level: s("LogLevel"),
        log_size_limit: get_int(file, "LogSizeLimit", 1),
        console_log_level: s("ConsoleLogLevel"),
        branch: s("Branch"),
        api_key: s("ApiKey"),
        ssl_cert_path: s("SslCertPath"),
        ssl_cert_password: s("SslCertPassword"),
        url_base: s("UrlBase"),
        trusted_networks: s("TrustedNetworks"),
        instance_name: s("InstanceName"),
        application_url: Some(get_str(db, "ApplicationUrl")),
        update_automatically: get_bool(file, "UpdateAutomatically"),
        update_mechanism: get_enum(file, "UpdateMechanism"),
        update_script_path: s("UpdateScriptPath"),
        proxy_enabled: get_bool(db, "ProxyEnabled"),
        proxy_type: get_enum(db, "ProxyType"),
        proxy_hostname: Some(get_str(db, "ProxyHostname")),
        proxy_port: get_int(db, "ProxyPort", 8080),
        proxy_username: Some(get_str(db, "ProxyUsername")),
        proxy_password: Some(get_str(db, "ProxyPassword")),
        proxy_bypass_filter: Some(get_str(db, "ProxyBypassFilter")),
        proxy_bypass_local_addresses: get_bool(db, "ProxyBypassLocalAddresses"),
        certificate_validation: get_enum(db, "CertificateValidation"),
        backup_folder: Some(get_str(db, "BackupFolder")),
        backup_interval: get_int(db, "BackupInterval", 7),
        backup_retention: get_int(db, "BackupRetention", 28),
        trust_cgnat_ip_addresses: get_bool(file, "TrustCgnatIpAddresses"),
        ..Default::default()
    }
}

/// The resource as upstream's reflection dictionary (`prop.Name` → value
/// `ToString()`), for both `SaveConfigDictionary` calls. `None` strings
/// are left out (upstream skips null values).
pub fn to_dictionary(r: &HostConfigResource) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut put = |k: &str, v: Option<String>| {
        if let Some(v) = v {
            m.insert(k.to_string(), v);
        }
    };
    put("BindAddress", r.bind_address.clone());
    put("Port", Some(r.port.to_string()));
    put("SslPort", Some(r.ssl_port.to_string()));
    put("EnableSsl", Some(dotnet_bool(r.enable_ssl)));
    put("LaunchBrowser", Some(dotnet_bool(r.launch_browser)));
    put(
        "AuthenticationMethod",
        Some(pascal(r.authentication_method.as_str())),
    );
    put(
        "AuthenticationRequired",
        Some(pascal(r.authentication_required.as_str())),
    );
    put("AllowedHosts", r.allowed_hosts.clone());
    put("AnalyticsEnabled", Some(dotnet_bool(r.analytics_enabled)));
    put("LogLevel", r.log_level.clone());
    put("LogSizeLimit", Some(r.log_size_limit.to_string()));
    put("ConsoleLogLevel", r.console_log_level.clone());
    put("Branch", r.branch.clone());
    put("SslCertPath", r.ssl_cert_path.clone());
    put("SslCertPassword", r.ssl_cert_password.clone());
    put("UrlBase", r.url_base.clone());
    put("TrustedNetworks", r.trusted_networks.clone());
    put("InstanceName", r.instance_name.clone());
    put(
        "UpdateAutomatically",
        Some(dotnet_bool(r.update_automatically)),
    );
    put("UpdateMechanism", Some(pascal(r.update_mechanism.as_str())));
    put("UpdateScriptPath", r.update_script_path.clone());
    put(
        "TrustCgnatIpAddresses",
        Some(dotnet_bool(r.trust_cgnat_ip_addresses)),
    );
    // `IConfigService` (database) settings.
    put("ApplicationUrl", r.application_url.clone());
    put("ProxyEnabled", Some(dotnet_bool(r.proxy_enabled)));
    put("ProxyType", Some(pascal(r.proxy_type.as_str())));
    put("ProxyHostname", r.proxy_hostname.clone());
    put("ProxyPort", Some(r.proxy_port.to_string()));
    put("ProxyUsername", r.proxy_username.clone());
    put("ProxyPassword", r.proxy_password.clone());
    put("ProxyBypassFilter", r.proxy_bypass_filter.clone());
    put(
        "ProxyBypassLocalAddresses",
        Some(dotnet_bool(r.proxy_bypass_local_addresses)),
    );
    put(
        "CertificateValidation",
        Some(pascal(r.certificate_validation.as_str())),
    );
    put("BackupFolder", r.backup_folder.clone());
    put("BackupInterval", Some(r.backup_interval.to_string()));
    put("BackupRetention", Some(r.backup_retention.to_string()));
    m
}

/// `IPNetworkParser.NormalizeList`.
pub fn normalize_network_list(value: &str) -> String {
    value
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// `AllowedHostsParser.Parse`.
pub fn parse_allowed_hosts(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in value
        .split([',', ';'])
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        let normalized = match entry.parse::<IpAddr>() {
            Ok(IpAddr::V6(v6)) => format!("[{v6}]"),
            _ => entry.to_string(),
        };
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    out
}

/// `Uri.CheckHostName(host) == Dns`, approximately: dot-separated labels of
/// letters, digits, `-` and `_`.
fn is_dns_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && !l.starts_with('-')
        })
}

/// `AllowedHostsParser.IsValidHost`.
fn is_valid_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix("*.") {
        return is_dns_name(rest);
    }
    if host.parse::<IpAddr>().is_ok() {
        return true;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    is_dns_name(host)
}

fn is_valid_ip_network_list(value: &str) -> bool {
    value
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .all(|e| IpNetwork::parse(e).is_some())
}

/// `RuleBuilderExtensions.ValidPort`.
fn is_valid_port(port: i32) -> bool {
    (1..=65535).contains(&port) && (port > 1024 || port == 80 || port == 443)
}

/// `ValidUrlBase`: `^(?!\/?https?://[-_a-z0-9.]+)`.
fn is_valid_url_base(url_base: &str) -> bool {
    let s = url_base.strip_prefix('/').unwrap_or(url_base);
    let lower = s.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    match rest {
        Some(r) => !r
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        None => true,
    }
}

/// `Path.IsPathRooted` on Linux.
fn is_rooted(p: &str) -> bool {
    p.starts_with('/')
}

/// The v4 `SharedValidator` rules.
pub async fn validate(r: &HostConfigResource) -> Vec<ValidationFailure> {
    let mut f = Vec::new();
    let mut fail = |prop: &str, msg: String, value: serde_json::Value| {
        f.push(ValidationFailure::new(prop, msg).with_attempted_value(value));
    };
    let str_val = |v: &Option<String>| v.clone().map(serde_json::Value::from).unwrap_or_default();

    let bind = r.bind_address.as_deref().unwrap_or_default();
    if bind != "*" && bind != "localhost" && bind.parse::<IpAddr>().is_err() {
        fail(
            "BindAddress",
            "Must contain wildcard (*) or a valid IP Address".into(),
            str_val(&r.bind_address),
        );
    }
    if !is_valid_port(r.port) {
        fail(
            "Port",
            format!(
                "'Port' must be between 1 and 65535. You entered {}.",
                r.port
            ),
            r.port.into(),
        );
    }
    match &r.allowed_hosts {
        None => fail(
            "AllowedHosts",
            "'Allowed Hosts' must not be empty.".into(),
            serde_json::Value::Null,
        ),
        Some(hosts) => {
            let parsed = parse_allowed_hosts(hosts);
            if r.authentication_required != AuthenticationRequiredType::Enabled && parsed.is_empty()
            {
                fail(
                    "AllowedHosts",
                    "Allowed Hosts is required when 'Authentication Required' is not 'Enabled'"
                        .into(),
                    hosts.clone().into(),
                );
            }
            if !hosts.trim().is_empty() {
                if parsed.is_empty() || !parsed.iter().all(|h| is_valid_host(h)) {
                    fail(
                        "AllowedHosts",
                        "Must be a comma separated list of host names or IP addresses only, without a protocol or port".into(),
                        hosts.clone().into(),
                    );
                } else if parsed.iter().any(|h| h == "0.0.0.0" || h == "[::]") {
                    fail(
                        "AllowedHosts",
                        "0.0.0.0 and [::] are not host names, leave empty to allow all hosts"
                            .into(),
                        hosts.clone().into(),
                    );
                }
            }
        }
    }
    if !is_valid_url_base(r.url_base.as_deref().unwrap_or_default()) {
        fail(
            "UrlBase",
            "Must be a valid URL path (ie: '/sonarr')".into(),
            str_val(&r.url_base),
        );
    }
    if !is_valid_ip_network_list(r.trusted_networks.as_deref().unwrap_or_default()) {
        fail(
            "TrustedNetworks",
            "Must be a comma separated list of IP addresses or networks in CIDR notation, such as 172.17.0.1, 10.0.0.0/8 or fc00::/7".into(),
            str_val(&r.trusted_networks),
        );
    }
    let instance = r.instance_name.as_deref().unwrap_or_default();
    if instance.trim().is_empty() {
        fail(
            "InstanceName",
            "'Instance Name' must not be empty.".into(),
            str_val(&r.instance_name),
        );
    } else if !(instance.starts_with("Sonarr") || instance.ends_with("Sonarr")) {
        fail(
            "InstanceName",
            "Must start or end with Sonarr".into(),
            str_val(&r.instance_name),
        );
    }
    if matches!(
        r.authentication_method,
        AuthenticationType::Basic | AuthenticationType::Forms
    ) {
        if r.username.as_deref().unwrap_or_default().trim().is_empty() {
            fail(
                "Username",
                "'Username' must not be empty.".into(),
                str_val(&r.username),
            );
        }
        if r.password.as_deref().unwrap_or_default().trim().is_empty() {
            fail(
                "Password",
                "'Password' must not be empty.".into(),
                serde_json::Value::Null,
            );
        }
    }
    let password = r.password.as_deref().unwrap_or_default();
    if password != PRIVATE_VALUE && r.password != r.password_confirmation {
        fail(
            "PasswordConfirmation",
            "Must match Password".into(),
            serde_json::Value::Null,
        );
    }
    if r.enable_ssl {
        if !is_valid_port(r.ssl_port) {
            fail(
                "SslPort",
                format!(
                    "'Ssl Port' must be between 1 and 65535. You entered {}.",
                    r.ssl_port
                ),
                r.ssl_port.into(),
            );
        }
        if r.ssl_port == r.port {
            fail(
                "SslPort",
                format!("'Ssl Port' must not be equal to '{}'.", r.port),
                r.ssl_port.into(),
            );
        }
        let cert = r.ssl_cert_path.as_deref().unwrap_or_default();
        if cert.trim().is_empty() {
            fail(
                "SslCertPath",
                "'Ssl Cert Path' must not be empty.".into(),
                str_val(&r.ssl_cert_path),
            );
        } else if !is_rooted(cert) {
            fail(
                "SslCertPath",
                "Invalid Path".into(),
                str_val(&r.ssl_cert_path),
            );
        } else if !tokio::fs::metadata(cert)
            .await
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            fail(
                "SslCertPath",
                "File does not exist".into(),
                str_val(&r.ssl_cert_path),
            );
        }
    }
    if !(1..=10).contains(&r.log_size_limit) {
        fail(
            "LogSizeLimit",
            format!(
                "'Log Size Limit' must be between 1 and 10. You entered {}.",
                r.log_size_limit
            ),
            r.log_size_limit.into(),
        );
    }
    if r.branch.as_deref().unwrap_or_default().trim().is_empty() {
        fail(
            "Branch",
            "Branch name is required, 'main' is the default".into(),
            str_val(&r.branch),
        );
    }
    if r.update_mechanism == UpdateMechanism::Script
        && !is_rooted(r.update_script_path.as_deref().unwrap_or_default())
    {
        fail(
            "UpdateScriptPath",
            "Invalid Path".into(),
            str_val(&r.update_script_path),
        );
    }
    if let Some(folder) = r.backup_folder.as_deref() {
        if is_rooted(folder) && folder.contains('\0') {
            fail("BackupFolder", "Invalid Path".into(), folder.into());
        }
    }
    if !(1..=7).contains(&r.backup_interval) {
        fail(
            "BackupInterval",
            format!(
                "'Backup Interval' must be between 1 and 7. You entered {}.",
                r.backup_interval
            ),
            r.backup_interval.into(),
        );
    }
    if !(1..=90).contains(&r.backup_retention) {
        fail(
            "BackupRetention",
            format!(
                "'Backup Retention' must be between 1 and 90. You entered {}.",
                r.backup_retention
            ),
            r.backup_retention.into(),
        );
    }
    f
}

async fn load_resource(
    state: &AppState,
    frontend: &Option<Extension<Arc<Frontend>>>,
) -> ApiResult<HostConfigResource> {
    let file = store(frontend)?.values().await?;
    let core = state.core()?;
    let db = HostDbSettings::new(core.main_db())
        .load()
        .await
        .map_err(internal)?;
    let user = UserService::new(core.main_db())
        .find_user()
        .await
        .map_err(internal)?;
    Ok(to_resource(&file, &db, user.as_ref()))
}

async fn get_host_config(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
) -> ApiResult<ApiJson<HostConfigResource>> {
    Ok(ApiJson::ok(load_resource(&state, &frontend).await?))
}

async fn get_by_id(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<HostConfigResource>> {
    validate_id(id)?;
    Ok(ApiJson::ok(load_resource(&state, &frontend).await?))
}

async fn save_host_config(
    State(state): State<AppState>,
    frontend: Option<Extension<Arc<Frontend>>>,
    IdPath(id): IdPath,
    ApiJsonBody(mut resource): ApiJsonBody<HostConfigResource>,
) -> ApiResult<Response> {
    // `[RestPutById]`: the route id wins over the body's.
    resource.id = id;
    validate_id(id)?;
    let failures = validate(&resource).await;
    if !failures.is_empty() {
        return Err(ApiError::Validation(failures));
    }
    resource.trusted_networks = resource
        .trusted_networks
        .as_deref()
        .map(normalize_network_list);

    let store = store(&frontend)?;
    let core = state.core()?;
    let dictionary = to_dictionary(&resource);

    let file_keys: BTreeMap<String, String> = dictionary
        .iter()
        .filter(|(k, _)| {
            !sonarr_core::services::auth::host_settings::HOST_DB_SETTINGS
                .iter()
                .any(|(n, _)| n == k)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut new_config = store.save(file_keys).await?;
    // Upstream applies a changed URL base only after a restart.
    new_config.url_base = state.config().url_base.clone();
    state.set_config(new_config);

    HostDbSettings::new(core.main_db())
        .save(&dictionary)
        .await
        .map_err(internal)?;

    let username = resource.username.as_deref().unwrap_or_default();
    let password = resource.password.as_deref().unwrap_or_default();
    if !username.trim().is_empty() && !password.trim().is_empty() {
        let password = (password != PRIVATE_VALUE).then_some(password);
        UserService::new(core.main_db())
            .upsert(username, password)
            .await
            .map_err(internal)?;
    }
    if let Some(f) = &frontend {
        f.clear_cache();
    }

    // `Accepted(id)`: 202 with the stored resource.
    let body = load_resource(&state, &frontend).await?;
    let mut res = ApiJson::ok(body)
        .with_status(StatusCode::ACCEPTED)
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&format!(
        "{}/api/v3/config/host/{id}",
        state.config().url_base
    )) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(
            parse_allowed_hosts("sonarr.local, 192.168.1.5; myhost"),
            vec!["sonarr.local", "192.168.1.5", "myhost"]
        );
        assert_eq!(parse_allowed_hosts("::1,[::1]"), vec!["[::1]"]);
        assert_eq!(parse_allowed_hosts("a,,b, a "), vec!["a", "b"]);
        assert!(parse_allowed_hosts("  ").is_empty());
        assert!(is_valid_host("*.example.com"));
        assert!(is_valid_host("[::1]"));
        assert!(!is_valid_host("http://x"));
        assert!(!is_valid_host("host:8989"));
    }

    #[test]
    fn rules() {
        assert!(is_valid_port(8989) && is_valid_port(80) && !is_valid_port(81));
        assert!(!is_valid_port(0) && !is_valid_port(70000));
        assert!(is_valid_url_base("/sonarr") && is_valid_url_base(""));
        assert!(!is_valid_url_base("http://host"));
        assert!(!is_valid_url_base("/https://host"));
        assert_eq!(
            normalize_network_list(" 10.0.0.0/8 ,, 1.2.3.4"),
            "10.0.0.0/8, 1.2.3.4"
        );
        assert_eq!(
            pascal("disabledForLocalAddresses"),
            "DisabledForLocalAddresses"
        );
    }
}
