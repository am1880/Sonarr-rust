//! Ports of `AlreadyImportedSpecificationFixture`,
//! `AnimeVersionUpgradeSpecificationFixture`, `RepackSpecificationFixture`,
//! `UpgradeDiskSpecificationFixture`, `QueueSpecificationFixture` and
//! `SameEpisodesSpecificationFixture`.

use sonarr_core::decision::ports::{
    EpisodeHistoryEventType, HistoryItem, QueueItem, TrackedDownloadState,
};
use sonarr_core::decision::specifications::*;
use sonarr_core::decision::{
    DownloadRejectionReason, ProperDownloadTypes, ReleaseDecisionInformation, SeasonPackUpgradeType,
};
use sonarr_core::ids::{EpisodeFileId, EpisodeId, SeriesId};
use sonarr_core::models::{
    DownloadProtocol, Episode, EpisodeFile, Language, ParsedEpisodeInfo, ProfileFormatItem,
    Quality, QualityModel, QualityProfile, RemoteEpisode, Revision, Series, SeriesType,
};

use crate::common::{
    arc, builder_release, custom_format, default_qualities, now, sample_format_items, series,
    Harness, MockCustomFormats, MockEpisodes, MockHistory, MockQueue,
};

fn qm(quality: Quality, version: i32) -> QualityModel {
    QualityModel::new(quality, Revision::new(version, 0, false))
}

fn file(quality: QualityModel, release_group: &str) -> EpisodeFile {
    EpisodeFile {
        id: EpisodeFileId::new(1),
        quality,
        release_group: Some(release_group.to_string()),
        date_added: now(),
        ..Default::default()
    }
}

// ---- AlreadyImportedSpecificationFixture ----

mod already_imported {
    use super::*;

    const TITLE: &str = "Series.Title.S01E01.720p.HDTV.x264-Sonarr";

    fn remote() -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::HDTV_720P, 1),
                ..Default::default()
            },
            episodes: vec![Episode {
                id: EpisodeId::new(1),
                season_number: 12,
                episode_number: 3,
                episode_file_id: EpisodeFileId::new(1),
                ..Default::default()
            }],
            release: builder_release(),
            ..Default::default()
        }
    }

    fn history(
        download_id: Option<&str>,
        quality: QualityModel,
        event_type: EpisodeHistoryEventType,
    ) -> HistoryItem {
        HistoryItem {
            download_id: download_id.map(str::to_string),
            source_title: TITLE.to_string(),
            quality,
            date: now(),
            event_type,
            ..Default::default()
        }
    }

    fn harness(items: Vec<HistoryItem>, cdh: bool) -> Harness {
        let mut h = Harness::new();
        h.settings.config.enable_completed_download_handling = cdh;
        h.ports.history = arc(MockHistory {
            all: items,
            ..Default::default()
        });
        h
    }

    fn torrent(remote: &mut RemoteEpisode, info_hash: Option<&str>) {
        remote.release.download_protocol = DownloadProtocol::Torrent;
        remote.release.info_hash = info_hash.map(str::to_string);
    }

    const DOWNLOAD_ID: &str = "4E2F0F1E-9F3B-4B8C-8A3E-2F1C6D7B8A90";

    #[tokio::test]
    async fn should_be_accepted_if_cdh_is_disabled() {
        assert!(
            harness(vec![], false)
                .accepted(&AlreadyImportedSpecification, &remote())
                .await
        );
    }

    #[tokio::test]
    async fn should_be_accepted_if_episode_does_not_have_a_file() {
        let mut r = remote();
        r.episodes[0].episode_file_id = EpisodeFileId::new(0);
        assert!(
            harness(vec![], true)
                .accepted(&AlreadyImportedSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_be_accepted_if_episode_does_not_have_grabbed_event() {
        assert!(
            harness(vec![], true)
                .accepted(&AlreadyImportedSpecification, &remote())
                .await
        );
    }

    #[tokio::test]
    async fn should_be_accepted_if_episode_does_not_have_imported_event() {
        let h = harness(
            vec![history(
                Some(DOWNLOAD_ID),
                qm(Quality::HDTV_720P, 1),
                EpisodeHistoryEventType::Grabbed,
            )],
            true,
        );
        assert!(h.accepted(&AlreadyImportedSpecification, &remote()).await);
    }

    #[tokio::test]
    async fn should_be_accepted_if_grabbed_and_imported_quality_is_the_same() {
        let h = harness(
            vec![
                history(
                    Some(DOWNLOAD_ID),
                    qm(Quality::HDTV_720P, 1),
                    EpisodeHistoryEventType::Grabbed,
                ),
                history(
                    Some(DOWNLOAD_ID),
                    qm(Quality::HDTV_720P, 1),
                    EpisodeHistoryEventType::DownloadFolderImported,
                ),
            ],
            true,
        );
        assert!(h.accepted(&AlreadyImportedSpecification, &remote()).await);
    }

    fn grabbed_and_imported_differently(grab_id: Option<&str>) -> Harness {
        harness(
            vec![
                history(
                    grab_id,
                    qm(Quality::HDTV_720P, 1),
                    EpisodeHistoryEventType::Grabbed,
                ),
                history(
                    Some(DOWNLOAD_ID),
                    qm(Quality::HDTV_1080P, 1),
                    EpisodeHistoryEventType::DownloadFolderImported,
                ),
            ],
            true,
        )
    }

    #[tokio::test]
    async fn should_be_accepted_if_grabbed_download_id_and_release_torrent_hash_is_unknown() {
        let mut r = remote();
        torrent(&mut r, None);
        assert!(
            grabbed_and_imported_differently(Some(DOWNLOAD_ID))
                .accepted(&AlreadyImportedSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_be_accepted_if_grabbed_download_does_not_have_an_id() {
        let mut r = remote();
        torrent(&mut r, Some(DOWNLOAD_ID));
        assert!(
            grabbed_and_imported_differently(None)
                .accepted(&AlreadyImportedSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_be_rejected_if_grabbed_download_id_matches_release_torrent_hash() {
        let mut r = remote();
        torrent(&mut r, Some(DOWNLOAD_ID));
        let decision = grabbed_and_imported_differently(Some(DOWNLOAD_ID))
            .run(
                &AlreadyImportedSpecification,
                &r,
                &ReleaseDecisionInformation::default(),
            )
            .await;
        assert_eq!(
            decision.reason(),
            DownloadRejectionReason::AlreadyImportedSameHash
        );
    }

    #[tokio::test]
    async fn should_be_rejected_if_release_title_matches_grabbed_event_source_title() {
        let mut r = remote();
        torrent(&mut r, Some(DOWNLOAD_ID));
        assert!(
            !grabbed_and_imported_differently(Some(DOWNLOAD_ID))
                .accepted(&AlreadyImportedSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_be_rejected_if_release_title_matches_for_usenet() {
        // Not an upstream case: the title check on its own.
        let mut r = remote();
        r.release.title = TITLE.to_lowercase();
        let decision = grabbed_and_imported_differently(Some(DOWNLOAD_ID))
            .run(
                &AlreadyImportedSpecification,
                &r,
                &ReleaseDecisionInformation::default(),
            )
            .await;
        assert_eq!(
            decision.reason(),
            DownloadRejectionReason::AlreadyImportedSameName
        );
    }
}

// ---- AnimeVersionUpgradeSpecificationFixture ----

mod anime_version_upgrade {
    use super::*;

    struct Fixture {
        harness: Harness,
        remote: RemoteEpisode,
    }

    fn fixture() -> Fixture {
        let mut harness = Harness::new();
        harness.files = vec![Some(file(
            QualityModel::new(Quality::HDTV_720P, Revision::default()),
            "DRONE2",
        ))];
        let remote = RemoteEpisode {
            series: Some(Series {
                series_type: SeriesType::Anime,
                ..Default::default()
            }),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::HDTV_720P, 2),
                release_group: Some("DRONE".to_string()),
                ..Default::default()
            },
            episodes: vec![Episode {
                id: EpisodeId::new(1),
                episode_file_id: EpisodeFileId::new(1),
                ..Default::default()
            }],
            ..Default::default()
        };
        Fixture { harness, remote }
    }

    impl Fixture {
        async fn accepted(&self) -> bool {
            self.harness
                .accepted(&AnimeVersionUpgradeSpecification, &self.remote)
                .await
        }

        fn file_mut(&mut self) -> &mut EpisodeFile {
            self.harness.files[0].as_mut().expect("file")
        }
    }

    #[tokio::test]
    async fn should_be_true_when_no_existing_file() {
        let mut f = fixture();
        f.remote.episodes[0].episode_file_id = EpisodeFileId::new(0);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_if_series_is_not_anime() {
        let mut f = fixture();
        if let Some(s) = f.remote.series.as_mut() {
            s.series_type = SeriesType::Standard;
        }
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_if_is_not_a_version_upgrade_for_existing_file() {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality.revision = Revision::default();
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_true_when_release_group_matches() {
        let mut f = fixture();
        f.file_mut().release_group = f.remote.parsed_episode_info.release_group.clone();
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_existing_file_doesnt_have_a_release_group() {
        let mut f = fixture();
        f.file_mut().release_group = Some(String::new());
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_should_be_false_when_release_doesnt_have_a_release_group() {
        let mut f = fixture();
        f.remote.parsed_episode_info.release_group = Some(String::new());
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_be_false_when_release_group_does_not_match() {
        assert!(!fixture().accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_repacks_are_not_preferred() {
        let mut f = fixture();
        f.harness.settings.config.download_propers_and_repacks = ProperDownloadTypes::DoNotPrefer;
        assert!(f.accepted().await);
    }
}

// ---- RepackSpecificationFixture ----

mod repack {
    use super::*;

    fn remote(is_repack: bool, file_id: i32) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            release: builder_release(),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::new(Quality::SDTV, Revision::new(2, 0, is_repack)),
                release_group: Some("Sonarr".to_string()),
                ..Default::default()
            },
            episodes: vec![Episode {
                id: EpisodeId::new(1),
                episode_file_id: EpisodeFileId::new(file_id),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    async fn check(
        remote: &RemoteEpisode,
        existing: Option<EpisodeFile>,
        propers: ProperDownloadTypes,
    ) -> bool {
        let mut h = Harness::new();
        h.settings.config.download_propers_and_repacks = propers;
        h.files = vec![existing];
        h.accepted(&RepackSpecification, remote).await
    }

    const PREFER: ProperDownloadTypes = ProperDownloadTypes::PreferAndUpgrade;

    #[tokio::test]
    async fn should_return_true_if_it_is_not_a_repack() {
        assert!(check(&remote(false, 0), None, PREFER).await);
    }

    #[tokio::test]
    async fn should_return_true_if_there_are_is_no_episode_file() {
        assert!(check(&remote(true, 0), None, PREFER).await);
    }

    #[tokio::test]
    async fn should_return_true_if_is_a_repack_for_a_different_quality() {
        let existing = file(QualityModel::from(Quality::DVD), "Sonarr");
        assert!(check(&remote(true, 1), Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_true_if_is_a_repack_for_existing_file() {
        let existing = file(QualityModel::from(Quality::SDTV), "Sonarr");
        assert!(check(&remote(true, 1), Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_false_if_is_a_repack_for_a_different_file() {
        let existing = file(QualityModel::from(Quality::SDTV), "NotSonarr");
        assert!(!check(&remote(true, 1), Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_false_if_release_group_for_existing_file_is_unknown() {
        let existing = file(QualityModel::from(Quality::SDTV), "");
        assert!(!check(&remote(true, 1), Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_false_if_release_group_for_release_is_unknown() {
        let mut r = remote(true, 1);
        r.parsed_episode_info.release_group = None;
        let existing = file(QualityModel::from(Quality::SDTV), "Sonarr");
        assert!(!check(&r, Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_true_when_repacks_are_not_preferred() {
        let existing = file(QualityModel::from(Quality::SDTV), "Sonarr");
        assert!(
            check(
                &remote(true, 1),
                Some(existing),
                ProperDownloadTypes::DoNotPrefer
            )
            .await
        );
    }

    #[tokio::test]
    async fn should_return_true_when_repack_but_auto_download_repacks_is_true() {
        let existing = file(QualityModel::from(Quality::SDTV), "Sonarr");
        assert!(check(&remote(true, 1), Some(existing), PREFER).await);
    }

    #[tokio::test]
    async fn should_return_false_when_repack_but_auto_download_repacks_is_false() {
        let existing = file(QualityModel::from(Quality::SDTV), "Sonarr");
        assert!(
            !check(
                &remote(true, 1),
                Some(existing),
                ProperDownloadTypes::DoNotUpgrade
            )
            .await
        );
    }
}

// ---- UpgradeDiskSpecificationFixture ----

mod upgrade_disk {
    use super::*;
    use sonarr_core::models::CustomFormat;

    struct Fixture {
        harness: Harness,
        formats: std::sync::Arc<MockCustomFormats>,
        single: RemoteEpisode,
        multi: RemoteEpisode,
        first_file: EpisodeFile,
        second_file: EpisodeFile,
    }

    fn episode_with_file(file_id: i32) -> Episode {
        Episode {
            episode_file_id: EpisodeFileId::new(file_id),
            ..Default::default()
        }
    }

    fn fixture() -> Fixture {
        let mut harness = Harness::new();
        harness.profile = QualityProfile {
            upgrade_allowed: true,
            cutoff: Quality::BLURAY_1080P.id,
            items: default_qualities(&[]),
            format_items: sample_format_items(&[], &["None"]),
            min_format_score: 0,
            ..Default::default()
        };
        let formats = arc(MockCustomFormats::default());
        harness.ports.custom_formats = formats.clone();

        let remote = |episodes: Vec<Episode>| RemoteEpisode {
            series: Some(series(1)),
            parsed_episode_info: ParsedEpisodeInfo {
                quality: qm(Quality::DVD, 2),
                languages: vec![Language::ENGLISH],
                ..Default::default()
            },
            episodes,
            ..Default::default()
        };

        let first_file = EpisodeFile {
            quality: qm(Quality::BLURAY_1080P, 2),
            date_added: now(),
            languages: vec![Language::ENGLISH],
            ..Default::default()
        };

        Fixture {
            harness,
            formats,
            single: remote(vec![episode_with_file(1), Episode::default()]),
            multi: remote(vec![
                episode_with_file(1),
                episode_with_file(1),
                Episode::default(),
            ]),
            second_file: first_file.clone(),
            first_file,
        }
    }

    impl Fixture {
        async fn single_accepted(&mut self) -> bool {
            self.harness.files = vec![Some(self.first_file.clone()), None];
            self.harness
                .accepted(&UpgradeDiskSpecification, &self.single)
                .await
        }

        async fn multi_accepted(&mut self) -> bool {
            self.harness.files = vec![
                Some(self.first_file.clone()),
                Some(self.second_file.clone()),
                None,
            ];
            self.harness
                .accepted(&UpgradeDiskSpecification, &self.multi)
                .await
        }

        fn given_profile(&mut self, mut profile: QualityProfile) {
            profile.format_items = Vec::new();
            profile.min_format_score = 0;
            self.harness.profile = profile;
        }

        fn given_file_quality(&mut self, quality: QualityModel) {
            self.first_file.quality = quality;
            self.second_file.quality = quality;
        }

        fn given_new_quality(&mut self, quality: QualityModel) {
            self.single.parsed_episode_info.quality = quality;
            self.multi.parsed_episode_info.quality = quality;
        }

        fn given_old_custom_formats(&self, formats: Vec<CustomFormat>) {
            if let Ok(mut f) = self.formats.file.lock() {
                *f = formats;
            }
        }

        fn given_new_custom_formats(&mut self, formats: Vec<CustomFormat>) {
            self.single.custom_formats = formats.clone();
            self.multi.custom_formats = formats;
        }
    }

    fn profile(cutoff: Quality, upgrade_allowed: bool) -> QualityProfile {
        QualityProfile {
            cutoff: cutoff.id,
            items: default_qualities(&[]),
            upgrade_allowed,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_return_true_if_episode_has_no_existing_file() {
        let mut f = fixture();
        f.single
            .episodes
            .iter_mut()
            .for_each(|e| e.episode_file_id = EpisodeFileId::new(0));
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_if_single_episode_doesnt_exist_on_disk() {
        let mut f = fixture();
        f.single.episodes = Vec::new();
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_be_upgradable_if_only_episode_is_upgradable() {
        let mut f = fixture();
        f.first_file.quality = QualityModel::from(Quality::SDTV);
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_be_upgradable_if_both_episodes_are_upgradable() {
        let mut f = fixture();
        f.first_file.quality = QualityModel::from(Quality::SDTV);
        f.second_file.quality = QualityModel::from(Quality::SDTV);
        assert!(f.multi_accepted().await);
    }

    #[tokio::test]
    async fn should_be_not_upgradable_if_both_episodes_are_not_upgradable() {
        assert!(!fixture().multi_accepted().await);
    }

    #[tokio::test]
    async fn should_be_not_upgradable_if_only_first_episodes_is_upgradable() {
        let mut f = fixture();
        f.first_file.quality = QualityModel::from(Quality::SDTV);
        assert!(!f.multi_accepted().await);
    }

    #[tokio::test]
    async fn should_be_not_upgradable_if_only_second_episodes_is_upgradable() {
        let mut f = fixture();
        f.second_file.quality = QualityModel::from(Quality::SDTV);
        assert!(!f.multi_accepted().await);
    }

    #[tokio::test]
    async fn should_not_be_upgradable_if_qualities_are_the_same() {
        let mut f = fixture();
        f.first_file.quality = QualityModel::from(Quality::WEBDL_1080P);
        f.single.parsed_episode_info.quality = QualityModel::from(Quality::WEBDL_1080P);
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_not_be_upgradable_if_revision_downgrade_and_preferred_word_upgrade_if_propers_are_preferred(
    ) {
        let mut f = fixture();
        f.single.custom_format_score = 10;
        f.first_file.quality = QualityModel::new(Quality::WEBDL_1080P, Revision::new(2, 0, false));
        f.single.parsed_episode_info.quality = QualityModel::from(Quality::WEBDL_1080P);
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_current_episode_is_equal_to_cutoff() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::HDTV_720P, 2));
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_current_episode_is_greater_than_cutoff() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::BLURAY_1080P, 2));
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_new_episode_is_proper_but_existing_is_not() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::HDTV_720P, 1));
        f.given_new_quality(qm(Quality::HDTV_720P, 2));
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_cutoff_is_met_and_quality_is_higher() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::HDTV_720P, 2));
        f.given_new_quality(qm(Quality::BLURAY_1080P, 2));
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_quality_cutoff_is_met_and_quality_is_higher_but_language_is_met(
    ) {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::HDTV_720P, 2));
        f.given_new_quality(qm(Quality::BLURAY_1080P, 2));
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_cutoff_is_met_and_quality_is_higher_and_language_is_higher() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::HDTV_720P, 2));
        f.given_new_quality(qm(Quality::BLURAY_1080P, 2));
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_if_cutoff_is_not_met_and_new_quality_is_higher_and_language_is_higher(
    ) {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::SDTV, 2));
        f.given_new_quality(qm(Quality::BLURAY_1080P, 2));
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_if_cutoff_is_not_met_and_language_is_higher() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_720P, true));
        f.given_file_quality(qm(Quality::SDTV, 2));
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_custom_formats_is_met_and_quality_and_format_higher() {
        let mut f = fixture();
        let my_format = custom_format(1, "My Format");
        f.given_profile(profile(Quality::HDTV_720P, true));
        // GetSampleFormatItems("My Format") with no registered formats is empty.
        f.harness.profile.format_items = sample_format_items(&[], &["My Format"]);
        f.given_file_quality(QualityModel::from(Quality::HDTV_720P));
        f.given_new_quality(QualityModel::from(Quality::BLURAY_1080P));
        f.given_old_custom_formats(vec![]);
        f.given_new_custom_formats(vec![my_format]);
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_if_cutoffs_are_met_but_is_a_revision_upgrade() {
        let mut f = fixture();
        f.given_profile(profile(Quality::HDTV_1080P, true));
        f.given_file_quality(qm(Quality::WEBDL_1080P, 1));
        f.given_new_quality(qm(Quality::WEBDL_1080P, 2));
        assert!(f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_quality_profile_does_not_allow_upgrades_but_cutoff_is_set_to_highest_quality(
    ) {
        let mut f = fixture();
        f.given_profile(profile(Quality::RAWHD, false));
        f.given_file_quality(QualityModel::from(Quality::WEBDL_1080P));
        f.given_new_quality(QualityModel::from(Quality::BLURAY_1080P));
        assert!(!f.single_accepted().await);
    }

    fn format_cutoff_profile() -> QualityProfile {
        QualityProfile {
            cutoff: Quality::SDTV.id,
            min_format_score: 0,
            cutoff_format_score: 10000,
            items: default_qualities(&[]),
            upgrade_allowed: false,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_return_false_if_quality_profile_does_not_allow_upgrades_but_format_cutoff_is_above_current_score(
    ) {
        let mut f = fixture();
        let my_format = custom_format(1, "My Format");
        f.given_profile(format_cutoff_profile());
        f.harness.profile.format_items = vec![ProfileFormatItem {
            format: my_format.id,
            score: 50,
        }];
        f.given_file_quality(QualityModel::from(Quality::WEBDL_1080P));
        f.given_new_quality(QualityModel::from(Quality::WEBDL_1080P));
        f.given_old_custom_formats(vec![]);
        f.given_new_custom_formats(vec![my_format]);
        assert!(!f.single_accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_quality_profile_does_not_allow_upgrades_but_format_cutoff_is_above_current_score_and_is_revision_upgrade(
    ) {
        let mut f = fixture();
        let my_format = custom_format(1, "My Format");
        f.harness.settings.config.download_propers_and_repacks = ProperDownloadTypes::DoNotPrefer;
        f.given_profile(format_cutoff_profile());
        f.harness.profile.format_items = vec![ProfileFormatItem {
            format: my_format.id,
            score: 50,
        }];
        f.given_file_quality(qm(Quality::WEBDL_1080P, 1));
        f.given_new_quality(qm(Quality::WEBDL_1080P, 2));
        f.given_old_custom_formats(vec![]);
        f.given_new_custom_formats(vec![my_format]);
        assert!(!f.single_accepted().await);
    }

    fn season_pack(f: &mut Fixture, qualities: &[Option<Quality>]) {
        f.multi.parsed_episode_info.full_season = true;
        f.multi.parsed_episode_info.quality = QualityModel::from(Quality::BLURAY_1080P);
        f.multi.episodes = qualities
            .iter()
            .enumerate()
            .map(|(i, q)| episode_with_file(if q.is_some() { i as i32 + 1 } else { 0 }))
            .collect();
        f.harness.files = qualities
            .iter()
            .map(|q| {
                q.map(|q| EpisodeFile {
                    quality: QualityModel::from(q),
                    ..Default::default()
                })
            })
            .collect();
    }

    #[tokio::test]
    async fn should_reject_season_pack_when_mode_is_all_and_not_all_are_upgradable() {
        let mut f = fixture();
        f.given_profile(profile(Quality::BLURAY_1080P, true));
        f.harness.settings.config.season_pack_upgrade = SeasonPackUpgradeType::All;
        season_pack(&mut f, &[Some(Quality::SDTV), Some(Quality::BLURAY_1080P)]);
        assert!(
            !f.harness
                .accepted(&UpgradeDiskSpecification, &f.multi)
                .await
        );
    }

    #[tokio::test]
    async fn should_reject_for_season_pack_not_meeting_threshold() {
        let mut f = fixture();
        f.given_profile(profile(Quality::BLURAY_1080P, true));
        f.harness.settings.config.season_pack_upgrade = SeasonPackUpgradeType::Threshold;
        f.harness.settings.config.season_pack_upgrade_threshold = 90.0;
        let mut qualities = vec![Some(Quality::SDTV); 7];
        qualities.extend([
            Some(Quality::BLURAY_1080P),
            Some(Quality::BLURAY_1080P),
            None,
        ]);
        season_pack(&mut f, &qualities);
        let decision = f
            .harness
            .run(
                &UpgradeDiskSpecification,
                &f.multi,
                &ReleaseDecisionInformation::default(),
            )
            .await;
        assert!(!decision.accepted());
        assert_eq!(decision.reason(), DownloadRejectionReason::DiskNotUpgrade);
        assert_eq!(
            decision.message(),
            Some("Season pack does not meet the upgrade criteria. Upgradable: 8/10 (80%), Mode: Threshold, Threshold: 90%")
        );
    }

    #[tokio::test]
    async fn should_accept_season_pack_when_mode_is_any_and_at_least_one_upgradable() {
        let mut f = fixture();
        f.given_profile(profile(Quality::BLURAY_1080P, true));
        f.harness.settings.config.season_pack_upgrade = SeasonPackUpgradeType::Any;
        season_pack(&mut f, &[Some(Quality::SDTV), Some(Quality::BLURAY_1080P)]);
        assert!(
            f.harness
                .accepted(&UpgradeDiskSpecification, &f.multi)
                .await
        );
    }
}

// ---- QueueSpecificationFixture ----

mod queue {
    use super::*;
    use sonarr_core::models::CustomFormat;

    struct Fixture {
        harness: Harness,
        formats: std::sync::Arc<MockCustomFormats>,
        series: Series,
        episode: Episode,
        other_series: Series,
        other_episode: Episode,
        remote: RemoteEpisode,
    }

    fn fixture() -> Fixture {
        let mut harness = Harness::new();
        harness.profile = QualityProfile {
            upgrade_allowed: true,
            items: default_qualities(&[]),
            min_format_score: 0,
            ..Default::default()
        };
        let formats = arc(MockCustomFormats::default());
        harness.ports.custom_formats = formats.clone();

        let series = series(1);
        let episode = Episode {
            id: EpisodeId::new(1),
            series_id: series.id,
            season_number: 1,
            episode_number: 1,
            ..Default::default()
        };
        let other_series = crate::common::series(2);
        let other_episode = Episode {
            id: EpisodeId::new(2),
            series_id: other_series.id,
            season_number: 2,
            episode_number: 2,
            ..Default::default()
        };
        let remote = RemoteEpisode {
            series: Some(series.clone()),
            episodes: vec![episode.clone()],
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::from(Quality::DVD),
                languages: vec![Language::SPANISH],
                ..Default::default()
            },
            release: builder_release(),
            ..Default::default()
        };

        Fixture {
            harness,
            formats,
            series,
            episode,
            other_series,
            other_episode,
            remote,
        }
    }

    fn queued(
        series: &Series,
        episodes: Vec<Episode>,
        quality: Quality,
        language: Language,
    ) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series.clone()),
            episodes,
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::from(quality),
                languages: vec![language],
                ..Default::default()
            },
            release: builder_release(),
            ..Default::default()
        }
    }

    impl Fixture {
        fn given_queue(&mut self, remotes: Vec<RemoteEpisode>, state: TrackedDownloadState) {
            self.harness.ports.queue = arc(MockQueue(
                remotes
                    .into_iter()
                    .map(|r| QueueItem {
                        remote_episode: Some(r),
                        tracked_download_state: Some(state),
                        ..Default::default()
                    })
                    .collect(),
            ));
        }

        fn given_queue_formats(&self, formats: Vec<CustomFormat>) {
            if let Ok(mut f) = self.formats.remote.lock() {
                *f = formats;
            }
        }

        async fn accepted(&self) -> bool {
            self.harness
                .accepted(&QueueSpecification, &self.remote)
                .await
        }
    }

    const DOWNLOADING: TrackedDownloadState = TrackedDownloadState::Downloading;

    #[tokio::test]
    async fn should_return_true_when_queue_is_empty() {
        let mut f = fixture();
        f.given_queue(vec![], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_series_doesnt_match() {
        let mut f = fixture();
        let q = queued(
            &f.other_series,
            vec![f.episode.clone()],
            Quality::UNKNOWN,
            Language::UNKNOWN,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_everything_is_the_same() {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::DVD,
            Language::SPANISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_quality_in_queue_is_lower() {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::SDTV,
            Language::SPANISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_quality_in_queue_is_lower_but_language_is_higher() {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::SDTV,
            Language::ENGLISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_episode_doesnt_match() {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.other_episode.clone()],
            Quality::DVD,
            Language::UNKNOWN,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_when_qualities_are_the_same_and_languages_are_the_same_with_higher_custom_format_score(
    ) {
        let mut f = fixture();
        let my_format = custom_format(1, "My Format");
        let low_format = custom_format(2, "Bad Format");
        f.remote.custom_formats = vec![my_format.clone()];
        f.harness.profile.format_items =
            sample_format_items(&[my_format, low_format.clone()], &["My Format"]);
        f.given_queue_formats(vec![low_format.clone()]);
        let mut q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::DVD,
            Language::SPANISH,
        );
        q.custom_formats = vec![low_format];
        f.given_queue(vec![q], DOWNLOADING);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_when_qualities_are_the_same_and_languages_are_the_same() {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::DVD,
            Language::SPANISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_when_quality_in_queue_is_better() {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_matching_multi_episode_is_in_queue() {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.episode.clone(), f.other_episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_multi_episode_has_one_episode_in_queue() {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.remote.episodes.push(f.other_episode.clone());
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_multi_part_episode_is_already_in_queue() {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.episode.clone(), f.other_episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.remote.episodes.push(f.other_episode.clone());
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_multi_part_episode_has_two_episodes_in_queue() {
        let mut f = fixture();
        let q1 = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        let q2 = queued(
            &f.series,
            vec![f.other_episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.remote.episodes.push(f.other_episode.clone());
        f.given_queue(vec![q1, q2], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_quality_in_queue_meets_cutoff() {
        let mut f = fixture();
        f.harness.profile.cutoff = f.remote.parsed_episode_info.quality.quality.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::HDTV_720P,
            Language::SPANISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_when_quality_are_the_same_language_is_better_and_upgrade_allowed_is_false_for_language_profile(
    ) {
        let mut f = fixture();
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::DVD,
            Language::ENGLISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_when_quality_is_better_languages_are_the_same_and_upgrade_allowed_is_false_for_quality_profile(
    ) {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        f.harness.profile.upgrade_allowed = false;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::BLURAY_1080P,
            Language::SPANISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_true_if_everything_is_the_same_for_failed_pending() {
        let mut f = fixture();
        f.harness.profile.cutoff = Quality::BLURAY_1080P.id;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::DVD,
            Language::SPANISH,
        );
        f.given_queue(vec![q], TrackedDownloadState::FailedPending);
        assert!(f.accepted().await);
    }

    #[tokio::test]
    async fn should_return_false_if_same_quality_non_proper_in_queue_and_download_propers_is_do_not_upgrade(
    ) {
        let mut f = fixture();
        f.remote.parsed_episode_info.quality = qm(Quality::HDTV_720P, 2);
        f.harness.profile.cutoff = Quality::HDTV_720P.id;
        f.harness.settings.config.download_propers_and_repacks = ProperDownloadTypes::DoNotUpgrade;
        let q = queued(
            &f.series,
            vec![f.episode.clone()],
            Quality::HDTV_720P,
            Language::ENGLISH,
        );
        f.given_queue(vec![q], DOWNLOADING);
        assert!(!f.accepted().await);
    }
}

// ---- SameEpisodesSpecificationFixture ----

mod same_episodes {
    use super::*;
    use sonarr_core::decision::DecisionPorts;

    fn builder_episodes(file_ids: [i32; 2]) -> Vec<Episode> {
        (0..2)
            .map(|i| Episode {
                id: EpisodeId::new(i + 1),
                series_id: SeriesId::new(i + 1),
                episode_file_id: EpisodeFileId::new(file_ids[i as usize]),
                ..Default::default()
            })
            .collect()
    }

    fn ports(episodes: MockEpisodes) -> DecisionPorts {
        DecisionPorts {
            episodes: arc(episodes),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn should_not_upgrade_when_new_release_contains_less_episodes() {
        let episodes = builder_episodes([1, 1]);
        let ports = ports(MockEpisodes {
            any_file: episodes.clone(),
            ..Default::default()
        });
        assert!(!same_episodes_satisfied(&episodes[..1], &ports)
            .await
            .expect("ok"));
    }

    #[tokio::test]
    async fn should_upgrade_when_new_release_contains_more_episodes() {
        let episodes = builder_episodes([1, 1]);
        let ports = ports(MockEpisodes {
            any_file: episodes[..1].to_vec(),
            ..Default::default()
        });
        assert!(same_episodes_satisfied(&episodes, &ports)
            .await
            .expect("ok"));
    }

    #[tokio::test]
    async fn should_upgrade_when_new_release_contains_the_same_episodes() {
        let episodes = builder_episodes([1, 1]);
        let ports = ports(MockEpisodes {
            any_file: episodes.clone(),
            ..Default::default()
        });
        assert!(same_episodes_satisfied(&episodes, &ports)
            .await
            .expect("ok"));
    }

    #[tokio::test]
    async fn should_upgrade_when_release_contains_the_same_episodes_as_multiple_files() {
        let episodes = builder_episodes([1, 2]);
        let mut mock = MockEpisodes::default();
        mock.by_file
            .insert(EpisodeFileId::new(1), vec![episodes[0].clone()]);
        mock.by_file
            .insert(EpisodeFileId::new(2), vec![episodes[1].clone()]);
        assert!(same_episodes_satisfied(&episodes, &ports(mock))
            .await
            .expect("ok"));
    }

    #[tokio::test]
    async fn grab_specification_rejects_when_file_has_more_episodes() {
        // Not an upstream fixture: the grab wrapper around the check above.
        let episodes = builder_episodes([1, 1]);
        let mut h = Harness::new();
        h.ports.episodes = arc(MockEpisodes {
            any_file: episodes.clone(),
            ..Default::default()
        });
        let remote = RemoteEpisode {
            series: Some(series(1)),
            episodes: episodes[..1].to_vec(),
            ..Default::default()
        };
        let decision = h
            .run(
                &SameEpisodesGrabSpecification,
                &remote,
                &ReleaseDecisionInformation::default(),
            )
            .await;
        assert_eq!(
            decision.reason(),
            DownloadRejectionReason::ExistingFileHasMoreEpisodes
        );
    }
}
