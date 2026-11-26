//! `SeriesStatisticsRepository` (upstream `SeriesStatsTests/SeriesStatisticsFixture`).

mod repo_media_support;

use chrono::{DateTime, Duration, Utc};
use repo_media_support::*;
use sonarr_db::repositories::media::{
    EpisodeFileRepository, EpisodeRepository, EpisodeRow, SeriesRepository,
    SeriesStatisticsRepository,
};

struct Fixture {
    db: sonarr_db::Database,
    series_id: i32,
    episode: EpisodeRow,
}

async fn fixture() -> Fixture {
    let db = db().await;
    let series_id = SeriesRepository::new(db.pool())
        .insert(&series(1, "S"))
        .await
        .unwrap();
    let mut episode = episode(series_id, 1, 1);
    episode.monitored = false;
    episode.air_date_utc = Some(Utc::now() + Duration::days(5));
    Fixture {
        db,
        series_id,
        episode,
    }
}

impl Fixture {
    fn with_file(mut self) -> Self {
        self.episode.episode_file_id = 1;
        self
    }
    fn old(mut self) -> Self {
        self.episode.air_date_utc = Some(Utc::now() - Duration::seconds(10));
        self
    }
    fn monitored(mut self) -> Self {
        self.episode.monitored = true;
        self
    }
    async fn insert_episode(&self) {
        EpisodeRepository::new(self.db.pool())
            .insert(&self.episode)
            .await
            .unwrap();
    }
    async fn insert_file(&self) -> i64 {
        let f = episode_file(self.series_id, 1, 4, "a.mkv");
        EpisodeFileRepository::new(self.db.pool())
            .insert(&f)
            .await
            .unwrap();
        f.size
    }
    async fn stats(&self) -> Vec<sonarr_db::repositories::media::SeasonStatisticsRow> {
        SeriesStatisticsRepository::new(self.db.pool())
            .series_statistics(Utc::now())
            .await
            .unwrap()
    }
}

fn close(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).num_milliseconds().abs() < 1000,
        _ => false,
    }
}

#[tokio::test]
async fn should_get_stats_for_series() {
    let f = fixture().await.monitored();
    f.insert_episode().await;
    let stats = f.stats().await;
    assert_eq!(stats.len(), 1);
    assert!(close(stats[0].next_airing(), f.episode.air_date_utc));
    assert!(stats[0].previous_airing().is_none());
}

#[tokio::test]
async fn should_not_have_next_airing_for_episode_with_file() {
    let f = fixture().await.with_file();
    f.insert_episode().await;
    let stats = f.stats().await;
    assert_eq!(stats.len(), 1);
    assert!(stats[0].next_airing().is_none());
}

#[tokio::test]
async fn should_have_previous_airing_for_old_episode_without_file_monitored() {
    let f = fixture().await.monitored().old();
    f.insert_episode().await;
    let stats = f.stats().await;
    assert!(stats[0].next_airing().is_none());
    assert!(close(stats[0].previous_airing(), f.episode.air_date_utc));
}

#[tokio::test]
async fn should_not_have_previous_airing_for_old_episode_without_file_unmonitored() {
    let f = fixture().await.old();
    f.insert_episode().await;
    let stats = f.stats().await;
    assert!(stats[0].next_airing().is_none());
    assert!(stats[0].previous_airing().is_none());
}

#[tokio::test]
async fn should_not_include_unmonitored_episode_in_episode_count() {
    let f = fixture().await;
    f.insert_episode().await;
    assert_eq!(f.stats().await[0].episode_count, 0);
}

#[tokio::test]
async fn should_include_unmonitored_episode_with_file_in_episode_count() {
    let f = fixture().await.with_file();
    f.insert_episode().await;
    assert_eq!(f.stats().await[0].episode_count, 1);
}

#[tokio::test]
async fn should_have_size_on_disk_of_zero_when_no_episode_file() {
    let f = fixture().await;
    f.insert_episode().await;
    assert_eq!(f.stats().await[0].size_on_disk, 0);
}

#[tokio::test]
async fn should_have_size_on_disk_when_episode_file_exists() {
    let f = fixture().await.with_file();
    f.insert_episode().await;
    let size = f.insert_file().await;
    assert_eq!(f.stats().await[0].size_on_disk, size);
}

#[tokio::test]
async fn should_not_duplicate_size_for_multi_episode_files() {
    let f = fixture().await.with_file();
    f.insert_episode().await;
    let size = f.insert_file().await;
    let mut second = f.episode.clone();
    second.episode_number += 1;
    EpisodeRepository::new(f.db.pool())
        .insert(&second)
        .await
        .unwrap();
    let stats = f.stats().await;
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0].size_on_disk, size);
    assert_eq!(stats[0].total_episode_count, 2);
}

#[tokio::test]
async fn aggregates_counts_release_groups_types_and_qualities_per_season() {
    let db = db().await;
    let pool = db.pool();
    let s = SeriesRepository::new(pool)
        .insert(&series(1, "S"))
        .await
        .unwrap();
    let other = SeriesRepository::new(pool)
        .insert(&series(2, "T"))
        .await
        .unwrap();
    let files = EpisodeFileRepository::new(pool);
    let mut f1 = episode_file(s, 1, 4, "a");
    f1.release_group = Some("GRP".into());
    f1.release_type = 1;
    let mut f2 = episode_file(s, 1, 7, "b");
    f2.release_group = Some("ABC".into());
    f2.release_type = 3;
    let mut f3 = episode_file(s, 1, 4, "c");
    f3.release_group = Some("GRP".into());
    f3.release_type = 1;
    let ids = files.insert_many(&[f1, f2, f3]).await.unwrap();

    let now = utc(2024, 6, 1, 0, 0, 0);
    let episodes = EpisodeRepository::new(pool);
    let mk = |series_id, season, n, file, days: i64, monitored| {
        let mut e = episode(series_id, season, n);
        e.episode_file_id = file;
        e.monitored = monitored;
        e.air_date_utc = Some(now + Duration::days(days));
        e.air_date = Some((now + Duration::days(days)).format("%Y-%m-%d").to_string());
        e
    };
    episodes
        .insert_many(&[
            mk(s, 1, 1, ids[0], -30, true),
            mk(s, 1, 2, ids[1], -20, true),
            mk(s, 1, 3, ids[2], -10, false),
            mk(s, 1, 4, 0, -5, true),
            mk(s, 1, 5, 0, 5, true),
            mk(s, 1, 6, 0, 10, false),
            mk(s, 2, 1, 0, 40, true),
            mk(other, 1, 1, 0, 1, true),
        ])
        .await
        .unwrap();

    let repo = SeriesStatisticsRepository::new(pool);
    let mut stats = repo.series_statistics_for(s, now).await.unwrap();
    stats.sort_by_key(|r| r.season_number);
    assert_eq!(stats.len(), 2);
    let s1 = &stats[0];
    assert_eq!(s1.total_episode_count, 6);
    assert_eq!(s1.episode_file_count, 3);
    assert_eq!(s1.monitored_episode_count, 4);
    assert_eq!(s1.available_episode_count, 4);
    // monitored & aired (E1, E2, E4) or with file (E3)
    assert_eq!(s1.episode_count, 4);
    assert_eq!(s1.size_on_disk, 3_000);
    assert_eq!(s1.release_groups(), ["ABC", "GRP"]);
    assert_eq!(s1.release_types(), [1, 3]);
    assert_eq!(s1.episode_file_qualities(), [4, 7]);
    assert!(close(s1.next_airing(), Some(now + Duration::days(5))));
    assert!(close(s1.previous_airing(), Some(now - Duration::days(5))));
    assert_eq!(s1.last_aired_string.as_deref(), Some("2024-06-11"));
    assert!(close(s1.last_aired(), Some(utc(2024, 6, 11, 0, 0, 0))));

    let s2 = &stats[1];
    assert_eq!(s2.size_on_disk, 0);
    assert!(s2.release_groups().is_empty());
    assert!(s2.episode_file_qualities().is_empty());

    assert_eq!(repo.series_statistics(now).await.unwrap().len(), 3);
}
