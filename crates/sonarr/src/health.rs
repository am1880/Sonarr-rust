//! The host side of the health checks: what the checks in
//! `sonarr_core::services::maintenance::health` read from `config.xml`
//! and the host (folders, Docker, package message).
//!
//! The `config.xml` values are read from the `config/host` store on every
//! run, so the checks see saved changes; settings only available from the
//! environment (`SONARR__AUTH__RESETTOKEN`) come from the start-up
//! configuration.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use sonarr_api::controllers::frontend::HostConfigStore;
use sonarr_core::services::maintenance::host::{HostSettings, HostSettingsSource};

use crate::config::AppConfig;
use crate::system::HostInfo;

/// [`HostSettingsSource`] over `config.xml` and the detected host.
pub struct ConfigHostSettings {
    store: Option<Arc<dyn HostConfigStore>>,
    startup: AppConfig,
    base: HostSettings,
}

impl ConfigHostSettings {
    pub fn new(
        config: &AppConfig,
        host: &HostInfo,
        store: Option<Arc<dyn HostConfigStore>>,
    ) -> Self {
        let base = HostSettings {
            startup_folder: host.startup_folder.clone(),
            app_data: host.app_data.clone(),
            is_docker: host.os.is_docker,
            os_name: host.os.name.clone(),
            package_global_message: host.deployment.package_global_message.clone(),
            user_name: user_name(),
            ..Default::default()
        };
        Self {
            store,
            startup: config.clone(),
            base,
        }
    }
}

fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| rustix::process::geteuid().as_raw().to_string())
}

/// Fills the `config.xml` part of `base` from upstream-named values.
pub fn settings_from_values(
    base: &HostSettings,
    values: &BTreeMap<String, String>,
    reset_token: Option<String>,
) -> HostSettings {
    let get = |k: &str| values.get(k).cloned().unwrap_or_default();
    HostSettings {
        api_key: get("ApiKey"),
        allowed_hosts: get("AllowedHosts"),
        authentication_method: get("AuthenticationMethod"),
        authentication_required: get("AuthenticationRequired"),
        reset_token,
        oidc_authority: get("OidcAuthority"),
        oidc_client_id: get("OidcClientId"),
        oidc_client_secret: get("OidcClientSecret"),
        oidc_user_identifier: get("OidcUserIdentifier"),
        oidc_scopes: get("OidcScopes"),
        update_automatically: get("UpdateAutomatically").eq_ignore_ascii_case("true"),
        update_mechanism: get("UpdateMechanism"),
        ..base.clone()
    }
}

#[async_trait]
impl HostSettingsSource for ConfigHostSettings {
    async fn settings(&self) -> Option<HostSettings> {
        let values: BTreeMap<String, String> = match &self.store {
            Some(store) => match store.values().await {
                Ok(v) => v,
                Err(_) => self.startup_values(),
            },
            None => self.startup_values(),
        };
        let reset_token = self
            .startup
            .reset_token
            .as_ref()
            .map(|t| t.expose().to_string());
        Some(settings_from_values(&self.base, &values, reset_token))
    }
}

impl ConfigHostSettings {
    fn startup_values(&self) -> BTreeMap<String, String> {
        self.startup
            .to_upstream_dictionary()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigFile, Env};

    #[tokio::test]
    async fn reads_config_values() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::load(
            dir.path().join("config.xml"),
            &Env::from_pairs([("SONARR__AUTH__RESETTOKEN", "x".repeat(25).as_str())]),
        )
        .unwrap();
        let host = HostInfo::detect(dir.path(), chrono::Utc::now());
        let source = ConfigHostSettings::new(file.config(), &host, None);
        let s = source.settings().await.unwrap();
        assert_eq!(s.api_key, file.config().api_key.expose());
        assert_eq!(
            s.authentication_method,
            file.config().authentication_method.to_string()
        );
        assert_eq!(
            s.update_mechanism,
            file.config().update_mechanism.to_string()
        );
        assert_eq!(s.reset_token.as_deref().map(str::len), Some(25));
        assert_eq!(s.app_data, dir.path());
    }
}
