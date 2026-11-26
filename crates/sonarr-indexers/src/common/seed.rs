//! Torrent seeding goals (upstream `SeedCriteriaSettings.cs`,
//! `SeasonPackSeedGoal.cs`, `IndexerDefaults.cs`).

use serde::{Deserialize, Serialize};

use super::json::null_as_default;
use super::validation::{ValidationFailure, ValidationResult};

/// Upstream `IndexerDefaults.MINIMUM_SEEDERS`.
pub const MINIMUM_SEEDERS: i32 = 1;

/// Upstream `SeasonPackSeedGoal` values.
pub mod season_pack_seed_goal {
    pub const USE_STANDARD_SEED_GOAL: i32 = 0;
    pub const USE_SEASON_PACK_SEED_GOAL: i32 = 1;
}

/// Seeding goals of a torrent indexer (upstream `SeedCriteriaSettings`,
/// stored as the `seedCriteria` settings object).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeedCriteriaSettings {
    pub seed_ratio: Option<f64>,
    /// Minutes.
    pub seed_time: Option<i32>,
    /// A [`season_pack_seed_goal`] value.
    #[serde(deserialize_with = "null_as_default")]
    pub season_pack_seed_goal: i32,
    pub season_pack_seed_ratio: Option<f64>,
    /// Minutes.
    pub season_pack_seed_time: Option<i32>,
}

impl SeedCriteriaSettings {
    /// Upstream `SeedCriteriaSettingsValidator()` (no tracker minimums).
    /// Property names are relative (`"SeedRatio"`); nest them with
    /// [`ValidationResult::extend_nested`]. All rules are warnings.
    pub fn validate(&self) -> ValidationResult {
        self.validate_with_minimums(0.0, 0, 0)
    }

    /// Upstream `SeedCriteriaSettingsValidator(seedRatioMinimum,
    /// seedTimeMinimum, seasonPackSeedTimeMinimum)`: also warns when the
    /// goals are under a tracker's hit-and-run minimums.
    pub fn validate_with_minimums(
        &self,
        seed_ratio_minimum: f64,
        seed_time_minimum: i32,
        season_pack_seed_time_minimum: i32,
    ) -> ValidationResult {
        const GT_ZERO: &str = "Should be greater than zero";
        let mut out = ValidationResult::new();
        if self.seed_ratio.is_some_and(|r| r <= 0.0) {
            out.push(ValidationFailure::warning("SeedRatio", GT_ZERO));
        }
        if self.seed_time.is_some_and(|t| t <= 0) {
            out.push(ValidationFailure::warning("SeedTime", GT_ZERO));
        }
        if self.season_pack_seed_ratio.is_some_and(|r| r <= 0.0) {
            out.push(ValidationFailure::warning("SeasonPackSeedRatio", GT_ZERO));
        }
        if self.season_pack_seed_time.is_some_and(|t| t <= 0) {
            out.push(ValidationFailure::warning("SeasonPackSeedTime", GT_ZERO));
        }
        if seed_ratio_minimum != 0.0 {
            let msg = format!("Under {seed_ratio_minimum} leads to H&R");
            if self
                .seed_ratio
                .is_some_and(|r| r > 0.0 && r < seed_ratio_minimum)
            {
                out.push(ValidationFailure::warning("SeedRatio", &msg));
            }
            if self
                .season_pack_seed_ratio
                .is_some_and(|r| r > 0.0 && r < seed_ratio_minimum)
            {
                out.push(ValidationFailure::warning("SeasonPackSeedRatio", msg));
            }
        }
        if seed_time_minimum != 0
            && self
                .seed_time
                .is_some_and(|t| t > 0 && t < seed_time_minimum)
        {
            out.push(ValidationFailure::warning(
                "SeedTime",
                format!("Under {seed_time_minimum} leads to H&R"),
            ));
        }
        if season_pack_seed_time_minimum != 0
            && self
                .season_pack_seed_time
                .is_some_and(|t| t > 0 && t < season_pack_seed_time_minimum)
        {
            out.push(ValidationFailure::warning(
                "SeasonPackSeedTime",
                format!("Under {season_pack_seed_time_minimum} leads to H&R"),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_only() {
        let s = SeedCriteriaSettings {
            seed_ratio: Some(0.0),
            seed_time: Some(-1),
            ..Default::default()
        };
        let r = s.validate();
        assert!(r.is_valid());
        assert_eq!(r.warnings().count(), 2);
    }

    #[test]
    fn minimums() {
        let s = SeedCriteriaSettings {
            seed_ratio: Some(0.5),
            seed_time: Some(10),
            ..Default::default()
        };
        assert_eq!(s.validate_with_minimums(1.0, 24 * 60, 5 * 24 * 60).len(), 2);
        assert!(s.validate().is_empty());
    }

    #[test]
    fn deserializes_upstream_json() {
        let s: SeedCriteriaSettings =
            serde_json::from_str(r#"{"seedRatio":1.5,"seedTime":null,"seasonPackSeedGoal":null}"#)
                .unwrap();
        assert_eq!(s.seed_ratio, Some(1.5));
        assert_eq!(s.season_pack_seed_goal, 0);
    }
}
