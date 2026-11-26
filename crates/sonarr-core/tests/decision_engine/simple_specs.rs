//! Ports of the small fixtures: `AirDateSpecificationFixture`,
//! `BlockedIndexerSpecificationFixture`,
//! `CustomFormatAllowedByProfileSpecificationFixture`,
//! `FreeSpaceSpecificationFixture`, `FullSeasonSpecificationFixture`,
//! `MaximumSizeSpecificationFixture`, `MinimumAgeSpecificationFixture`,
//! `MultiSeasonSpecificationFixture`, `ProtocolSpecificationFixture`,
//! `QualityAllowedByProfileSpecificationFixture`,
//! `RawDiskSpecificationFixture`, `ReleaseRestrictionsSpecificationFixture`,
//! `RetentionSpecificationFixture`.

use chrono::Duration;
use sonarr_core::decision::specifications::*;
use sonarr_core::decision::{
    DownloadRejectionReason, DownloadSpecification, RejectionType, ReleaseDecisionInformation,
    SearchCriteria,
};
use sonarr_core::ids::{EpisodeId, IndexerId};
use sonarr_core::models::{
    DelayProfile, DownloadProtocol, Episode, ParsedEpisodeInfo, Quality, QualityModel,
    QualityProfile, ReleaseInfo, ReleaseProfile, RemoteEpisode, Revision, Series,
};

use crate::common::{
    arc, custom_format, default_qualities, mb, now, sample_format_items, Harness, MockDisk,
    MockIndexers,
};
use sonarr_core::decision::ports::IndexerStatus;

fn episodes(count: i32) -> Vec<Episode> {
    (1..=count)
        .map(|i| Episode {
            id: EpisodeId::new(i),
            episode_number: i,
            season_number: i,
            ..Default::default()
        })
        .collect()
}

// ---- AirDateSpecificationFixture ----

mod air_date {
    use super::*;

    fn remote() -> RemoteEpisode {
        let mut eps = episodes(1);
        eps[0].air_date_utc = Some(now());
        RemoteEpisode {
            series: Some(Series::default()),
            episodes: eps,
            release: ReleaseInfo {
                publish_date: now() - Duration::days(1),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn profile(restriction: bool, grace: i32) -> ReleaseProfile {
        ReleaseProfile {
            air_date_restriction: restriction,
            air_date_grace_period: grace,
            ..Default::default()
        }
    }

    fn harness(profiles: Vec<ReleaseProfile>) -> Harness {
        let mut h = Harness::new();
        h.settings.release_profiles = profiles;
        h
    }

    async fn check(remote: &RemoteEpisode, profiles: Vec<ReleaseProfile>) -> bool {
        harness(profiles)
            .accepted(&AirDateSpecification, remote)
            .await
    }

    #[tokio::test]
    async fn should_be_true_if_profile_does_not_enforce_air_date_restriction() {
        assert!(check(&remote(), vec![profile(false, 0)]).await);
    }

    #[tokio::test]
    async fn should_be_true_if_release_date_is_after_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() + Duration::days(1);
        assert!(check(&r, vec![profile(true, 0)]).await);
    }

    #[tokio::test]
    async fn should_be_true_if_release_date_with_grace_period_is_after_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() + Duration::days(1);
        assert!(check(&r, vec![profile(true, -2)]).await);
    }

    #[tokio::test]
    async fn should_be_true_if_release_date_is_the_same_as_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now();
        assert!(check(&r, vec![profile(true, 0)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_air_date_is_null() {
        let mut r = remote();
        r.episodes[0].air_date_utc = None;
        assert!(!check(&r, vec![profile(true, -2)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_release_date_is_before_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() - Duration::days(1);
        assert!(!check(&r, vec![profile(true, 0)]).await);
    }

    #[tokio::test]
    async fn should_be_true_if_release_date_is_within_grace_period() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() - Duration::hours(1);
        assert!(check(&r, vec![profile(true, -2)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_release_date_with_grace_period_is_before_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() - Duration::hours(3);
        assert!(!check(&r, vec![profile(true, -2)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_release_date_is_after_air_date_and_grace_period_is_positive() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() + Duration::hours(1);
        assert!(!check(&r, vec![profile(true, 2)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_release_date_with_highest_grace_period_is_before_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() - Duration::days(1);
        assert!(!check(&r, vec![profile(true, 0), profile(true, -5)]).await);
    }

    #[tokio::test]
    async fn should_be_false_if_one_release_profile_does_not_allow_grabbing_before_air_date() {
        let mut r = remote();
        r.episodes[0].air_date_utc = Some(now());
        r.release.publish_date = now() - Duration::days(1);
        assert!(!check(&r, vec![profile(true, 0), profile(false, 0)]).await);
    }
}

// ---- BlockedIndexerSpecificationFixture ----

mod blocked_indexer {
    use super::*;

    fn remote() -> RemoteEpisode {
        RemoteEpisode {
            release: ReleaseInfo {
                indexer_id: IndexerId::new(1),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_return_true_if_no_blocked_indexer() {
        let mut h = Harness::new();
        h.ports.indexers = arc(MockIndexers::default());
        assert!(h.accepted(&BlockedIndexerSpecification, &remote()).await);
    }

    #[tokio::test]
    async fn should_return_false_if_blocked_indexer() {
        let mut h = Harness::new();
        let mut indexers = MockIndexers::default();
        indexers.blocked.insert(
            IndexerId::new(1),
            IndexerStatus {
                indexer_id: IndexerId::new(1),
                disabled_till: Some(now()),
            },
        );
        h.ports.indexers = arc(indexers);
        assert!(!h.accepted(&BlockedIndexerSpecification, &remote()).await);
        assert_eq!(
            BlockedIndexerSpecification.rejection_type(),
            RejectionType::Temporary
        );
    }
}

// ---- CustomFormatAllowedByProfileSpecificationFixture ----

mod custom_format_allowed {
    use super::*;
    use sonarr_core::models::CustomFormat;

    fn fixture() -> (Harness, RemoteEpisode, CustomFormat, CustomFormat) {
        let format1 = custom_format(1, "Awesome Format");
        let format2 = custom_format(2, "Cool Format");
        let mut h = Harness::new();
        h.profile = QualityProfile {
            cutoff: Quality::BLURAY_1080P.id,
            min_format_score: 1,
            ..Default::default()
        };
        let remote = RemoteEpisode {
            series: Some(Series::default()),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::new(Quality::DVD, Revision::new(2, 0, false)),
                ..Default::default()
            },
            ..Default::default()
        };
        (h, remote, format1, format2)
    }

    async fn check(formats: Vec<CustomFormat>, allowed: &[&str], min_score: Option<i32>) -> bool {
        let (mut h, mut remote, f1, f2) = fixture();
        let all = [f1, f2];
        remote.custom_formats = formats
            .iter()
            .map(|f| {
                all.iter()
                    .find(|a| a.name == f.name)
                    .cloned()
                    .unwrap_or_else(|| f.clone())
            })
            .collect();
        h.profile.format_items = sample_format_items(&all, allowed);
        if let Some(min) = min_score {
            h.profile.min_format_score = min;
        }
        let ids: Vec<_> = remote.custom_formats.iter().map(|f| f.id).collect();
        remote.custom_format_score = h.profile.calculate_custom_format_score(&ids);
        h.accepted(&CustomFormatAllowedByProfileSpecification, &remote)
            .await
    }

    #[tokio::test]
    async fn should_allow_if_format_score_greater_than_min() {
        assert!(
            check(
                vec![custom_format(1, "Awesome Format")],
                &["Awesome Format"],
                None
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_deny_if_format_score_not_greater_than_min() {
        assert!(
            !check(
                vec![custom_format(2, "Cool Format")],
                &["Awesome Format"],
                None
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_deny_if_format_score_not_greater_than_min_2() {
        assert!(
            !check(
                vec![
                    custom_format(2, "Cool Format"),
                    custom_format(1, "Awesome Format")
                ],
                &["Awesome Format"],
                None
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_allow_if_all_format_is_defined_in_profile() {
        assert!(
            check(
                vec![
                    custom_format(2, "Cool Format"),
                    custom_format(1, "Awesome Format")
                ],
                &["Awesome Format", "Cool Format"],
                None
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_deny_if_no_format_was_parsed_and_min_score_positive() {
        assert!(!check(vec![], &["Awesome Format", "Cool Format"], None).await);
    }

    #[tokio::test]
    async fn should_allow_if_no_format_was_parsed_min_score_is_zero() {
        assert!(check(vec![], &["Awesome Format", "Cool Format"], Some(0)).await);
    }
}

// ---- FreeSpaceSpecificationFixture ----

mod free_space {
    use super::*;

    async fn check(minimum_free: i32, available: Option<i64>, size: i64, skip: bool) -> bool {
        let mut h = Harness::new();
        h.settings.config.minimum_free_space_when_importing = minimum_free;
        h.settings.config.skip_free_space_check_when_grabbing = skip;
        h.ports.disk = arc(MockDisk {
            available_space: available,
            ..Default::default()
        });
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                size,
                ..Default::default()
            },
            series: Some(Series {
                path: "/C/Test/TV/Series".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        h.accepted(&FreeSpaceSpecification, &remote).await
    }

    #[tokio::test]
    async fn should_return_true_when_available_space_is_more_than_size() {
        assert!(check(0, Some(mb(200)), mb(100), false).await);
    }

    #[tokio::test]
    async fn should_return_true_when_available_space_minus_size_is_more_than_minimum_free_space() {
        assert!(check(50, Some(mb(200)), mb(100), false).await);
    }

    #[tokio::test]
    async fn should_return_false_available_space_is_less_than_size() {
        assert!(!check(0, Some(mb(200)), mb(1000), false).await);
    }

    #[tokio::test]
    async fn should_return_false_when_available_space_minus_size_is_less_than_minimum_free_space() {
        assert!(!check(150, Some(mb(200)), mb(100), false).await);
    }

    #[tokio::test]
    async fn should_return_true_if_skip_free_space_check_is_true() {
        assert!(check(150, Some(mb(200)), mb(100), true).await);
    }

    #[tokio::test]
    async fn should_return_true_if_root_folder_is_not_available() {
        assert!(check(150, None, mb(100), false).await);
    }
}

// ---- FullSeasonSpecificationFixture ----

mod full_season {
    use super::*;

    fn remote() -> RemoteEpisode {
        let show = Series {
            id: 1234.into(),
            ..Default::default()
        };
        let mut eps = episodes(3);
        for e in &mut eps {
            e.air_date_utc = Some(now() - Duration::days(8));
            e.series_id = show.id;
        }
        RemoteEpisode {
            parsed_episode_info: ParsedEpisodeInfo {
                full_season: true,
                ..Default::default()
            },
            episodes: eps,
            series: Some(show),
            release: ReleaseInfo {
                title: "Series.Title.S01.720p.BluRay.X264-RlsGrp".to_string(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    async fn check(remote: &RemoteEpisode, profiles: Vec<ReleaseProfile>) -> bool {
        let mut h = Harness::new();
        h.settings.release_profiles = profiles;
        h.accepted(&FullSeasonSpecification, remote).await
    }

    fn allowing(allow: bool) -> ReleaseProfile {
        ReleaseProfile {
            allow_season_pack_without_all_episodes_aired: allow,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_return_true_if_is_not_a_full_season() {
        let mut r = remote();
        r.parsed_episode_info.full_season = false;
        r.episodes[2].air_date_utc = Some(now() + Duration::days(2));
        assert!(check(&r, vec![]).await);
    }

    #[tokio::test]
    async fn should_return_true_if_all_episodes_have_aired() {
        assert!(check(&remote(), vec![]).await);
    }

    #[tokio::test]
    async fn should_return_true_if_all_episodes_will_have_aired_in_the_next_24_hours() {
        let mut r = remote();
        r.episodes[2].air_date_utc = Some(now() + Duration::hours(23));
        assert!(check(&r, vec![]).await);
    }

    #[tokio::test]
    async fn should_return_false_if_one_episode_has_not_aired() {
        let mut r = remote();
        r.episodes[2].air_date_utc = Some(now() + Duration::days(2));
        assert!(!check(&r, vec![]).await);
    }

    #[tokio::test]
    async fn should_return_false_if_an_episode_does_not_have_an_air_date() {
        let mut r = remote();
        r.episodes[2].air_date_utc = None;
        assert!(!check(&r, vec![]).await);
    }

    #[tokio::test]
    async fn should_return_true_if_one_episode_has_not_aired_and_release_profile_allows_it() {
        let mut r = remote();
        r.episodes[2].air_date_utc = Some(now() + Duration::days(2));
        assert!(check(&r, vec![allowing(true)]).await);
    }

    #[tokio::test]
    async fn should_return_false_if_one_release_profile_does_not_allow_it() {
        let mut r = remote();
        r.episodes[2].air_date_utc = Some(now() + Duration::days(2));
        assert!(!check(&r, vec![allowing(true), allowing(false)]).await);
    }
}

// ---- MaximumSizeSpecificationFixture ----

mod maximum_size {
    use super::*;

    async fn check(maximum: i32, size_mb: i64) -> bool {
        let mut h = Harness::new();
        h.settings.config.maximum_size = maximum;
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                size: mb(size_mb),
                ..Default::default()
            },
            ..Default::default()
        };
        h.accepted(&MaximumSizeSpecification, &remote).await
    }

    #[tokio::test]
    async fn should_return_true_when_maximum_size_is_set_to_zero() {
        assert!(check(0, 1000).await);
    }

    #[tokio::test]
    async fn should_return_true_when_size_is_smaller_than_maximum_size() {
        assert!(check(2000, 1999).await);
    }

    #[tokio::test]
    async fn should_return_true_when_size_is_equals_to_maximum_size() {
        assert!(check(2000, 2000).await);
    }

    #[tokio::test]
    async fn should_return_false_when_size_is_bigger_than_maximum_size() {
        assert!(!check(2000, 2001).await);
    }

    #[tokio::test]
    async fn should_return_true_when_size_is_zero() {
        assert!(check(2000, 0).await);
    }
}

// ---- MinimumAgeSpecificationFixture ----

mod minimum_age {
    use super::*;

    async fn check(minimum: i32, age_minutes: i64) -> bool {
        let mut h = Harness::new();
        h.settings.config.minimum_age = minimum;
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                download_protocol: DownloadProtocol::Usenet,
                publish_date: now() - Duration::minutes(age_minutes),
                ..Default::default()
            },
            ..Default::default()
        };
        h.accepted(&MinimumAgeSpecification, &remote).await
    }

    #[tokio::test]
    async fn should_return_true_when_minimum_age_is_set_to_zero() {
        assert!(check(0, 100).await);
    }

    #[tokio::test]
    async fn should_return_true_when_age_is_greater_than_minimum_age() {
        assert!(check(30, 100).await);
    }

    #[tokio::test]
    async fn should_return_false_when_age_is_less_than_minimum_age() {
        assert!(!check(30, 10).await);
    }
}

// ---- MultiSeasonSpecificationFixture ----

mod multi_season {
    use super::*;

    fn remote() -> RemoteEpisode {
        let series = Series {
            id: 1234.into(),
            ..Default::default()
        };
        let mut eps = episodes(3);
        eps.iter_mut().for_each(|e| e.series_id = series.id);
        RemoteEpisode {
            parsed_episode_info: ParsedEpisodeInfo {
                full_season: true,
                season_numbers: vec![1, 2, 3, 4, 5],
                ..Default::default()
            },
            episodes: eps,
            series: Some(series),
            release: ReleaseInfo {
                title: "Series.Title.S01-05.720p.BluRay.X264-RlsGrp".to_string(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_return_true_if_is_not_a_multi_season_release() {
        let mut r = remote();
        r.parsed_episode_info.season_numbers = vec![1];
        r.episodes[2].air_date_utc = Some(now() + Duration::days(2));
        assert!(Harness::new().accepted(&MultiSeasonSpecification, &r).await);
    }

    #[tokio::test]
    async fn should_return_false_if_is_a_multi_season_release() {
        let decision = Harness::new()
            .run(
                &MultiSeasonSpecification,
                &remote(),
                &ReleaseDecisionInformation::default(),
            )
            .await;
        assert!(!decision.accepted());
        assert_eq!(decision.reason(), DownloadRejectionReason::MultiSeason);
    }

    #[tokio::test]
    async fn should_return_false_if_is_a_multi_season_release_in_interactive_search() {
        let mut criteria = SearchCriteria::season(3);
        criteria.interactive_search = true;
        let info = ReleaseDecisionInformation::search(criteria);
        assert!(
            !Harness::new()
                .accepted_with(&MultiSeasonSpecification, &remote(), &info)
                .await
        );
    }
}

// ---- ProtocolSpecificationFixture ----

mod protocol {
    use super::*;

    async fn check(protocol: DownloadProtocol, usenet: bool, torrent: bool) -> bool {
        let mut h = Harness::new();
        h.settings.delay_profiles = vec![DelayProfile {
            enable_usenet: usenet,
            enable_torrent: torrent,
            ..Default::default()
        }];
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                download_protocol: protocol,
                ..Default::default()
            },
            series: Some(Series::default()),
            ..Default::default()
        };
        h.accepted(&ProtocolSpecification, &remote).await
    }

    #[tokio::test]
    async fn should_be_true_if_usenet_and_usenet_is_enabled() {
        assert!(check(DownloadProtocol::Usenet, true, false).await);
    }

    #[tokio::test]
    async fn should_be_true_if_torrent_and_torrent_is_enabled() {
        assert!(check(DownloadProtocol::Torrent, false, true).await);
    }

    #[tokio::test]
    async fn should_be_false_if_usenet_and_usenet_is_disabled() {
        assert!(!check(DownloadProtocol::Usenet, false, false).await);
    }

    #[tokio::test]
    async fn should_be_false_if_torrent_and_torrent_is_disabled() {
        assert!(!check(DownloadProtocol::Torrent, false, false).await);
    }
}

// ---- QualityAllowedByProfileSpecificationFixture ----

mod quality_allowed {
    use super::*;

    async fn check(quality: Quality) -> bool {
        let mut h = Harness::new();
        h.profile = QualityProfile {
            cutoff: Quality::BLURAY_1080P.id,
            items: default_qualities(&[Quality::DVD, Quality::HDTV_720P, Quality::BLURAY_1080P]),
            ..Default::default()
        };
        let remote = RemoteEpisode {
            series: Some(Series::default()),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::new(quality, Revision::new(2, 0, false)),
                ..Default::default()
            },
            ..Default::default()
        };
        h.accepted(&QualityAllowedByProfileSpecification, &remote)
            .await
    }

    #[tokio::test]
    async fn should_allow_if_quality_is_defined_in_profile() {
        for q in [Quality::DVD, Quality::HDTV_720P, Quality::BLURAY_1080P] {
            assert!(check(q).await, "{q}");
        }
    }

    #[tokio::test]
    async fn should_not_allow_if_quality_is_not_defined_in_profile() {
        for q in [Quality::SDTV, Quality::WEBDL_720P, Quality::BLURAY_720P] {
            assert!(!check(q).await, "{q}");
        }
    }
}

// ---- RawDiskSpecificationFixture ----

mod raw_disk {
    use super::*;

    async fn check(title: &str, container: Option<&str>) -> bool {
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                title: title.to_string(),
                download_protocol: DownloadProtocol::Torrent,
                container: container.map(str::to_string),
                ..Default::default()
            },
            ..Default::default()
        };
        Harness::new()
            .accepted(&RawDiskSpecification, &remote)
            .await
    }

    const TITLE: &str = "Series.title.s01e01";

    #[tokio::test]
    async fn should_return_true_if_no_container_specified_and_does_not_match_disc_release_pattern()
    {
        assert!(check(TITLE, None).await);
    }

    #[tokio::test]
    async fn should_return_true_if_mkv() {
        assert!(check(TITLE, Some("MKV")).await);
    }

    #[tokio::test]
    async fn should_return_false_if_vob() {
        assert!(!check(TITLE, Some("VOB")).await);
    }

    #[tokio::test]
    async fn should_return_false_if_iso() {
        assert!(!check(TITLE, Some("ISO")).await);
    }

    #[tokio::test]
    async fn should_return_false_if_m2ts() {
        assert!(!check(TITLE, Some("M2TS")).await);
    }

    #[tokio::test]
    async fn should_compare_case_insensitive() {
        assert!(!check(TITLE, Some("vob")).await);
    }

    #[tokio::test]
    async fn should_return_false_if_matches_disc_format() {
        for title in [
            "Series Title S02 Disc 1 1080i Blu-ray DTS-HD MA 2.0 AVC-TrollHD",
            "Series Title S03 Disc 1 1080p Blu-ray LPCM 2.0 AVC-TrollHD",
            "SERIES TITLE S02 1080P FULL BLURAY AVC DTS-HD MA 5 1",
            "Series.Title.S06.2016.DISC.3.BluRay.1080p.AVC.Atmos.TrueHD7.1-MTeam",
            "Series Title S05 Disc 1 BluRay 1080p AVC Atmos TrueHD 7 1-MTeam",
            "Series Title S05 Disc 1 BluRay 1080p AVC Atmos TrueHD 7 1-MTeam",
            "Someone.the.Entertainer.Presents.S01.NTSC.3xDVD9.MPEG-2.DD2.0",
            "Series.Title.S00.The.Christmas.Special.2011.PAL.DVD5.DD2.0",
            "Series.of.Desire.2000.S1_D01.NTSC.DVD5",
        ] {
            assert!(!check(title, None).await, "{title}");
        }
    }

    #[tokio::test]
    async fn should_return_true_if_dvdrip() {
        for title in [
            "Series Title EP50 USLT NTSC DVDRemux DD2.0",
            "Series.Title.S01.NTSC.DVDRip.DD2.0.x264-PLAiD",
        ] {
            assert!(check(title, None).await, "{title}");
        }
    }
}

// ---- ReleaseRestrictionsSpecificationFixture ----

mod release_restrictions {
    use super::*;

    const TITLE: &str = "Dexter.S08E01.EDITED.WEBRip.x264-KYR";

    fn remote(title: &str) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(Series::default()),
            release: ReleaseInfo {
                title: title.to_string(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| s.to_string()).collect()
    }

    async fn check(title: &str, profiles: Vec<ReleaseProfile>) -> bool {
        let mut h = Harness::new();
        h.settings.release_profiles = profiles;
        h.accepted(&ReleaseRestrictionsSpecification, &remote(title))
            .await
    }

    async fn given(required: &[&str], ignored: &[&str]) -> bool {
        check(
            TITLE,
            vec![ReleaseProfile {
                required: strings(required),
                ignored: strings(ignored),
                ..Default::default()
            }],
        )
        .await
    }

    #[tokio::test]
    async fn should_be_true_when_restrictions_are_empty() {
        assert!(check(TITLE, vec![]).await);
    }

    #[tokio::test]
    async fn should_be_true_when_title_contains_one_required_term() {
        assert!(given(&["WEBRip"], &[]).await);
    }

    #[tokio::test]
    async fn should_be_false_when_title_does_not_contain_any_required_terms() {
        assert!(!given(&["doesnt", "exist"], &[]).await);
    }

    #[tokio::test]
    async fn should_be_true_when_title_does_not_contain_any_ignored_terms() {
        assert!(given(&[], &["ignored"]).await);
    }

    #[tokio::test]
    async fn should_be_false_when_title_contains_one_anded_ignored_terms() {
        assert!(!given(&[], &["edited"]).await);
    }

    #[tokio::test]
    async fn should_ignore_case_when_matching_required() {
        for required in ["EdiTED", "webrip", "X264", "X264,NOTTHERE"] {
            let terms: Vec<&str> = required.split(',').collect();
            assert!(given(&terms, &[]).await, "{required}");
        }
    }

    #[tokio::test]
    async fn should_ignore_case_when_matching_ignored() {
        for ignored in ["EdiTED", "webrip", "X264", "X264,NOTTHERE"] {
            let terms: Vec<&str> = ignored.split(',').collect();
            assert!(!given(&[], &terms).await, "{ignored}");
        }
    }

    #[tokio::test]
    async fn should_be_false_when_release_contains_one_restricted_word_and_one_required_word() {
        let title = "[ www.Speed.cd ] -Whose.Line.is.it.Anyway.US.S10E24.720p.HDTV.x264-BAJSKORV";
        assert!(
            !check(
                title,
                vec![ReleaseProfile {
                    required: strings(&["x264"]),
                    ignored: strings(&["www.Speed.cd"]),
                    ..Default::default()
                }]
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_match_perl_regex() {
        // Upstream's "/WEB\b/" is a C# string: "\b" is a backspace character.
        for (pattern, expected) in [
            ("/WEB/", true),
            ("/WEB\u{8}/", false),
            ("/WEb/", false),
            (r"/\.WEB/", true),
        ] {
            let terms: Vec<&str> = pattern.split(',').collect();
            assert_eq!(given(&terms, &[]).await, expected, "{pattern:?}");
        }
    }
}

// ---- RetentionSpecificationFixture ----

mod retention {
    use super::*;

    async fn check(retention: i32, age_days: i64, protocol: DownloadProtocol) -> bool {
        let mut h = Harness::new();
        h.settings.config.retention = retention;
        let remote = RemoteEpisode {
            release: ReleaseInfo {
                download_protocol: protocol,
                publish_date: now() - Duration::days(age_days),
                ..Default::default()
            },
            ..Default::default()
        };
        h.accepted(&RetentionSpecification, &remote).await
    }

    #[tokio::test]
    async fn should_return_true_when_retention_is_set_to_zero() {
        assert!(check(0, 100, DownloadProtocol::Usenet).await);
    }

    #[tokio::test]
    async fn should_return_true_when_release_if_younger_than_retention() {
        assert!(check(1000, 100, DownloadProtocol::Usenet).await);
    }

    #[tokio::test]
    async fn should_return_true_when_release_and_retention_are_the_same() {
        assert!(check(100, 100, DownloadProtocol::Usenet).await);
    }

    #[tokio::test]
    async fn should_return_false_when_old_than_retention() {
        assert!(!check(10, 100, DownloadProtocol::Usenet).await);
    }

    #[tokio::test]
    async fn should_return_true_if_release_came_out_today_and_retention_is_zero() {
        assert!(check(0, 100, DownloadProtocol::Usenet).await);
    }

    #[tokio::test]
    async fn should_return_true_when_release_is_not_usenet() {
        assert!(check(10, 100, DownloadProtocol::Torrent).await);
    }
}
