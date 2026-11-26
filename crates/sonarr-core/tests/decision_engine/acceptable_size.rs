//! Port of `AcceptableSizeSpecificationFixture`.

use chrono::Duration;
use sonarr_core::decision::specifications::AcceptableSizeSpecification;
use sonarr_core::ids::EpisodeId;
use sonarr_core::models::{
    Episode, ParsedEpisodeInfo, Quality, QualityModel, QualityProfile, QualityProfileQualityItem,
    ReleaseInfo, RemoteEpisode, Revision, Season, Series, SeriesType,
};

use crate::common::{arc, mb, now, Harness, MockEpisodes};

struct Fixture {
    harness: Harness,
    series: Series,
    episodes: Vec<Episode>,
    multi_set: RemoteEpisode,
    multi: RemoteEpisode,
    single: RemoteEpisode,
}

fn item(quality: Quality, min: Option<f64>, max: Option<f64>) -> QualityProfileQualityItem {
    QualityProfileQualityItem {
        quality: Some(quality),
        min_size: min,
        max_size: max,
        ..Default::default()
    }
}

fn builder_episodes(count: i32) -> Vec<Episode> {
    (1..=count)
        .map(|i| Episode {
            id: EpisodeId::new(i),
            episode_number: i,
            season_number: 1,
            runtime: 30,
            air_date_utc: Some(now() + Duration::days(i64::from(i - 1))),
            ..Default::default()
        })
        .collect()
}

fn remote(series: &Series, episodes: Vec<Episode>) -> RemoteEpisode {
    RemoteEpisode {
        series: Some(series.clone()),
        release: ReleaseInfo::default(),
        parsed_episode_info: ParsedEpisodeInfo {
            quality: QualityModel::new(Quality::SDTV, Revision::new(2, 0, false)),
            ..Default::default()
        },
        episodes,
        ..Default::default()
    }
}

impl Fixture {
    fn new() -> Self {
        let series = Series {
            id: 1.into(),
            seasons: vec![
                Season {
                    season_number: 1,
                    ..Default::default()
                },
                Season {
                    season_number: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut harness = Harness::new();
        harness.profile = QualityProfile {
            cutoff: Quality::SDTV.id,
            items: vec![
                item(Quality::SDTV, Some(2.0), Some(10.0)),
                item(Quality::RAWHD, Some(2.0), None),
                QualityProfileQualityItem {
                    name: Some("WEB 720p".to_string()),
                    items: vec![
                        item(Quality::WEBDL_720P, Some(2.0), Some(20.0)),
                        item(Quality::WEBRIP_720P, Some(2.0), Some(20.0)),
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let episodes = builder_episodes(10);
        harness.ports.episodes = arc(MockEpisodes {
            by_season: episodes.clone(),
            ..Default::default()
        });

        let single = remote(
            &series,
            vec![Episode {
                id: EpisodeId::new(1),
                season_number: 1,
                episode_number: 1,
                runtime: 30,
                air_date_utc: Some(now()),
                ..Default::default()
            }],
        );

        Self {
            harness,
            multi_set: remote(&series, builder_episodes(6)),
            multi: remote(&series, builder_episodes(2)),
            single,
            series,
            episodes,
        }
    }

    fn with_size(&mut self, min: Option<f64>, max: Option<f64>) {
        self.harness.profile.items[0].min_size = min;
        self.harness.profile.items[0].max_size = max;
    }

    fn set_series(&mut self, remote: fn(&mut Self) -> &mut RemoteEpisode) {
        let series = self.series.clone();
        remote(self).series = Some(series);
    }

    async fn accepted(&self, remote: &RemoteEpisode) -> bool {
        self.harness
            .accepted(&AcceptableSizeSpecification, remote)
            .await
    }
}

async fn single_episode(runtime: i32, size_mb: i64, expected: bool) {
    let mut f = Fixture::new();
    f.series.runtime = runtime;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(size_mb);
    f.single.episodes[0].id = EpisodeId::new(5);
    f.single.episodes[0].runtime = runtime;
    assert_eq!(f.accepted(&f.single).await, expected, "{runtime} {size_mb}");
}

#[tokio::test]
async fn single_episode_cases() {
    for (runtime, size, expected) in [
        (30, 50, false),
        (30, 250, true),
        (30, 500, false),
        (60, 100, false),
        (60, 500, true),
        (60, 1000, false),
    ] {
        single_episode(runtime, size, expected).await;
    }
}

#[tokio::test]
async fn should_return_expected_result_for_first_episode_of_season() {
    for (runtime, size, expected) in [
        (30, 250, true),
        (30, 1000, false),
        (60, 250, true),
        (60, 2000, false),
    ] {
        let mut f = Fixture::new();
        f.series.runtime = runtime;
        f.set_series(|f| &mut f.single);
        f.single.release.size = mb(size);
        f.single.episodes[0].id = f.episodes[0].id;
        f.single.episodes[0].runtime = f.episodes[0].runtime;
        assert_eq!(f.accepted(&f.single).await, expected, "{runtime} {size}");
    }
}

#[tokio::test]
async fn should_return_expected_result_for_last_episode_of_season() {
    for (runtime, size, expected) in [
        (30, 250, true),
        (30, 1000, false),
        (60, 250, true),
        (60, 2000, false),
    ] {
        let mut f = Fixture::new();
        f.series.runtime = runtime;
        f.set_series(|f| &mut f.single);
        f.single.release.size = mb(size);
        f.single.episodes[0].id = f.episodes[9].id;
        f.single.episodes[0].runtime = f.episodes[0].runtime;
        assert_eq!(f.accepted(&f.single).await, expected, "{runtime} {size}");
    }
}

#[tokio::test]
async fn multi_episode() {
    for (runtime, size, expected) in [
        (30, 50 * 2, false),
        (30, 250 * 2, true),
        (30, 500 * 2, false),
        (60, 100 * 2, false),
        (60, 500 * 2, true),
        (60, 1000 * 2, false),
    ] {
        let mut f = Fixture::new();
        f.series.runtime = runtime;
        f.set_series(|f| &mut f.multi);
        f.multi.release.size = mb(size);
        f.multi
            .episodes
            .iter_mut()
            .for_each(|e| e.runtime = runtime);
        assert_eq!(f.accepted(&f.multi).await, expected, "{runtime} {size}");
    }
}

#[tokio::test]
async fn multiset_episode() {
    for (runtime, size, expected) in [
        (30, 50 * 6, false),
        (30, 250 * 6, true),
        (30, 500 * 6, false),
        (60, 100 * 6, false),
        (60, 500 * 6, true),
        (60, 1000 * 6, false),
    ] {
        let mut f = Fixture::new();
        f.series.runtime = runtime;
        f.set_series(|f| &mut f.multi_set);
        f.multi_set.release.size = mb(size);
        f.multi_set
            .episodes
            .iter_mut()
            .for_each(|e| e.runtime = runtime);
        assert_eq!(f.accepted(&f.multi_set).await, expected, "{runtime} {size}");
    }
}

#[tokio::test]
async fn should_return_true_if_size_is_zero() {
    let mut f = Fixture::new();
    f.with_size(Some(10.0), Some(20.0));
    f.series.runtime = 30;
    f.set_series(|f| &mut f.single);
    f.single.release.size = 0;
    f.single.episodes[0].runtime = 30;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_true_if_unlimited_30_minute() {
    let mut f = Fixture::new();
    f.with_size(Some(2.0), None);
    f.series.runtime = 30;
    f.set_series(|f| &mut f.single);
    f.single.release.size = 18_457_280_000;
    f.single.episodes[0].runtime = 30;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_true_if_unlimited_60_minute() {
    let mut f = Fixture::new();
    f.with_size(Some(2.0), None);
    f.series.runtime = 60;
    f.set_series(|f| &mut f.single);
    f.single.release.size = 36_857_280_000;
    f.single.episodes[0].runtime = 60;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_treat_daily_series_as_single_episode() {
    let mut f = Fixture::new();
    f.series.runtime = 60;
    f.series.series_type = SeriesType::Daily;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(300);
    f.single.episodes[0].runtime = 60;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_use_grouped_quality_limits() {
    let mut f = Fixture::new();
    f.single.parsed_episode_info.quality = QualityModel::from(Quality::WEBDL_720P);
    f.series.runtime = 30;
    f.series.series_type = SeriesType::Daily;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(500);
    f.single.episodes[0].runtime = 30;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_true_if_rawhd() {
    let mut f = Fixture::new();
    f.single.parsed_episode_info.quality = QualityModel::from(Quality::RAWHD);
    f.series.runtime = 45;
    f.series.series_type = SeriesType::Daily;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(8000);
    f.single.episodes[0].runtime = 30;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_true_for_special() {
    let mut f = Fixture::new();
    f.single.parsed_episode_info.special = true;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_false_if_series_runtime_is_zero_and_single_episode_is_not_from_first_season()
{
    let mut f = Fixture::new();
    f.series.runtime = 0;
    f.set_series(|f| &mut f.single);
    f.single.episodes[0].id = EpisodeId::new(5);
    f.single.release.size = mb(200);
    f.single.episodes[0].season_number = 2;
    f.single.episodes[0].runtime = 0;
    assert!(!f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_false_if_series_runtime_is_zero_and_single_episode_aired_more_than_24_hours_after_first_aired_episode(
) {
    let mut f = Fixture::new();
    f.series.runtime = 0;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(200);
    f.single.episodes[0].id = EpisodeId::new(5);
    f.single.episodes[0].season_number = 1;
    f.single.episodes[0].episode_number = 2;
    f.single.episodes[0].air_date_utc = f.episodes[0].air_date_utc.map(|d| d + Duration::days(7));
    f.single.episodes[0].runtime = 0;
    assert!(!f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_true_if_series_runtime_is_zero_and_single_episode_aired_less_than_24_hours_after_first_aired_episode(
) {
    let mut f = Fixture::new();
    f.series.runtime = 0;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(200);
    f.single.episodes[0].id = EpisodeId::new(5);
    f.single.episodes[0].season_number = 1;
    f.single.episodes[0].episode_number = 2;
    f.single.episodes[0].air_date_utc = f.episodes[0].air_date_utc.map(|d| d + Duration::hours(1));
    f.single.episodes[0].runtime = 0;
    assert!(f.accepted(&f.single).await);
}

#[tokio::test]
async fn should_return_false_if_series_runtime_is_zero_and_multi_episode_is_not_from_first_season()
{
    let mut f = Fixture::new();
    f.series.runtime = 0;
    f.set_series(|f| &mut f.multi);
    f.multi.release.size = mb(200);
    f.multi.episodes.iter_mut().for_each(|e| {
        e.season_number = 2;
        e.runtime = 0;
    });
    assert!(!f.accepted(&f.multi).await);
}

#[tokio::test]
async fn should_return_false_if_series_runtime_is_zero_and_multi_episode_aired_more_than_24_hours_after_first_aired_episode(
) {
    let mut f = Fixture::new();
    let air_date = f.episodes[0].air_date_utc.map(|d| d + Duration::days(7));
    f.series.runtime = 0;
    f.set_series(|f| &mut f.multi);
    f.multi.release.size = mb(200);
    f.multi.episodes.iter_mut().for_each(|e| {
        e.season_number = 1;
        e.air_date_utc = air_date;
        e.runtime = 0;
    });
    assert!(!f.accepted(&f.multi).await);
}

#[tokio::test]
async fn should_return_true_if_series_runtime_is_zero_and_multi_episode_aired_less_than_24_hours_after_first_aired_episode(
) {
    let mut f = Fixture::new();
    let air_date = f.episodes[0].air_date_utc.map(|d| d + Duration::hours(1));
    f.series.runtime = 0;
    f.set_series(|f| &mut f.multi);
    f.multi.release.size = mb(200);
    f.multi.episodes.iter_mut().for_each(|e| {
        e.season_number = 1;
        e.air_date_utc = air_date;
        e.runtime = 0;
    });
    assert!(f.accepted(&f.multi).await);
}

#[tokio::test]
async fn should_use_series_runtime_if_episode_runtime_is_not_set() {
    let mut f = Fixture::new();
    let air_date = f.episodes[0].air_date_utc.map(|d| d + Duration::hours(1));
    f.series.runtime = 30;
    f.set_series(|f| &mut f.single);
    f.single.release.size = mb(200);
    f.single.episodes.iter_mut().for_each(|e| {
        e.season_number = 1;
        e.air_date_utc = air_date;
        e.runtime = 0;
    });
    assert!(f.accepted(&f.single).await);
}
