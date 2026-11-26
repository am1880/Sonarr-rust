//! Ports of `UpgradeSpecificationFixture` and
//! `UpgradeAllowedSpecificationFixture` (both test `UpgradableSpecification`).

use sonarr_core::decision::{
    ProperDownloadTypes, UpgradableSpecification, UpgradeableRejectReason,
};
use sonarr_core::models::{ProfileFormatItem, Quality, QualityModel, QualityProfile, Revision};

use crate::common::{custom_format, default_qualities};

fn qm(quality: Quality, version: i32) -> QualityModel {
    QualityModel::new(quality, Revision::new(version, 0, false))
}

mod upgrade_specification {
    use super::*;

    #[test]
    fn is_upgrade_test() {
        let cases = [
            (
                Quality::SDTV,
                1,
                Quality::SDTV,
                2,
                UpgradeableRejectReason::None,
            ),
            (
                Quality::WEBDL_720P,
                1,
                Quality::WEBDL_720P,
                2,
                UpgradeableRejectReason::None,
            ),
            (
                Quality::SDTV,
                1,
                Quality::SDTV,
                1,
                UpgradeableRejectReason::CustomFormatScore,
            ),
            (
                Quality::WEBDL_720P,
                1,
                Quality::HDTV_720P,
                2,
                UpgradeableRejectReason::BetterQuality,
            ),
            (
                Quality::WEBDL_720P,
                1,
                Quality::HDTV_720P,
                2,
                UpgradeableRejectReason::BetterQuality,
            ),
            (
                Quality::WEBDL_720P,
                1,
                Quality::WEBDL_720P,
                1,
                UpgradeableRejectReason::CustomFormatScore,
            ),
            (
                Quality::WEBDL_1080P,
                1,
                Quality::WEBDL_1080P,
                1,
                UpgradeableRejectReason::CustomFormatScore,
            ),
        ];
        let spec = UpgradableSpecification::new(ProperDownloadTypes::PreferAndUpgrade);
        let profile = QualityProfile {
            upgrade_allowed: true,
            items: default_qualities(&[]),
            ..Default::default()
        };

        for (current, current_version, new, new_version, expected) in cases {
            assert_eq!(
                spec.is_upgradable(
                    &profile,
                    &qm(current, current_version),
                    &[],
                    &qm(new, new_version),
                    &[]
                ),
                expected,
                "{current} v{current_version} -> {new} v{new_version}"
            );
        }
    }

    #[test]
    fn should_return_true_if_proper_and_download_propers_is_do_not_download() {
        let spec = UpgradableSpecification::new(ProperDownloadTypes::DoNotUpgrade);
        let profile = QualityProfile {
            items: default_qualities(&[]),
            ..Default::default()
        };
        assert_eq!(
            spec.is_upgradable(
                &profile,
                &qm(Quality::DVD, 1),
                &[],
                &qm(Quality::DVD, 2),
                &[]
            ),
            UpgradeableRejectReason::None
        );
    }

    #[test]
    fn should_return_false_if_proper_and_auto_download_propers_is_do_not_prefer() {
        let spec = UpgradableSpecification::new(ProperDownloadTypes::DoNotPrefer);
        let profile = QualityProfile {
            items: default_qualities(&[]),
            ..Default::default()
        };
        assert_eq!(
            spec.is_upgradable(
                &profile,
                &qm(Quality::DVD, 1),
                &[],
                &qm(Quality::DVD, 2),
                &[]
            ),
            UpgradeableRejectReason::UpgradesNotAllowed
        );
    }

    #[test]
    fn should_return_false_if_release_and_existing_file_are_the_same() {
        let spec = UpgradableSpecification::default();
        let profile = QualityProfile {
            items: default_qualities(&[]),
            ..Default::default()
        };
        assert_eq!(
            spec.is_upgradable(
                &profile,
                &qm(Quality::HDTV_720P, 1),
                &[],
                &qm(Quality::HDTV_720P, 1),
                &[]
            ),
            UpgradeableRejectReason::UpgradesNotAllowed
        );
    }

    #[test]
    fn should_return_true_if_release_has_higher_quality_and_cutoff_is_not_already_met() {
        let spec = UpgradableSpecification::default();
        let profile = QualityProfile {
            items: default_qualities(&[]),
            upgrade_allowed: true,
            cutoff: Quality::HDTV_1080P.id,
            ..Default::default()
        };
        assert_eq!(
            spec.is_upgradable(
                &profile,
                &qm(Quality::HDTV_720P, 1),
                &[],
                &qm(Quality::HDTV_1080P, 1),
                &[]
            ),
            UpgradeableRejectReason::None
        );
    }

    #[test]
    fn should_return_false_if_release_has_higher_quality_and_cutoff_is_already_met() {
        let spec = UpgradableSpecification::default();
        let profile = QualityProfile {
            items: default_qualities(&[]),
            upgrade_allowed: true,
            cutoff: Quality::HDTV_720P.id,
            ..Default::default()
        };
        assert_eq!(
            spec.is_upgradable(
                &profile,
                &qm(Quality::HDTV_720P, 1),
                &[],
                &qm(Quality::HDTV_1080P, 1),
                &[]
            ),
            UpgradeableRejectReason::QualityCutoff
        );
    }

    fn min_score_profile(min_upgrade_format_score: i32) -> QualityProfile {
        QualityProfile {
            items: default_qualities(&[]),
            upgrade_allowed: true,
            min_upgrade_format_score,
            cutoff_format_score: 100,
            format_items: vec![
                ProfileFormatItem {
                    format: 1.into(),
                    score: 10,
                },
                ProfileFormatItem {
                    format: 2.into(),
                    score: 20,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn should_return_false_if_minimum_custom_score_is_not_met() {
        let spec = UpgradableSpecification::default();
        assert_eq!(
            spec.is_upgradable(
                &min_score_profile(11),
                &QualityModel::from(Quality::DVD),
                &[custom_format(1, "One")],
                &QualityModel::from(Quality::DVD),
                &[custom_format(2, "Two")]
            ),
            UpgradeableRejectReason::MinCustomFormatScore
        );
    }

    #[test]
    fn should_return_true_if_minimum_custom_score_is_met() {
        let spec = UpgradableSpecification::default();
        assert_eq!(
            spec.is_upgradable(
                &min_score_profile(10),
                &QualityModel::from(Quality::DVD),
                &[custom_format(1, "One")],
                &QualityModel::from(Quality::DVD),
                &[custom_format(2, "Two")]
            ),
            UpgradeableRejectReason::None
        );
    }
}

mod upgrade_allowed {
    use super::*;
    use sonarr_core::models::CustomFormat;

    fn profile(upgrade_allowed: bool) -> QualityProfile {
        QualityProfile {
            cutoff: Quality::BLURAY_1080P.id,
            items: default_qualities(&[]),
            upgrade_allowed,
            cutoff_format_score: 100,
            format_items: vec![
                ProfileFormatItem {
                    format: 1.into(),
                    score: 50,
                },
                ProfileFormatItem {
                    format: 2.into(),
                    score: 100,
                },
            ],
            ..Default::default()
        }
    }

    fn one() -> CustomFormat {
        custom_format(1, "One")
    }

    fn two() -> CustomFormat {
        custom_format(2, "Two")
    }

    fn allowed(
        upgrade_allowed: bool,
        current: QualityModel,
        current_formats: &[CustomFormat],
        new: QualityModel,
        new_formats: &[CustomFormat],
    ) -> bool {
        UpgradableSpecification::default().is_upgrade_allowed(
            &profile(upgrade_allowed),
            &current,
            current_formats,
            &new,
            new_formats,
        )
    }

    fn q(quality: Quality) -> QualityModel {
        QualityModel::from(quality)
    }

    #[test]
    fn should_return_false_when_quality_is_better_custom_formats_are_the_same_and_upgrading_is_not_allowed(
    ) {
        assert!(!allowed(
            false,
            q(Quality::DVD),
            &[],
            q(Quality::BLURAY_1080P),
            &[]
        ));
    }

    #[test]
    fn should_return_false_when_quality_is_same_and_custom_format_is_upgrade_and_upgrading_is_not_allowed(
    ) {
        assert!(!allowed(
            false,
            q(Quality::DVD),
            &[one()],
            q(Quality::DVD),
            &[two()]
        ));
    }

    #[test]
    fn should_return_true_for_custom_format_upgrade_when_upgrading_is_allowed() {
        assert!(allowed(
            true,
            q(Quality::DVD),
            &[one()],
            q(Quality::DVD),
            &[two()]
        ));
    }

    #[test]
    fn should_return_true_for_same_custom_format_score_when_upgrading_is_not_allowed() {
        assert!(allowed(
            false,
            q(Quality::DVD),
            &[one()],
            q(Quality::DVD),
            &[one()]
        ));
    }

    #[test]
    fn should_return_true_for_lower_custom_format_score_when_upgrading_is_allowed() {
        assert!(allowed(
            true,
            q(Quality::DVD),
            &[two()],
            q(Quality::DVD),
            &[one()]
        ));
    }

    #[test]
    fn should_return_true_for_lower_language_when_upgrading_is_not_allowed() {
        assert!(allowed(
            false,
            q(Quality::DVD),
            &[two()],
            q(Quality::DVD),
            &[one()]
        ));
    }

    #[test]
    fn should_return_true_for_quality_upgrade_when_upgrading_is_allowed() {
        assert!(allowed(
            true,
            q(Quality::DVD),
            &[],
            q(Quality::BLURAY_1080P),
            &[]
        ));
    }

    #[test]
    fn should_return_true_for_same_quality_when_upgrading_is_allowed() {
        assert!(allowed(true, q(Quality::DVD), &[], q(Quality::DVD), &[]));
    }

    #[test]
    fn should_return_true_for_same_quality_when_upgrading_is_not_allowed() {
        assert!(allowed(false, q(Quality::DVD), &[], q(Quality::DVD), &[]));
    }

    #[test]
    fn should_return_true_for_lower_quality_when_upgrading_is_allowed() {
        assert!(allowed(true, q(Quality::DVD), &[], q(Quality::SDTV), &[]));
    }

    #[test]
    fn should_return_true_for_lower_quality_when_upgrading_is_not_allowed() {
        assert!(allowed(false, q(Quality::DVD), &[], q(Quality::SDTV), &[]));
    }

    #[test]
    fn should_return_true_when_quality_is_revision_upgrade_for_same_quality() {
        assert!(allowed(
            false,
            qm(Quality::DVD, 1),
            &[one()],
            qm(Quality::DVD, 2),
            &[one()]
        ));
    }
}
