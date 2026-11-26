//! Ports of `RssSync/*Fixture`: `DelaySpecificationFixture`,
//! `DeletedEpisodeFileSpecificationFixture`, `HistorySpecificationFixture`,
//! `IndexerTagSpecificationFixture`, `PendingSpecificationFixture`,
//! `ProperSpecificationFixture`, plus `MonitoredEpisodeSpecificationFixture`.

use std::collections::{BTreeSet, HashSet};

use chrono::Duration;
use sonarr_core::decision::ports::{EpisodeHistoryEventType, HistoryItem, IndexerInfo};
use sonarr_core::decision::specifications::*;
use sonarr_core::decision::{ProperDownloadTypes, ReleaseDecisionInformation, SearchCriteria};
use sonarr_core::ids::{EpisodeFileId, EpisodeId, IndexerId, TagId};
use sonarr_core::models::{
    DelayProfile, DownloadProtocol, Episode, EpisodeFile, Language, ParsedEpisodeInfo, Quality,
    QualityModel, QualityProfile, QualityProfileQualityItem, ReleaseInfo, ReleaseSourceType,
    RemoteEpisode, Revision, Series,
};

use crate::common::{
    arc, default_qualities, now, series, Harness, MockDisk, MockHistory, MockIndexers, MockPending,
};

fn qm(quality: Quality, version: i32) -> QualityModel {
    QualityModel::new(quality, Revision::new(version, 0, false))
}

fn search(criteria: SearchCriteria) -> ReleaseDecisionInformation {
    ReleaseDecisionInformation::search(criteria)
}

// ---- DelaySpecificationFixture ----

mod delay {
    use super::*;

    struct Fixture {
        harness: Harness,
        remote: RemoteEpisode,
    }

    fn fixture() -> Fixture {
        let mut harness = Harness::new();
        harness.profile = QualityProfile {
            id: 1.into(),
            name: "Name1".to_string(),
            cutoff: Quality::WEBDL_720P.id,
            items: [
                Quality::HDTV_720P,
                Quality::WEBDL_720P,
                Quality::BLURAY_720P,
            ]
            .iter()
            .map(|q| QualityProfileQualityItem {
                allowed: true,
                quality: Some(*q),
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        };
        // Builder<DelayProfile>: sequential ints, false bools.
        harness.settings.delay_profiles = vec![DelayProfile {
            id: 1.into(),
            preferred_protocol: DownloadProtocol::Usenet,
            usenet_delay: 1,
            torrent_delay: 1,
            order: 1,
            minimum_custom_format_score: 1,
            ..Default::default()
        }];
        harness.ports.pending = arc(MockPending::default());

        let remote = RemoteEpisode {
            series: Some(series(1)),
            parsed_episode_info: ParsedEpisodeInfo::default(),
            release: ReleaseInfo {
                download_protocol: DownloadProtocol::Usenet,
                ..Default::default()
            },
            episodes: vec![Episode {
                id: EpisodeId::new(1),
                ..Default::default()
            }],
            ..Default::default()
        };

        Fixture { harness, remote }
    }

    impl Fixture {
        fn delay_profile(&mut self) -> &mut DelayProfile {
            &mut self.harness.settings.delay_profiles[0]
        }

        fn given_existing_file(&mut self, quality: QualityModel, language: Language) {
            self.remote.episodes[0].episode_file_id = EpisodeFileId::new(1);
            self.harness.files = vec![Some(EpisodeFile {
                quality,
                languages: vec![language],
                scene_name: Some("Series.Title.S01E01.720p.HDTV.x264-Sonarr".to_string()),
                ..Default::default()
            })];
        }

        async fn accepted(&self) -> bool {
            self.harness
                .accepted(&DelaySpecification, &self.remote)
                .await
        }
    }

    #[tokio::test]
    async fn should_be_true_when_user_invoked_search() {
        let mut criteria = SearchCriteria::single_episode(0, 0);
        criteria.user_invoked_search = true;
        let h = Harness::new();
        assert!(
            h.accepted_with(
                &DelaySpecification,
                &RemoteEpisode::default(),
                &search(criteria)
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_be_false_when_system_invoked_search_and_release_is_younger_than_delay() {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality = QualityModel::from(Quality::SDTV);
        f.remote.release.publish_date = now();
        f.delay_profile().usenet_delay = 720;
        assert!(
            !f.harness
                .accepted_with(
                    &DelaySpecification,
                    &f.remote,
                    &search(SearchCriteria::single_episode(0, 0))
                )
                .await
        );
    }

    #[tokio::test]
    async fn should_be_true_when_profile_does_not_have_a_delay() {
        let mut f = fixture();
        f.delay_profile().usenet_delay = 0;
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_quality_and_language_is_last_allowed_in_profile_and_bypass_disabled(
    ) {
        let mut f = fixture();
        f.remote.release.publish_date = now();
        f.remote.parsed_episode_info.quality = QualityModel::from(Quality::BLURAY_720P);
        f.remote.parsed_episode_info.languages = vec![Language::FRENCH];
        f.delay_profile().usenet_delay = 720;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_quality_and_language_is_last_allowed_in_profile_and_bypass_enabled(
    ) {
        let mut f = fixture();
        f.delay_profile().usenet_delay = 720;
        f.delay_profile().bypass_if_highest_quality = true;
        f.remote.release.publish_date = now();
        f.remote.parsed_episode_info.quality = QualityModel::from(Quality::BLURAY_720P);
        f.remote.parsed_episode_info.languages = vec![Language::FRENCH];
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_release_is_older_than_delay() {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality = QualityModel::from(Quality::HDTV_720P);
        f.remote.release.publish_date = now() - Duration::hours(10);
        f.delay_profile().usenet_delay = 60;
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_release_is_younger_than_delay() {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality = QualityModel::from(Quality::SDTV);
        f.remote.release.publish_date = now();
        f.delay_profile().usenet_delay = 720;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_release_is_a_proper_for_existing_episode() {
        let mut f = fixture();
        f.harness.settings.config.download_propers_and_repacks =
            ProperDownloadTypes::PreferAndUpgrade;
        f.remote.parsed_episode_info.quality = qm(Quality::HDTV_720P, 2);
        f.remote.release.publish_date = now();
        f.given_existing_file(QualityModel::from(Quality::HDTV_720P), Language::ENGLISH);
        f.delay_profile().usenet_delay = 720;
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_release_is_a_real_for_existing_episode() {
        let mut f = fixture();
        f.harness.settings.config.download_propers_and_repacks =
            ProperDownloadTypes::PreferAndUpgrade;
        f.remote.parsed_episode_info.quality =
            QualityModel::new(Quality::HDTV_720P, Revision::new(1, 1, false));
        f.remote.release.publish_date = now();
        f.given_existing_file(QualityModel::from(Quality::HDTV_720P), Language::ENGLISH);
        f.delay_profile().usenet_delay = 720;
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_repacks_are_not_preferred() {
        let mut f = fixture();
        f.harness.settings.config.download_propers_and_repacks = ProperDownloadTypes::DoNotUpgrade;
        f.remote.parsed_episode_info.quality = qm(Quality::HDTV_720P, 2);
        f.remote.release.publish_date = now();
        f.given_existing_file(QualityModel::from(Quality::HDTV_720P), Language::ENGLISH);
        f.delay_profile().usenet_delay = 720;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_release_is_proper_for_existing_episode_of_different_quality() {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality = qm(Quality::WEBDL_720P, 2);
        f.remote.release.publish_date = now();
        f.given_existing_file(QualityModel::from(Quality::HDTV_720P), Language::ENGLISH);
        f.delay_profile().usenet_delay = 720;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_custom_format_score_is_above_minimum_but_bypass_disabled() {
        let mut f = fixture();
        f.remote.release.publish_date = now();
        f.remote.custom_format_score = 100;
        f.delay_profile().usenet_delay = 720;
        f.delay_profile().minimum_custom_format_score = 50;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_custom_format_score_is_above_minimum_and_bypass_enabled_but_under_minimum(
    ) {
        let mut f = fixture();
        f.remote.release.publish_date = now();
        f.remote.custom_format_score = 5;
        f.delay_profile().usenet_delay = 720;
        f.delay_profile().bypass_if_above_custom_format_score = true;
        f.delay_profile().minimum_custom_format_score = 50;
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_custom_format_score_is_above_minimum_and_bypass_enabled() {
        let mut f = fixture();
        f.remote.release.publish_date = now();
        f.remote.custom_format_score = 100;
        f.delay_profile().usenet_delay = 720;
        f.delay_profile().bypass_if_above_custom_format_score = true;
        f.delay_profile().minimum_custom_format_score = 50;
        assert!(f.accepted().await);
    }
}

// ---- DeletedEpisodeFileSpecificationFixture ----

mod deleted_episode_file {
    use super::*;

    const SERIES_PATH: &str = "/C/Series/My.Series";

    fn file(id: i32, path: &str) -> EpisodeFile {
        EpisodeFile {
            id: EpisodeFileId::new(id),
            relative_path: path.to_string(),
            quality: qm(Quality::BLURAY_1080P, 1),
            date_added: now(),
            ..Default::default()
        }
    }

    fn first() -> EpisodeFile {
        file(1, "My.Series.S01E01.mkv")
    }

    fn second() -> EpisodeFile {
        file(2, "My.Series.S01E02.mkv")
    }

    fn remote(file_ids: &[i32]) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(Series {
                path: SERIES_PATH.to_string(),
                ..series(1)
            }),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::DVD, 2),
                ..Default::default()
            },
            episodes: file_ids
                .iter()
                .map(|id| Episode {
                    episode_file_id: EpisodeFileId::new(*id),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn path(file: &EpisodeFile) -> String {
        std::path::Path::new(SERIES_PATH)
            .join(&file.relative_path)
            .to_string_lossy()
            .into_owned()
    }

    fn harness(enabled: bool, existing: &[EpisodeFile], files: Vec<EpisodeFile>) -> Harness {
        let mut h = Harness::new();
        h.settings
            .config
            .auto_unmonitor_previously_downloaded_episodes = enabled;
        h.ports.disk = arc(MockDisk {
            available_space: None,
            existing_files: existing.iter().map(path).collect::<HashSet<_>>(),
        });
        h.files = files.into_iter().map(Some).collect();
        h
    }

    #[tokio::test]
    async fn should_return_true_when_unmonitor_deleted_episdes_is_off() {
        let h = harness(false, &[], vec![first()]);
        assert!(
            h.accepted(&DeletedEpisodeFileSpecification, &remote(&[1]))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_when_searching() {
        let h = harness(true, &[], vec![first()]);
        assert!(
            h.accepted_with(
                &DeletedEpisodeFileSpecification,
                &remote(&[1]),
                &search(SearchCriteria::season(0))
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_file_exists() {
        let h = harness(true, &[first()], vec![first()]);
        assert!(
            h.accepted(&DeletedEpisodeFileSpecification, &remote(&[1]))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_false_if_file_is_missing() {
        let h = harness(true, &[], vec![first()]);
        assert!(
            !h.accepted(&DeletedEpisodeFileSpecification, &remote(&[1]))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_both_of_multiple_episode_exist() {
        let h = harness(true, &[first(), second()], vec![first(), second()]);
        assert!(
            h.accepted(&DeletedEpisodeFileSpecification, &remote(&[1, 2]))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_false_if_one_of_multiple_episode_is_missing() {
        let h = harness(true, &[first()], vec![first(), second()]);
        assert!(
            !h.accepted(&DeletedEpisodeFileSpecification, &remote(&[1, 2]))
                .await
        );
    }
}

// ---- HistorySpecificationFixture ----

mod history {
    use super::*;

    const FIRST_EPISODE_ID: i32 = 1;
    const SECOND_EPISODE_ID: i32 = 2;

    fn upgradable() -> QualityModel {
        qm(Quality::SDTV, 1)
    }

    fn not_upgradable() -> QualityModel {
        qm(Quality::HDTV_1080P, 2)
    }

    fn ep(id: i32, number: i32) -> Episode {
        Episode {
            id: EpisodeId::new(id),
            season_number: 12,
            episode_number: number,
            ..Default::default()
        }
    }

    fn remote(episodes: Vec<Episode>) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::DVD, 2),
                languages: vec![Language::ENGLISH],
                ..Default::default()
            },
            episodes,
            ..Default::default()
        }
    }

    fn single() -> RemoteEpisode {
        remote(vec![ep(FIRST_EPISODE_ID, 3)])
    }

    fn multi() -> RemoteEpisode {
        remote(vec![
            ep(FIRST_EPISODE_ID, 3),
            ep(SECOND_EPISODE_ID, 4),
            ep(3, 5),
        ])
    }

    struct Fixture {
        harness: Harness,
        history: MockHistory,
    }

    fn fixture() -> Fixture {
        let mut harness = Harness::new();
        harness.settings.config.enable_completed_download_handling = true;
        harness.profile = QualityProfile {
            upgrade_allowed: true,
            cutoff: Quality::BLURAY_1080P.id,
            min_format_score: 0,
            items: default_qualities(&[]),
            ..Default::default()
        };
        Fixture {
            harness,
            history: MockHistory::default(),
        }
    }

    impl Fixture {
        fn given_most_recent(
            &mut self,
            episode_id: i32,
            download_id: &str,
            quality: QualityModel,
            language: Language,
            date: chrono::DateTime<chrono::Utc>,
            event_type: EpisodeHistoryEventType,
        ) {
            self.history.most_recent.insert(
                EpisodeId::new(episode_id),
                HistoryItem {
                    download_id: Some(download_id.to_string()),
                    quality,
                    date,
                    event_type,
                    languages: vec![language],
                    ..Default::default()
                },
            );
        }

        fn given_cdh_disabled(&mut self) {
            self.harness
                .settings
                .config
                .enable_completed_download_handling = false;
        }

        fn given_profile(&mut self, cutoff: Quality) {
            self.harness.profile = QualityProfile {
                cutoff: cutoff.id,
                items: default_qualities(&[]),
                ..Default::default()
            };
        }

        async fn accepted(
            mut self,
            remote: &RemoteEpisode,
            info: &ReleaseDecisionInformation,
        ) -> bool {
            self.harness.ports.history = arc(std::mem::take(&mut self.history));
            self.harness
                .accepted_with(&HistorySpecification, remote, info)
                .await
        }
    }

    const GRABBED: EpisodeHistoryEventType = EpisodeHistoryEventType::Grabbed;

    fn rss() -> ReleaseDecisionInformation {
        ReleaseDecisionInformation::default()
    }

    #[tokio::test]
    async fn should_return_true_if_it_is_a_search() {
        assert!(
            fixture()
                .accepted(&multi(), &search(SearchCriteria::season(0)))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_latest_history_item_is_null() {
        assert!(fixture().accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_if_latest_history_item_is_not_grabbed() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now(),
            EpisodeHistoryEventType::DownloadFailed,
        );
        assert!(f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_if_latest_history_item_is_older_than_twelve_hours() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now() - Duration::hours(13),
            GRABBED,
        );
        assert!(f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_be_upgradable_if_only_episode_is_upgradable() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(f.accepted(&single(), &rss()).await);
    }

    #[tokio::test]
    async fn should_be_upgradable_if_both_episodes_are_upgradable() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        f.given_most_recent(
            SECOND_EPISODE_ID,
            "",
            upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_not_be_upgradable_if_both_episodes_are_not_upgradable() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        f.given_most_recent(
            SECOND_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(!f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_be_not_upgradable_if_only_first_episodes_is_upgradable() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(!f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_be_not_upgradable_if_only_second_episodes_is_upgradable() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        f.given_most_recent(
            SECOND_EPISODE_ID,
            "",
            upgradable(),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(!f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_not_be_upgradable_if_episode_is_of_same_quality_as_existing() {
        let mut f = fixture();
        f.given_profile(Quality::BLURAY_1080P);
        let mut r = single();
        r.parsed_episode_info.quality = qm(Quality::WEBDL_1080P, 1);
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            qm(Quality::WEBDL_1080P, 1),
            Language::ENGLISH,
            now(),
            GRABBED,
        );
        assert!(!f.accepted(&r, &rss()).await);
    }

    #[tokio::test]
    async fn should_not_be_upgradable_if_cutoff_already_met() {
        let mut f = fixture();
        f.given_profile(Quality::WEBDL_1080P);
        let mut r = single();
        r.parsed_episode_info.quality = qm(Quality::WEBDL_1080P, 1);
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            qm(Quality::WEBDL_1080P, 1),
            Language::SPANISH,
            now(),
            GRABBED,
        );
        assert!(!f.accepted(&r, &rss()).await);
    }

    #[tokio::test]
    async fn should_return_false_if_latest_history_item_is_only_one_hour_old() {
        let mut f = fixture();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "",
            not_upgradable(),
            Language::ENGLISH,
            now() - Duration::hours(1),
            GRABBED,
        );
        assert!(!f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_return_false_if_latest_history_has_a_download_id_and_cdh_is_disabled() {
        let mut f = fixture();
        f.given_cdh_disabled();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "test",
            upgradable(),
            Language::ENGLISH,
            now() - Duration::days(100),
            GRABBED,
        );
        assert!(f.accepted(&multi(), &rss()).await);
    }

    #[tokio::test]
    async fn should_return_false_if_cutoff_already_met_and_cdh_is_disabled() {
        let mut f = fixture();
        f.given_cdh_disabled();
        f.given_profile(Quality::WEBDL_1080P);
        let mut r = single();
        r.parsed_episode_info.quality = qm(Quality::BLURAY_1080P, 1);
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "test",
            qm(Quality::WEBDL_1080P, 1),
            Language::SPANISH,
            now() - Duration::days(100),
            GRABBED,
        );
        assert!(!f.accepted(&r, &rss()).await);
    }

    #[tokio::test]
    async fn should_return_false_if_only_episode_is_not_upgradable_and_cdh_is_disabled() {
        let mut f = fixture();
        f.given_cdh_disabled();
        f.given_most_recent(
            FIRST_EPISODE_ID,
            "test",
            not_upgradable(),
            Language::ENGLISH,
            now() - Duration::days(100),
            GRABBED,
        );
        assert!(!f.accepted(&single(), &rss()).await);
    }
}

// ---- IndexerTagSpecificationFixture ----

mod indexer_tag {
    use super::*;

    fn tags(values: &[i32]) -> BTreeSet<TagId> {
        values.iter().map(|v| TagId::new(*v)).collect()
    }

    async fn check(indexer_tags: &[i32], series_tags: &[i32], indexer_id: i32) -> bool {
        let mut h = Harness::new();
        let mut indexers = MockIndexers::default();
        indexers.indexers.insert(
            IndexerId::new(1),
            IndexerInfo {
                id: IndexerId::new(1),
                tags: tags(indexer_tags),
                ..Default::default()
            },
        );
        h.ports.indexers = arc(indexers);
        let remote = RemoteEpisode {
            series: Some(Series {
                monitored: true,
                tags: tags(series_tags),
                ..series(1)
            }),
            episodes: vec![
                Episode {
                    monitored: true,
                    ..Default::default()
                },
                Episode {
                    monitored: true,
                    ..Default::default()
                },
            ],
            release: ReleaseInfo {
                indexer_id: IndexerId::new(indexer_id),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut criteria = SearchCriteria::single_episode(0, 0);
        criteria.monitored_episodes_only = true;
        h.accepted_with(&IndexerTagSpecification, &remote, &search(criteria))
            .await
    }

    #[tokio::test]
    async fn indexer_and_series_without_tags_should_return_true() {
        assert!(check(&[], &[], 1).await);
    }

    #[tokio::test]
    async fn indexer_with_tags_series_without_tags_should_return_false() {
        assert!(!check(&[123], &[], 1).await);
    }

    #[tokio::test]
    async fn indexer_without_tags_series_with_tags_should_return_true() {
        assert!(check(&[], &[123], 1).await);
    }

    #[tokio::test]
    async fn indexer_with_tags_series_with_matching_tags_should_return_true() {
        assert!(check(&[123, 456], &[123, 789], 1).await);
    }

    #[tokio::test]
    async fn indexer_with_tags_series_with_different_tags_should_return_false() {
        assert!(!check(&[456], &[123, 789], 1).await);
    }

    #[tokio::test]
    async fn release_without_indexerid_should_return_true() {
        assert!(check(&[456], &[123, 789], 0).await);
    }

    #[tokio::test]
    async fn release_with_invalid_indexerid_should_return_true() {
        assert!(check(&[456], &[123, 789], 2).await);
    }
}

// ---- MonitoredEpisodeSpecificationFixture ----

mod monitored_episode {
    use super::*;

    fn remote(series_monitored: bool, monitored: &[bool]) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(Series {
                monitored: series_monitored,
                ..series(1)
            }),
            episodes: monitored
                .iter()
                .map(|m| Episode {
                    monitored: *m,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    async fn check(remote: &RemoteEpisode, info: &ReleaseDecisionInformation) -> bool {
        Harness::new()
            .accepted_with(&MonitoredEpisodeSpecification, remote, info)
            .await
    }

    fn rss() -> ReleaseDecisionInformation {
        ReleaseDecisionInformation::default()
    }

    fn with_monitored_only(
        mut criteria: SearchCriteria,
        value: bool,
    ) -> ReleaseDecisionInformation {
        criteria.monitored_episodes_only = value;
        search(criteria)
    }

    #[tokio::test]
    async fn setup_should_return_monitored_episode_should_return_true() {
        assert!(check(&remote(true, &[true]), &rss()).await);
        assert!(check(&remote(true, &[true, true]), &rss()).await);
    }

    #[tokio::test]
    async fn not_monitored_series_should_be_skipped() {
        assert!(!check(&remote(false, &[true, true]), &rss()).await);
    }

    #[tokio::test]
    async fn only_episode_not_monitored_should_return_false() {
        assert!(!check(&remote(true, &[false]), &rss()).await);
    }

    #[tokio::test]
    async fn both_episodes_not_monitored_should_return_false() {
        assert!(!check(&remote(true, &[false, false]), &rss()).await);
    }

    #[tokio::test]
    async fn only_first_episode_not_monitored_should_return_false() {
        assert!(!check(&remote(true, &[false, true]), &rss()).await);
    }

    #[tokio::test]
    async fn only_second_episode_not_monitored_should_return_false() {
        assert!(!check(&remote(true, &[true, false]), &rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_for_single_episode_search() {
        assert!(
            check(
                &remote(false, &[true]),
                &search(SearchCriteria::single_episode(0, 0))
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_episode_is_monitored_for_season_search() {
        assert!(check(&remote(true, &[true]), &search(SearchCriteria::season(0))).await);
    }

    #[tokio::test]
    async fn should_return_false_if_episode_is_not_monitored_for_season_search() {
        assert!(
            !check(
                &remote(true, &[false]),
                &with_monitored_only(SearchCriteria::season(0), true)
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_episode_is_not_monitored_and_monitored_episodes_only_flag_is_false(
    ) {
        assert!(
            check(
                &remote(true, &[false]),
                &with_monitored_only(SearchCriteria::single_episode(0, 0), false)
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_false_if_episode_is_not_monitored_and_monitored_episodes_only_flag_is_true(
    ) {
        assert!(
            !check(
                &remote(true, &[false]),
                &with_monitored_only(SearchCriteria::single_episode(0, 0), true)
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_false_if_all_episodes_are_not_monitored_for_season_pack_release() {
        let mut r = remote(true, &[true, false]);
        r.parsed_episode_info = ParsedEpisodeInfo {
            full_season: true,
            ..Default::default()
        };
        assert!(!check(&r, &rss()).await);
    }
}

// ---- PendingSpecificationFixture ----

mod pending {
    use super::*;

    fn ep(id: i32, series_id: i32, number: i32) -> Episode {
        Episode {
            id: EpisodeId::new(id),
            series_id: series_id.into(),
            season_number: number,
            episode_number: number,
            ..Default::default()
        }
    }

    fn subject() -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            episodes: vec![ep(1, 1, 1)],
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::from(Quality::DVD),
                languages: vec![Language::SPANISH],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn pending(series_id: i32, episode: Episode) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(series_id)),
            episodes: vec![episode],
            ..Default::default()
        }
    }

    async fn check(remote: &RemoteEpisode, queue: Vec<RemoteEpisode>) -> (bool, usize) {
        let mut h = Harness::new();
        let mock = arc(MockPending {
            queue,
            ..Default::default()
        });
        h.ports.pending = mock.clone();
        let accepted = h
            .accepted_with(
                &PendingSpecification,
                remote,
                &ReleaseDecisionInformation::new(false, None),
            )
            .await;
        (accepted, mock.queue_calls())
    }

    #[tokio::test]
    async fn should_return_true_when_pending_queue_is_empty() {
        assert_eq!(check(&subject(), vec![]).await, (true, 1));
    }

    #[tokio::test]
    async fn should_return_true_when_not_pushed_release() {
        let mut r = subject();
        r.release_source = ReleaseSourceType::Rss;
        assert_eq!(check(&r, vec![]).await, (true, 0));
    }

    #[tokio::test]
    async fn should_return_true_when_series_and_episode_is_not_pending() {
        assert_eq!(
            check(&subject(), vec![pending(2, ep(2, 2, 2))]).await,
            (true, 1)
        );
    }

    #[tokio::test]
    async fn should_return_true_when_episode_is_not_pending() {
        assert_eq!(
            check(&subject(), vec![pending(1, ep(2, 1, 2))]).await,
            (true, 1)
        );
    }

    #[tokio::test]
    async fn should_return_false_when_episode_is_pending() {
        assert_eq!(
            check(&subject(), vec![pending(1, ep(1, 1, 1))]).await,
            (false, 1)
        );
    }
}

// ---- ProperSpecificationFixture ----

mod proper {
    use super::*;

    struct Fixture {
        harness: Harness,
        first: EpisodeFile,
        second: EpisodeFile,
    }

    fn fixture() -> Fixture {
        let file = EpisodeFile {
            quality: qm(Quality::BLURAY_1080P, 1),
            date_added: now(),
            ..Default::default()
        };
        Fixture {
            harness: Harness::new(),
            first: file.clone(),
            second: file,
        }
    }

    fn remote(file_ids: &[i32]) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::DVD, 2),
                ..Default::default()
            },
            episodes: file_ids
                .iter()
                .map(|id| Episode {
                    episode_file_id: EpisodeFileId::new(*id),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn today() -> chrono::DateTime<chrono::Utc> {
        now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|d| d.and_utc())
            .unwrap_or_else(now)
    }

    impl Fixture {
        async fn single(&mut self, info: &ReleaseDecisionInformation) -> bool {
            self.harness.files = vec![Some(self.first.clone()), None];
            self.harness
                .accepted_with(&ProperSpecification, &remote(&[1, 0]), info)
                .await
        }

        async fn multi(&mut self) -> bool {
            self.harness.files = vec![Some(self.first.clone()), Some(self.second.clone()), None];
            self.harness
                .accepted(&ProperSpecification, &remote(&[1, 1, 0]))
                .await
        }

        fn propers(&mut self, value: ProperDownloadTypes) {
            self.harness.settings.config.download_propers_and_repacks = value;
        }
    }

    fn rss() -> ReleaseDecisionInformation {
        ReleaseDecisionInformation::default()
    }

    #[tokio::test]
    async fn should_return_false_when_episode_file_was_added_more_than_7_days_ago() {
        let mut f = fixture();
        f.first.quality.quality = Quality::DVD;
        f.first.date_added = today() - Duration::days(30);
        assert!(!f.single(&rss()).await);
    }

    #[tokio::test]
    async fn should_return_false_when_first_episode_file_was_added_more_than_7_days_ago() {
        let mut f = fixture();
        f.first.quality.quality = Quality::DVD;
        f.second.quality.quality = Quality::DVD;
        f.first.date_added = today() - Duration::days(30);
        assert!(!f.multi().await);
    }

    #[tokio::test]
    async fn should_return_false_when_second_episode_file_was_added_more_than_7_days_ago() {
        let mut f = fixture();
        f.first.quality.quality = Quality::DVD;
        f.second.quality.quality = Quality::DVD;
        f.second.date_added = today() - Duration::days(30);
        assert!(!f.multi().await);
    }

    #[tokio::test]
    async fn should_return_true_when_episode_file_was_added_more_than_7_days_ago_but_proper_is_for_better_quality(
    ) {
        let mut f = fixture();
        f.first.quality = QualityModel::from(Quality::SDTV);
        f.first.date_added = today() - Duration::days(30);
        assert!(f.single(&rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_when_episode_file_was_added_more_than_7_days_ago_but_is_for_search()
    {
        let mut f = fixture();
        f.first.quality = QualityModel::from(Quality::SDTV);
        f.first.date_added = today() - Duration::days(30);
        assert!(
            f.single(&search(SearchCriteria::single_episode(0, 0)))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_false_when_proper_but_auto_download_propers_is_false() {
        let mut f = fixture();
        f.propers(ProperDownloadTypes::DoNotUpgrade);
        f.first.quality.quality = Quality::DVD;
        f.first.date_added = today();
        assert!(!f.single(&rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_when_episode_file_was_added_today() {
        let mut f = fixture();
        f.propers(ProperDownloadTypes::PreferAndUpgrade);
        f.first.quality.quality = Quality::DVD;
        f.first.date_added = today();
        assert!(f.single(&rss()).await);
    }

    #[tokio::test]
    async fn should_return_true_when_propers_are_not_preferred() {
        let mut f = fixture();
        f.propers(ProperDownloadTypes::DoNotPrefer);
        f.first.quality.quality = Quality::DVD;
        f.first.date_added = today();
        assert!(f.single(&rss()).await);
    }
}
