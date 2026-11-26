//! Torznab settings (upstream `TorznabSettings.cs` and
//! `SeedCriteriaSettings.cs`).

use serde::{Deserialize, Serialize};

use crate::newznab::{NewznabSettings, ValidationFailure};

/// Upstream `IndexerDefaults.MINIMUM_SEEDERS`.
pub const DEFAULT_MINIMUM_SEEDERS: i32 = 1;

/// Seeding goals (upstream `SeedCriteriaSettings`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeedCriteriaSettings {
    pub seed_ratio: Option<f64>,
    /// Minutes.
    pub seed_time: Option<i32>,
    /// Upstream `SeasonPackSeedGoal` (0 = use the episode goals, 1 = use the
    /// season pack goals).
    pub season_pack_seed_goal: i32,
    pub season_pack_seed_ratio: Option<f64>,
    /// Minutes.
    pub season_pack_seed_time: Option<i32>,
}

impl SeedCriteriaSettings {
    /// Upstream `SeedCriteriaSettingsValidator` with no tracker minimums:
    /// warnings for non-positive values.
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = Vec::new();
        let message = "Should be greater than zero";
        if self.seed_ratio.is_some_and(|r| r <= 0.0) {
            failures.push(ValidationFailure::warning(
                "SeedCriteria.SeedRatio",
                message,
            ));
        }
        if self.seed_time.is_some_and(|t| t <= 0) {
            failures.push(ValidationFailure::warning("SeedCriteria.SeedTime", message));
        }
        if self.season_pack_seed_ratio.is_some_and(|r| r <= 0.0) {
            failures.push(ValidationFailure::warning(
                "SeedCriteria.SeasonPackSeedRatio",
                message,
            ));
        }
        if self.season_pack_seed_time.is_some_and(|t| t <= 0) {
            failures.push(ValidationFailure::warning(
                "SeedCriteria.SeasonPackSeedTime",
                message,
            ));
        }
        failures
    }
}

/// Settings of a Torznab indexer: the Newznab settings plus torrent options,
/// serialised flat like upstream's JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorznabSettings {
    #[serde(flatten)]
    pub newznab: NewznabSettings,
    pub minimum_seeders: i32,
    pub seed_criteria: SeedCriteriaSettings,
    pub reject_blocklisted_torrent_hashes_while_grabbing: bool,
    pub reject_torrent_files_with_blocked_extensions_while_grabbing: bool,
}

impl Default for TorznabSettings {
    fn default() -> Self {
        Self {
            newznab: NewznabSettings::default(),
            minimum_seeders: DEFAULT_MINIMUM_SEEDERS,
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
    pub fn validate(&self) -> Vec<ValidationFailure> {
        let mut failures = self.newznab.validate_with_allow_list(&[]);
        failures.extend(self.seed_criteria.validate());
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newznab::is_valid;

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
        assert!(is_valid(&failures));
    }

    #[test]
    fn api_key_not_required() {
        let s = TorznabSettings::new("http://nzbs.org");
        assert!(is_valid(&s.validate()));
    }
}
