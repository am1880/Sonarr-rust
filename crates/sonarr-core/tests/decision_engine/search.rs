//! Ports of `Search/*Fixture` (`SeriesSpecificationFixture`,
//! `TorrentSeedingSpecificationFixture`, `SeasonMatchSpecificationFixture`,
//! `SingleEpisodeSearchMatchSpecificationTests/AnimeSearchFixture`,
//! `SingleEpisodeSearchMatchSpecificationTests/StandardEpisodeSearch`) and
//! `SingleEpisodeAgeDownloadDecisionFixture` (`SeasonPackOnlySpecification`).

use chrono::Duration;
use sonarr_core::decision::ports::IndexerInfo;
use sonarr_core::decision::specifications::*;
use sonarr_core::decision::{
    DownloadRejectionReason, ReleaseDecisionInformation, SearchCriteria, SearchKind,
};
use sonarr_core::ids::IndexerId;
use sonarr_core::models::{
    DownloadProtocol, Episode, ParsedEpisodeInfo, Quality, QualityModel, ReleaseInfo,
    RemoteEpisode, Revision, Season, Series, SeriesType,
};

use crate::common::{arc, now, series, Harness, MockIndexers};

fn search(criteria: SearchCriteria) -> ReleaseDecisionInformation {
    ReleaseDecisionInformation::search(criteria)
}

// ---- SeriesSpecificationFixture ----

mod series_specification {
    use super::*;

    async fn check(criteria_series: Series) -> bool {
        let remote = RemoteEpisode {
            series: Some(series(1)),
            ..Default::default()
        };
        let mut criteria = SearchCriteria::single_episode(0, 0);
        criteria.series = criteria_series;
        Harness::new()
            .accepted_with(&SeriesSpecification, &remote, &search(criteria))
            .await
    }

    #[tokio::test]
    async fn should_return_false_if_series_doesnt_match() {
        assert!(!check(series(2)).await);
    }

    #[tokio::test]
    async fn should_return_true_when_series_ids_match() {
        assert!(check(series(1)).await);
    }
}

// ---- TorrentSeedingSpecificationFixture ----

mod torrent_seeding {
    use super::*;

    fn remote(seeders: Option<i32>) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series(1)),
            release: ReleaseInfo {
                indexer_id: IndexerId::new(1),
                title: "Series.Title.S01.720p.BluRay.X264-RlsGrp".to_string(),
                // Upstream: a `TorrentInfo` release.
                download_protocol: DownloadProtocol::Torrent,
                seeders,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn harness(indexer_exists: bool) -> Harness {
        let mut h = Harness::new();
        let mut indexers = MockIndexers::default();
        if indexer_exists {
            indexers.indexers.insert(
                IndexerId::new(1),
                IndexerInfo {
                    id: IndexerId::new(1),
                    minimum_seeders: Some(5),
                    ..Default::default()
                },
            );
        }
        h.ports.indexers = arc(indexers);
        h
    }

    #[tokio::test]
    async fn should_return_true_if_not_torrent() {
        let mut r = remote(Some(0));
        r.release.download_protocol = DownloadProtocol::Unknown;
        r.release.seeders = None;
        assert!(
            harness(true)
                .accepted(&TorrentSeedingSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_indexer_not_specified() {
        let mut r = remote(Some(0));
        r.release.indexer_id = IndexerId::new(0);
        assert!(
            harness(true)
                .accepted(&TorrentSeedingSpecification, &r)
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_indexer_no_longer_exists() {
        assert!(
            harness(false)
                .accepted(&TorrentSeedingSpecification, &remote(Some(0)))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_seeds_unknown() {
        assert!(
            harness(true)
                .accepted(&TorrentSeedingSpecification, &remote(None))
                .await
        );
    }

    #[tokio::test]
    async fn should_return_true_if_seeds_above_or_equal_to_limit() {
        for seeders in [5, 6] {
            assert!(
                harness(true)
                    .accepted(&TorrentSeedingSpecification, &remote(Some(seeders)))
                    .await,
                "{seeders}"
            );
        }
    }

    #[tokio::test]
    async fn should_return_false_if_seeds_belove_limit() {
        for seeders in [0, 4] {
            assert!(
                !harness(true)
                    .accepted(&TorrentSeedingSpecification, &remote(Some(seeders)))
                    .await,
                "{seeders}"
            );
        }
    }
}

// ---- SeasonMatchSpecificationFixture ----

mod season_match {
    use super::*;

    async fn check(season_numbers: Vec<i32>, searched: i32) -> bool {
        let remote = RemoteEpisode {
            parsed_episode_info: ParsedEpisodeInfo {
                season_numbers,
                ..Default::default()
            },
            ..Default::default()
        };
        Harness::new()
            .accepted_with(
                &SeasonMatchSpecification,
                &remote,
                &search(SearchCriteria::season(searched)),
            )
            .await
    }

    #[tokio::test]
    async fn should_return_true_if_season_matches() {
        assert!(check(vec![5], 5).await);
    }

    #[tokio::test]
    async fn should_return_false_if_season_does_not_match() {
        assert!(!check(vec![5], 10).await);
    }

    #[tokio::test]
    async fn should_return_true_if_searched_season_is_within_multi_season_pack_range() {
        assert!(check(vec![1, 2, 3, 4, 5], 3).await);
    }

    #[tokio::test]
    async fn should_return_false_if_searched_season_is_outside_multi_season_pack_range() {
        assert!(!check(vec![1, 2, 3, 4, 5], 7).await);
    }
}

// ---- SingleEpisodeSearchMatchSpecificationTests/AnimeSearchFixture ----

mod anime_search {
    use super::*;

    async fn check(full_season: bool, is_season_search: bool) -> bool {
        let remote = RemoteEpisode {
            parsed_episode_info: ParsedEpisodeInfo {
                full_season,
                ..Default::default()
            },
            ..Default::default()
        };
        let criteria = SearchCriteria::anime_episode(0, 0, 0, is_season_search);
        Harness::new()
            .accepted_with(
                &SingleEpisodeSearchMatchSpecification,
                &remote,
                &search(criteria),
            )
            .await
    }

    #[tokio::test]
    async fn should_return_false_if_full_season_result_for_single_episode_search() {
        assert!(!check(true, false).await);
    }

    #[tokio::test]
    async fn should_return_true_if_not_a_full_season_result() {
        assert!(check(false, false).await);
    }

    #[tokio::test]
    async fn should_return_true_if_full_season_result_for_full_season_search() {
        assert!(check(true, true).await);
    }
}

// ---- SingleEpisodeSearchMatchSpecificationTests/StandardEpisodeSearch ----

mod standard_episode_search {
    use super::*;
    use sonarr_core::decision::DownloadSpecDecision;

    struct Fixture {
        remote: RemoteEpisode,
        season_number: i32,
        episode_number: i32,
    }

    fn fixture() -> Fixture {
        Fixture {
            remote: RemoteEpisode {
                parsed_episode_info: ParsedEpisodeInfo {
                    season_numbers: vec![5],
                    episode_numbers: vec![1],
                    ..Default::default()
                },
                mapped_season_number: Some(5),
                ..Default::default()
            },
            season_number: 5,
            episode_number: 1,
        }
    }

    impl Fixture {
        async fn run(&self) -> DownloadSpecDecision {
            let criteria = SearchCriteria::new(SearchKind::SingleEpisode {
                season_number: self.season_number,
                episode_number: self.episode_number,
            });
            Harness::new()
                .run(
                    &SingleEpisodeSearchMatchSpecification,
                    &self.remote,
                    &search(criteria),
                )
                .await
        }
    }

    #[tokio::test]
    async fn should_return_false_if_season_does_not_match() {
        let mut f = fixture();
        f.remote.parsed_episode_info.season_numbers = vec![10];
        f.remote.mapped_season_number = Some(10);
        assert!(!f.run().await.accepted());
    }

    #[tokio::test]
    async fn should_return_true_if_season_matches_after_scenemapping() {
        let mut f = fixture();
        f.remote.parsed_episode_info.season_numbers = vec![10];
        f.remote.mapped_season_number = Some(5); // 10 -> 5 mapping
        f.season_number = 10; // searching by tvdb 5 = 10 scene
        assert!(f.run().await.accepted());
    }

    #[tokio::test]
    async fn should_return_false_if_season_does_not_match_after_scenemapping() {
        let mut f = fixture();
        f.remote.parsed_episode_info.season_numbers = vec![10];
        f.remote.mapped_season_number = Some(6); // 9 -> 5 mapping
        f.season_number = 9; // searching by tvdb 5 = 9 scene
        assert!(!f.run().await.accepted());
    }

    #[tokio::test]
    async fn should_return_false_if_full_season_result_for_single_episode_search() {
        let mut f = fixture();
        f.remote.parsed_episode_info.episode_numbers = Vec::new();
        assert!(!f.run().await.accepted());
    }

    #[tokio::test]
    async fn should_return_false_if_episode_number_does_not_match_search_criteria() {
        let mut f = fixture();
        f.remote.parsed_episode_info.episode_numbers = vec![2];
        assert!(!f.run().await.accepted());
    }

    #[tokio::test]
    async fn should_return_true_if_full_season_result_for_full_season_search() {
        assert!(fixture().run().await.accepted());
    }

    #[tokio::test]
    async fn should_reject_as_full_season_if_searched_season_is_within_multi_season_pack_range() {
        let mut f = fixture();
        f.remote.parsed_episode_info.season_numbers = vec![1, 2, 3, 4, 5];
        f.remote.parsed_episode_info.episode_numbers = Vec::new();
        f.remote.parsed_episode_info.full_season = true;
        f.season_number = 3;
        let decision = f.run().await;
        assert!(!decision.accepted());
        assert_eq!(decision.reason(), DownloadRejectionReason::FullSeason);
    }

    #[tokio::test]
    async fn should_reject_as_wrong_season_if_searched_season_is_outside_multi_season_pack_range() {
        let mut f = fixture();
        f.remote.parsed_episode_info.season_numbers = vec![1, 2, 3, 4, 5];
        f.remote.parsed_episode_info.episode_numbers = Vec::new();
        f.remote.parsed_episode_info.full_season = true;
        f.season_number = 7;
        let decision = f.run().await;
        assert!(!decision.accepted());
        assert_eq!(decision.reason(), DownloadRejectionReason::WrongSeason);
    }
}

// ---- SingleEpisodeAgeDownloadDecisionFixture ----

mod single_episode_age {
    use super::*;

    fn stub(number: i32, age_days: i64) -> Episode {
        Episode {
            season_number: 1,
            episode_number: number,
            air_date_utc: Some(now() - Duration::days(age_days)),
            ..Default::default()
        }
    }

    fn episodes() -> Vec<Episode> {
        vec![stub(1, 400), stub(2, 370), stub(3, 340), stub(4, 310)]
    }

    fn series_standard() -> Series {
        Series {
            seasons: vec![Season {
                season_number: 1,
                ..Default::default()
            }],
            series_type: SeriesType::Standard,
            ..series(1)
        }
    }

    fn info() -> ReleaseDecisionInformation {
        let mut criteria = SearchCriteria::season(1);
        criteria.episodes = episodes();
        search(criteria)
    }

    fn remote(full_season: bool, episodes: Vec<Episode>, max_age: i32) -> RemoteEpisode {
        RemoteEpisode {
            series: Some(series_standard()),
            release: ReleaseInfo {
                season_search_maximum_single_episode_age: max_age,
                ..Default::default()
            },
            parsed_episode_info: ParsedEpisodeInfo {
                quality: QualityModel::new(Quality::SDTV, Revision::new(2, 0, false)),
                full_season,
                ..Default::default()
            },
            episodes,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn single_episode_release() {
        for (episode, max_age, expected) in [
            (1, 200, false),
            (4, 200, false),
            (1, 600, true),
            (1, 365, true),
            (4, 365, true),
            (1, 0, true),
        ] {
            let selected: Vec<Episode> = episodes()
                .into_iter()
                .filter(|e| e.episode_number == episode)
                .collect();
            let r = remote(false, selected, max_age);
            assert_eq!(
                Harness::new()
                    .accepted_with(&SeasonPackOnlySpecification, &r, &info())
                    .await,
                expected,
                "{episode} {max_age}"
            );
        }
    }

    // should always accept all season packs
    #[tokio::test]
    async fn multi_episode_release() {
        for max_age in [200, 600, 365, 0] {
            let r = remote(true, episodes(), max_age);
            assert!(
                Harness::new()
                    .accepted_with(&SeasonPackOnlySpecification, &r, &info())
                    .await,
                "{max_age}"
            );
        }
    }
}
