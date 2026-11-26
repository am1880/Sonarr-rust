//! The database-backed (`Config` table) part of `config/host`: upstream
//! `IConfigService` members that `HostConfigResource` exposes (proxy,
//! certificate validation, backups, application URL), with upstream's
//! defaults and `SaveConfigDictionary` semantics (only changed values are
//! written; keys stored lower-case; booleans `True`/`False`).

use std::collections::BTreeMap;

use sonarr_db::repositories::profiles::ConfigRepository;
use sonarr_db::Database;

use super::AuthError;

/// `(key, default)` for every host setting kept in the `Config` table, in
/// upstream's `ConfigService` spelling.
pub const HOST_DB_SETTINGS: &[(&str, &str)] = &[
    ("ProxyEnabled", "False"),
    ("ProxyType", "Http"),
    ("ProxyHostname", ""),
    ("ProxyPort", "8080"),
    ("ProxyUsername", ""),
    ("ProxyPassword", ""),
    ("ProxyBypassFilter", ""),
    ("ProxyBypassLocalAddresses", "True"),
    ("CertificateValidation", "Enabled"),
    ("BackupFolder", "Backups"),
    ("BackupInterval", "7"),
    ("BackupRetention", "28"),
    ("ApplicationUrl", ""),
];

/// Reads and writes the host settings in `Config`.
#[derive(Debug, Clone)]
pub struct HostDbSettings {
    repo: ConfigRepository,
}

impl HostDbSettings {
    pub fn new(db: &Database) -> Self {
        Self {
            repo: ConfigRepository::new(db.pool()),
        }
    }

    /// Every host setting (stored value, else upstream's default), keyed
    /// by upstream's PascalCase name.
    pub async fn load(&self) -> Result<BTreeMap<String, String>, AuthError> {
        let stored = self.repo.all_as_map().await?;
        Ok(HOST_DB_SETTINGS
            .iter()
            .map(|(key, default)| {
                let value = stored
                    .get(&key.to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| (*default).to_string());
                ((*key).to_string(), value)
            })
            .collect())
    }

    /// `SaveConfigDictionary`: writes the given known keys whose value
    /// differs from the current one. Returns whether anything changed.
    pub async fn save(&self, values: &BTreeMap<String, String>) -> Result<bool, AuthError> {
        let current = self.load().await?;
        let changed: BTreeMap<String, String> = values
            .iter()
            .filter_map(|(k, v)| {
                let (name, cur) = current.iter().find(|(n, _)| n.eq_ignore_ascii_case(k))?;
                (cur != v).then(|| (name.clone(), v.clone()))
            })
            .collect();
        if changed.is_empty() {
            return Ok(false);
        }
        self.repo.upsert_values(&changed).await?;
        Ok(true)
    }
}
