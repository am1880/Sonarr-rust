//! `ProxyCheck` and `SystemTimeCheck` (both ask Sonarr's services).

use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::super::{
    failed, ok, CheckContext, CheckOn, EventKind, HealthCheck, HealthCheckProvider,
    HealthCheckResult,
};
use crate::services::maintenance::strings::localized;
use crate::services::settings::ConfigService;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Upstream `HttpStatusCode.ToString()` for the codes the proxy test can
/// report.
fn status_name(code: reqwest::StatusCode) -> String {
    match code.as_u16() {
        400 => "BadRequest".into(),
        other => other.to_string(),
    }
}

/// `ProxyCheck`: the configured proxy does not resolve or cannot reach
/// Sonarr's services.
///
/// SOCKS proxies are only checked for name resolution: the HTTP client is
/// built without SOCKS support.
pub struct ProxyCheck;

#[async_trait]
impl HealthCheckProvider for ProxyCheck {
    fn source(&self) -> &'static str {
        "ProxyCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[CheckOn::always(EventKind::ConfigSaved)];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let config = match ConfigService::new(cx.ctx).load().await {
            Ok(c) => c,
            Err(_) => return ok(self.source()),
        };
        if !config.proxy_enabled {
            return ok(self.source());
        }
        let host = config.proxy_hostname.trim().to_string();
        let port = u16::try_from(config.proxy_port).unwrap_or(8080);
        let resolved = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map(|mut addrs| addrs.next().is_some())
            .unwrap_or(false);
        if !resolved {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "ProxyResolveIpHealthCheckMessage",
                    &[("proxyHostName", config.proxy_hostname.clone())],
                ),
                Some("#proxy-failed-resolve-ip"),
            );
        }
        // `ProxyType`: 0 = HTTP(S), 1 = SOCKS4, 2 = SOCKS5.
        if config.proxy_type != 0 {
            return ok(self.source());
        }
        let url = match cx.ctx.cloud_urls().services.join("ping") {
            Ok(u) => u,
            Err(_) => return ok(self.source()),
        };
        let client = reqwest::Proxy::all(format!("http://{host}:{port}"))
            .map(|p| {
                if config.proxy_username.is_empty() {
                    p
                } else {
                    p.basic_auth(&config.proxy_username, &config.proxy_password)
                }
            })
            .and_then(|proxy| {
                reqwest::Client::builder()
                    .proxy(proxy)
                    .timeout(REQUEST_TIMEOUT)
                    .build()
            });
        let result = match client {
            Ok(client) => client.get(url.clone()).send().await,
            Err(e) => {
                tracing::error!("Proxy Health Check failed: {e}");
                return failed(
                    self.source(),
                    HealthCheckResult::Error,
                    localized(
                        "ProxyFailedToTestHealthCheckMessage",
                        &[("url", url.to_string())],
                    ),
                    Some("#proxy-failed-test"),
                );
            }
        };
        match result {
            Ok(response) if response.status() == reqwest::StatusCode::BAD_REQUEST => {
                tracing::error!("Proxy Health Check failed: {}", response.status());
                failed(
                    self.source(),
                    HealthCheckResult::Error,
                    localized(
                        "ProxyBadRequestHealthCheckMessage",
                        &[("statusCode", status_name(response.status()))],
                    ),
                    Some("#proxy-failed-test"),
                )
            }
            Ok(_) => ok(self.source()),
            Err(e) => {
                tracing::error!("Proxy Health Check failed: {e}");
                failed(
                    self.source(),
                    HealthCheckResult::Error,
                    localized(
                        "ProxyFailedToTestHealthCheckMessage",
                        &[("url", url.to_string())],
                    ),
                    Some("#proxy-failed-test"),
                )
            }
        }
    }
}

/// `SystemTimeCheck`: the clock is more than a day off Sonarr's services.
pub struct SystemTimeCheck;

fn service_time(body: &serde_json::Value) -> Option<DateTime<Utc>> {
    let obj = body.as_object()?;
    let value = obj
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("dateTimeUtc"))
        .and_then(|(_, v)| v.as_str())?;
    DateTime::parse_from_rfc3339(value)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|n| n.and_utc())
        })
}

#[async_trait]
impl HealthCheckProvider for SystemTimeCheck {
    fn source(&self) -> &'static str {
        "SystemTimeCheck"
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let url = match cx.ctx.cloud_urls().services.join("time") {
            Ok(u) => u,
            Err(_) => return ok(self.source()),
        };
        let response = cx
            .ctx
            .http()
            .get(url)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .and_then(|r| r.error_for_status());
        let body: Option<serde_json::Value> = match response {
            Ok(r) => r.json().await.ok(),
            Err(e) => {
                tracing::warn!("Unable to verify system time: {e}");
                None
            }
        };
        let Some(remote) = body.as_ref().and_then(service_time) else {
            return ok(self.source());
        };
        let now = Utc::now();
        let off_days = (remote - now).num_seconds().abs() as f64 / 86_400.0;
        if off_days >= 1.0 {
            tracing::error!(
                "System time mismatch. SystemTime: {now} Expected Time: {remote}. Update system time"
            );
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("SystemTimeHealthCheckMessage", &[]),
                Some("#system-time-off"),
            );
        }
        ok(self.source())
    }
}
