//! Torznab settings (upstream `TorznabSettings.cs`).

use serde::{Deserialize, Serialize};

use crate::common::{null_as_default, SeedCriteriaSettings, ValidationResult, MINIMUM_SEEDERS};
use crate::newznab::NewznabSettings;

/// Settings of a Torznab indexer: the Newznab settings plus torrent options,
/// serialised flat like upstream's JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorznabSettings {
    #[serde(flatten)]
    pub newznab: NewznabSettings,
    #[serde(deserialize_with = "null_as_default")]
    pub minimum_seeders: i32,
    #[serde(deserialize_with = "null_as_default")]
    pub seed_criteria: SeedCriteriaSettings,
    #[serde(deserialize_with = "null_as_default")]
    pub reject_blocklisted_torrent_hashes_while_grabbing: bool,
    #[serde(deserialize_with = "null_as_default")]
    pub reject_torrent_files_with_blocked_extensions_while_grabbing: bool,
}

impl Default for TorznabSettings {
    fn default() -> Self {
        Self {
            newznab: NewznabSettings::default(),
            minimum_seeders: MINIMUM_SEEDERS,
            seed_criteria: SeedCriteriaSettings::default(),
            reject_blocklisted_torrent_hashes_while_grabbing: false,
            reject_torrent_files_with_blocked_extensions_while_grabbing: false,
        }
    }
}

impl TorznabSettings {
    /// Settings for `base_url` with upstream defaults otherwise.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            newznab: NewznabSettings::new(base_url),
            ..Self::default()
        }
    }

    /// Upstream `TorznabSettingsValidator` (no hosts require an API key).
    pub fn validate(&self) -> ValidationResult {
        let mut failures = self.newznab.validate_with_allow_list(&[]);
        failures.extend_nested("SeedCriteria", self.seed_criteria.validate());
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::is_valid;

    #[test]
    fn round_trips_flat_upstream_json() {
        let json = r#"{
            "minimumSeeders": 3,
            "seedCriteria": { "seedRatio": 1.5, "seasonPackSeedGoal": 0 },
            "rejectBlocklistedTorrentHashesWhileGrabbing": true,
            "baseUrl": "http://localhost:9696/1/",
            "apiPath": "/api",
            "apiKey": "key",
            "categories": [5000],
            "animeCategories": [5070],
            "animeStandardFormatSearch": true,
            "multiLanguages": [],
            "failDownloads": []
        }"#;
        let s: TorznabSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.minimum_seeders, 3);
        assert_eq!(s.seed_criteria.seed_ratio, Some(1.5));
        assert_eq!(s.newznab.base_url, "http://localhost:9696/1/");
        assert_eq!(s.newznab.anime_categories, vec![5070]);
        assert!(s.reject_blocklisted_torrent_hashes_while_grabbing);

        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["baseUrl"], "http://localhost:9696/1/");
        assert_eq!(v["minimumSeeders"], 3);
        assert_eq!(v["seedCriteria"]["seedRatio"], 1.5);
    }

    #[test]
    fn defaults() {
        let s: TorznabSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.minimum_seeders, 1);
        assert_eq!(s.newznab.api_path, "/api");
        assert_eq!(s.newznab.categories, vec![5030, 5040]);
    }

    #[test]
    fn seed_criteria_warnings_do_not_invalidate() {
        let mut s = TorznabSettings::new("http://localhost:9117/");
        s.seed_criteria.seed_ratio = Some(0.0);
        let failures = s.validate();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].is_warning);
        assert_eq!(failures[0].property_name, "SeedCriteria.SeedRatio");
        assert!(is_valid(&failures));
    }

    #[test]
    fn api_key_not_required() {
        let s = TorznabSettings::new("http://nzbs.org");
        assert!(is_valid(s.validate()));
    }
}
