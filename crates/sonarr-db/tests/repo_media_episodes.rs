//! `Episodes` and `EpisodeFiles` repositories, porting upstream's
//! `TvTests/EpisodeRepositoryTests/*` and `MediaFileRepositoryFixture`.

mod repo_media_support;

use std::collections::{BTreeSet, HashMap};

use chrono::{Duration, Utc};
use repo_media_support::*;
use sonarr_db::encoding::Json;
use sonarr_db::repositories::media::{
    CutoffUnmetFilter, EpisodeFileRepository, EpisodeRepository, EpisodeRow, MissingFilter,
    MonitorSelection, MonitoredFilter, PagingSpec, QualitiesBelowCutoff, QualityModel,
    SeriesRepository, SortDirection,
};

// Quality ids (Qualities/Quality.cs).
const SDTV: i32 = 1;
const HDTV720P: i32 = 4;
const WEBDL480P: i32 = 8;
const RAWHD: i32 = 10;

#[tokio::test]
async fn episode_crud_round_trip() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let mut e = episode(1, 2, 3);
    e.air_date_utc = Some(utc(2024, 3, 4, 1, 0, 0) + Duration::nanoseconds(123_456_700));
    e.air_date = Some("2024-03-03".into());
    e.absolute_episode_number = Some(15);
    e.ratings = Some(serde_json::json!({"votes": 12, "value": 8.5}));
    e.images =
        Some(serde_json::json!([{"coverType": "screenshot", "remoteUrl": "http://x/y.jpg"}]));
    e.finale_type = Some("season".into());
    e.unverified_scene_numbering = true;
    e.tvdb_id = 99;
    e.id = repo.insert(&e).await.unwrap();
    assert_eq!(repo.get(e.id).await.unwrap(), e);
}

// ---- FindEpisodeFixture ---------------------------------------------------

async fn given_find_fixture(repo: &EpisodeRepository) -> (EpisodeRow, EpisodeRow) {
    let mut e1 = episode(1, 1, 3);
    e1.scene_season_number = Some(2);
    e1.absolute_episode_number = Some(3);
    e1.scene_episode_number = Some(4);
    let mut e2 = episode(1, 1, 4);
    e2.scene_season_number = Some(2);
    e2.scene_episode_number = Some(4);
    e1.id = repo.insert(&e1).await.unwrap();
    (e1, e2)
}

#[tokio::test]
async fn should_find_episode_by_scene_numbering() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let (e1, _) = given_find_fixture(&repo).await;
    let found = repo.find_by_scene_numbering(1, 2, 4).await.unwrap();
    assert_eq!(found[0].id, e1.id);
}

#[tokio::test]
async fn should_find_episode_by_standard_numbering() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let (e1, _) = given_find_fixture(&repo).await;
    assert_eq!(
        repo.find_by_number(1, 1, 3).await.unwrap().unwrap().id,
        e1.id
    );
}

#[tokio::test]
async fn should_not_find_episode_that_does_not_exist() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    given_find_fixture(&repo).await;
    assert!(repo.find_by_number(1, 2, 1).await.unwrap().is_none());
}

#[tokio::test]
async fn should_find_episode_by_absolute_numbering() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let (e1, _) = given_find_fixture(&repo).await;
    assert_eq!(
        repo.find_by_absolute_number(1, 3)
            .await
            .unwrap()
            .unwrap()
            .id,
        e1.id
    );
}

#[tokio::test]
async fn should_return_multiple_episode_if_multiple_match_by_scene_numbering() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let (_, e2) = given_find_fixture(&repo).await;
    repo.insert(&e2).await.unwrap();
    assert_eq!(
        repo.find_by_scene_numbering(1, 2, 4).await.unwrap().len(),
        2
    );
    // `Find(series, season, episode)` uses SingleOrDefault.
    let mut dup = episode(1, 1, 3);
    dup.title = Some("dup".into());
    repo.insert(&dup).await.unwrap();
    assert!(repo.find_by_number(1, 1, 3).await.is_err());
}

#[tokio::test]
async fn simple_episode_queries() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let mut a = episode(1, 1, 1);
    a.air_date = Some("2020-01-01".into());
    a.scene_season_number = Some(5);
    a.scene_absolute_episode_number = Some(77);
    a.episode_file_id = 10;
    let b = episode(1, 2, 1);
    let c = episode(2, 1, 1);
    repo.insert_many(&[a, b, c]).await.unwrap();

    assert_eq!(repo.get_episodes(1).await.unwrap().len(), 2);
    assert_eq!(repo.get_episodes_by_season(1, 2).await.unwrap().len(), 1);
    assert_eq!(
        repo.get_episodes_by_series_ids(&[1, 2])
            .await
            .unwrap()
            .len(),
        3
    );
    assert!(repo
        .get_episodes_by_series_ids(&[])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        repo.get_episodes_by_scene_season(1, 5).await.unwrap().len(),
        1
    );
    assert_eq!(
        repo.find_by_scene_absolute_number(1, 77)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        repo.find_by_air_date(1, "2020-01-01").await.unwrap().len(),
        1
    );
    assert!(repo
        .find_by_air_date(2, "2020-01-01")
        .await
        .unwrap()
        .is_empty());
    // EpisodesRepositoryReadFixture.should_get_episodes_by_file
    assert_eq!(repo.get_episodes_by_file_id(10).await.unwrap().len(), 1);
}

// ---- EpisodesWithFilesFixture ---------------------------------------------

#[tokio::test]
async fn episodes_with_files() {
    let db = db().await;
    let pool = db.pool();
    let repo = EpisodeRepository::new(pool);
    let files = EpisodeFileRepository::new(pool);
    let f1 = files
        .insert(&episode_file(1, 1, HDTV720P, "a.mkv"))
        .await
        .unwrap();
    let f2 = files
        .insert(&episode_file(2, 1, HDTV720P, "b.mkv"))
        .await
        .unwrap();
    let mut with_file = episode(1, 1, 1);
    with_file.episode_file_id = f1;
    let without = episode(1, 1, 2);
    let mut other_series = episode(2, 1, 1);
    other_series.episode_file_id = f2;
    repo.insert_many(&[with_file, without, other_series])
        .await
        .unwrap();

    let found = repo.episodes_with_files(1).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.episode_file_id, f1);
    assert_eq!(found[0].1.id, f1);
    assert_eq!(found[0].1.relative_path.as_deref(), Some("a.mkv"));
}

// ---- EpisodesBetweenDatesFixture ------------------------------------------

#[tokio::test]
async fn episodes_between_dates() {
    let db = db().await;
    let pool = db.pool();
    let series_repo = SeriesRepository::new(pool);
    let monitored = series_repo.insert(&series(1, "Mon")).await.unwrap();
    let mut s = series(2, "Unmon");
    s.monitored = false;
    let unmonitored = series_repo.insert(&s).await.unwrap();

    let repo = EpisodeRepository::new(pool);
    let at = |series_id, season, n, days: i64, mon: bool| {
        let mut e = episode(series_id, season, n);
        e.air_date_utc = Some(utc(2024, 6, 15, 12, 0, 0) + Duration::days(days));
        e.monitored = mon;
        e
    };
    repo.insert_many(&[
        at(monitored, 1, 1, 0, true),
        at(monitored, 1, 2, 1, false),
        at(monitored, 0, 1, 0, true),
        at(monitored, 1, 3, 30, true),
        at(unmonitored, 1, 1, 0, true),
        at(99, 1, 1, 0, true), // orphan: no series row
    ])
    .await
    .unwrap();
    let start = utc(2024, 6, 14, 0, 0, 0);
    let end = utc(2024, 6, 20, 0, 0, 0);

    let strict = repo
        .episodes_between_dates(start, end, false, false)
        .await
        .unwrap();
    assert_eq!(strict.len(), 1);
    let all = repo
        .episodes_between_dates(start, end, true, true)
        .await
        .unwrap();
    assert_eq!(all.len(), 4);
    let with_specials = repo
        .episodes_between_dates(start, end, false, true)
        .await
        .unwrap();
    assert_eq!(with_specials.len(), 2);
}

// ---- EpisodesWithoutFilesFixture ------------------------------------------

struct MissingFixture {
    repo: EpisodeRepository,
    monitored_series: i32,
    unmonitored_series: i32,
    _db: sonarr_db::Database,
}

async fn missing_fixture() -> MissingFixture {
    let db = db().await;
    let pool = db.pool().clone();
    let series_repo = SeriesRepository::new(&pool);
    let mut m = series(1, "Monitored");
    m.tags = Json(BTreeSet::from([10, 20]));
    let mut u = series(2, "Unmonitored");
    u.monitored = false;
    u.tags = Json(BTreeSet::from([30]));
    let monitored_series = series_repo.insert(&m).await.unwrap();
    let unmonitored_series = series_repo.insert(&u).await.unwrap();

    let repo = EpisodeRepository::new(&pool);
    let now = Utc::now();
    let build = |series_id: i32| -> Vec<EpisodeRow> {
        // 3 episodes: first unmonitored, last is a special
        (1..=3)
            .map(|i| {
                let mut e = episode(series_id, if i == 3 { 0 } else { 1 }, i);
                e.air_date_utc = Some(now - Duration::days(5));
                e.monitored = i != 1;
                e
            })
            .collect()
    };
    repo.insert_many(&build(monitored_series)).await.unwrap();
    repo.insert_many(&build(unmonitored_series)).await.unwrap();
    let mut unaired = episode(monitored_series, 1, 10);
    unaired.air_date_utc = Some(now + Duration::days(5));
    repo.insert(&unaired).await.unwrap();

    MissingFixture {
        repo,
        monitored_series,
        unmonitored_series,
        _db: db,
    }
}

fn air_date_spec() -> PagingSpec {
    PagingSpec::new(1, 10, "AirDate", SortDirection::Ascending)
}

fn monitored_missing(tags: Vec<i32>) -> MissingFilter {
    MissingFilter {
        monitored: MonitoredFilter::Monitored,
        include_specials: false,
        series_tags: tags,
    }
}

#[tokio::test]
async fn missing_should_get_monitored_episodes() {
    let f = missing_fixture().await;
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &monitored_missing(vec![]), Utc::now())
        .await
        .unwrap();
    assert_eq!(page.records.len(), 1);
    assert!(page
        .records
        .iter()
        .all(|r| r.episode.monitored && r.series.monitored));
    assert!(page
        .records
        .iter()
        .all(|r| r.episode.series_id != f.unmonitored_series));
    assert_eq!(page.sort_key, "Episodes.AirDate");
}

#[tokio::test]
async fn missing_should_not_return_unaired() {
    let f = missing_fixture().await;
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &MissingFilter::default(), Utc::now())
        .await
        .unwrap();
    assert_eq!(page.total_records, 4);
}

#[tokio::test]
async fn missing_should_include_specials_when_asked() {
    let f = missing_fixture().await;
    let filter = MissingFilter {
        include_specials: true,
        ..MissingFilter::default()
    };
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &filter, Utc::now())
        .await
        .unwrap();
    assert_eq!(page.total_records, 6);
}

#[tokio::test]
async fn missing_should_not_return_episodes_on_air() {
    let f = missing_fixture().await;
    let mut on_air = episode(f.monitored_series, 1, 20);
    on_air.air_date_utc = Some(Utc::now() - Duration::minutes(15));
    let id = f.repo.insert(&on_air).await.unwrap();
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &MissingFilter::default(), Utc::now())
        .await
        .unwrap();
    assert_eq!(page.total_records, 4);
    assert!(page.records.iter().all(|r| r.episode.id != id));
}

#[tokio::test]
async fn missing_should_filter_by_series_tags() {
    let f = missing_fixture().await;
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &monitored_missing(vec![10]), Utc::now())
        .await
        .unwrap();
    assert!(!page.records.is_empty());
    assert!(page
        .records
        .iter()
        .all(|r| r.episode.series_id == f.monitored_series));

    let filter = MissingFilter {
        monitored: MonitoredFilter::Unmonitored,
        include_specials: false,
        series_tags: vec![30],
    };
    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &filter, Utc::now())
        .await
        .unwrap();
    assert!(!page.records.is_empty());
    assert!(page
        .records
        .iter()
        .all(|r| r.episode.series_id == f.unmonitored_series));

    let page = f
        .repo
        .episodes_without_files(&air_date_spec(), &monitored_missing(vec![9999]), Utc::now())
        .await
        .unwrap();
    assert!(page.records.is_empty());
}

#[tokio::test]
async fn missing_paging_and_series_sort() {
    let f = missing_fixture().await;
    let spec = PagingSpec::new(2, 3, "series.sortTitle", SortDirection::Descending);
    let page = f
        .repo
        .episodes_without_files(&spec, &MissingFilter::default(), Utc::now())
        .await
        .unwrap();
    assert_eq!(page.total_records, 4);
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.sort_key, "Series.SortTitle");
    // descending by sort title: "unmonitored" rows first, so page 2 holds a "monitored" one
    assert_eq!(page.records[0].episode.series_id, f.monitored_series);
}

// ---- EpisodesWhereCutoffUnmetFixture --------------------------------------

struct CutoffFixture {
    repo: EpisodeRepository,
    files: EpisodeFileRepository,
    monitored_series: i32,
    file_ids: HashMap<&'static str, i32>,
    _db: sonarr_db::Database,
}

async fn cutoff_fixture() -> CutoffFixture {
    let db = db().await;
    let pool = db.pool().clone();
    let series_repo = SeriesRepository::new(&pool);
    let mut m = series(1, "Monitored");
    m.quality_profile_id = 1;
    m.tags = Json(BTreeSet::from([10, 20]));
    let mut u = series(2, "Unmonitored");
    u.monitored = false;
    u.quality_profile_id = 1;
    u.tags = Json(BTreeSet::from([30]));
    let monitored_series = series_repo.insert(&m).await.unwrap();
    let unmonitored_series = series_repo.insert(&u).await.unwrap();

    let files = EpisodeFileRepository::new(&pool);
    let mut file_ids = HashMap::new();
    for (name, quality, language) in [
        ("met_unmet", WEBDL480P, 1),
        ("met_met", WEBDL480P, 3),
        ("met_exceed", WEBDL480P, 2),
        ("unmet_unmet", SDTV, 1),
        ("unmet_met", SDTV, 3),
        ("unmet_exceed", SDTV, 2),
        ("raw_unmet", RAWHD, 1),
        ("raw_met", RAWHD, 3),
        ("raw_exceed", RAWHD, 2),
    ] {
        let mut f = episode_file(0, 1, quality, name);
        f.languages = Json(vec![language]);
        file_ids.insert(name, files.insert(&f).await.unwrap());
    }

    let repo = EpisodeRepository::new(&pool);
    let aired = Utc::now() - Duration::days(5);
    let mk = |series_id, n, monitored, file: &str, season| {
        let mut e = episode(series_id, season, n);
        e.air_date_utc = Some(aired);
        e.monitored = monitored;
        e.episode_file_id = file_ids[file];
        e
    };
    repo.insert_many(&[
        mk(monitored_series, 1, false, "met_met", 1),
        mk(monitored_series, 2, true, "raw_exceed", 1),
        mk(monitored_series, 3, true, "unmet_unmet", 1),
        mk(monitored_series, 4, true, "unmet_unmet", 0),
        mk(unmonitored_series, 1, false, "met_met", 1),
        mk(unmonitored_series, 2, true, "raw_unmet", 1),
        mk(unmonitored_series, 3, true, "raw_unmet", 0),
    ])
    .await
    .unwrap();

    CutoffFixture {
        repo,
        files,
        monitored_series,
        file_ids,
        _db: db,
    }
}

fn below_cutoff() -> Vec<QualitiesBelowCutoff> {
    vec![QualitiesBelowCutoff {
        profile_id: 1,
        quality_ids: vec![SDTV],
    }]
}

fn monitored_cutoff() -> CutoffUnmetFilter {
    CutoffUnmetFilter {
        monitored: MonitoredFilter::Monitored,
        ..CutoffUnmetFilter::default()
    }
}

#[tokio::test]
async fn cutoff_should_include_episodes_where_cutoff_has_not_been_met() {
    let f = cutoff_fixture().await;
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &monitored_cutoff())
        .await
        .unwrap();
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.total_records, 1);
    let r = &page.records[0];
    assert_eq!(r.episode_file.as_ref().unwrap().quality.0.quality, SDTV);
    assert!(r.episode.monitored);
    assert!(r.series.monitored);
}

#[tokio::test]
async fn cutoff_should_contain_unaired_episodes_if_file_does_not_meet_cutoff() {
    let f = cutoff_fixture().await;
    let mut unaired = episode(f.monitored_series, 1, 9);
    unaired.air_date_utc = Some(Utc::now() + Duration::days(5));
    unaired.episode_file_id = f.file_ids["unmet_unmet"];
    f.repo.insert(&unaired).await.unwrap();
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &monitored_cutoff())
        .await
        .unwrap();
    assert_eq!(page.records.len(), 2);
    assert!(page.records.iter().all(|r| r.series.monitored));
}

#[tokio::test]
async fn cutoff_should_filter_by_series_tags_and_quality() {
    let f = cutoff_fixture().await;
    let filter = CutoffUnmetFilter {
        series_tags: vec![10],
        ..monitored_cutoff()
    };
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &filter)
        .await
        .unwrap();
    assert!(!page.records.is_empty());
    assert!(page
        .records
        .iter()
        .all(|r| r.episode.series_id == f.monitored_series));

    let filter = CutoffUnmetFilter {
        qualities: vec![SDTV],
        ..monitored_cutoff()
    };
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &filter)
        .await
        .unwrap();
    assert!(!page.records.is_empty());
    assert!(page
        .records
        .iter()
        .all(|r| r.episode_file.as_ref().unwrap().quality.0.quality == SDTV));

    let filter = CutoffUnmetFilter {
        qualities: vec![HDTV720P],
        ..monitored_cutoff()
    };
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &filter)
        .await
        .unwrap();
    assert_eq!(page.total_records, 0);
}

#[tokio::test]
async fn cutoff_should_ignore_empty_filter_arrays_and_handle_no_cutoffs() {
    let f = cutoff_fixture().await;
    let with_empty = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &monitored_cutoff())
        .await
        .unwrap();
    let unfiltered = f
        .repo
        .episodes_where_cutoff_unmet(
            &air_date_spec(),
            &below_cutoff(),
            &CutoffUnmetFilter::default(),
        )
        .await
        .unwrap();
    assert_eq!(with_empty.total_records, 1);
    // without the monitored filter: monitored series S1E3 and S1E? (special excluded)
    assert_eq!(unfiltered.total_records, 1);
    let with_specials = CutoffUnmetFilter {
        include_specials: true,
        ..CutoffUnmetFilter::default()
    };
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &below_cutoff(), &with_specials)
        .await
        .unwrap();
    assert_eq!(page.total_records, 2);

    let none = f
        .repo
        .episodes_where_cutoff_unmet(&air_date_spec(), &[], &monitored_cutoff())
        .await
        .unwrap();
    assert_eq!(none.total_records, 0);
    assert!(none.records.is_empty());
}

#[tokio::test]
async fn cutoff_sort_by_quality_uses_profile_ranks() {
    let f = cutoff_fixture().await;
    // RAWHD below cutoff too, so two qualities are in play.
    let below = vec![QualitiesBelowCutoff {
        profile_id: 1,
        quality_ids: vec![SDTV, RAWHD],
    }];
    for (quality, score) in [(SDTV, 1), (RAWHD, 5)] {
        sqlx::query(
            "INSERT INTO \"QualityProfileQualityRanks\" (\"ProfileId\", \"QualityId\", \"Score\") VALUES (1, ?, ?)",
        )
        .bind(quality)
        .bind(score)
        .execute(f.repo.pool())
        .await
        .unwrap();
    }
    let filter = CutoffUnmetFilter {
        include_specials: true,
        ..CutoffUnmetFilter::default()
    };
    let spec = PagingSpec::new(1, 10, "quality", SortDirection::Descending);
    let page = f
        .repo
        .episodes_where_cutoff_unmet(&spec, &below, &filter)
        .await
        .unwrap();
    assert_eq!(page.total_records, 5);
    let qualities: Vec<i32> = page
        .records
        .iter()
        .map(|r| r.episode_file.as_ref().unwrap().quality.0.quality)
        .collect();
    assert_eq!(qualities, [RAWHD, RAWHD, RAWHD, SDTV, SDTV]);
    assert!(f.files.count().await.unwrap() > 0);
}

// ---- SetEpisodeMonitoredBySeriesFixture -----------------------------------

struct MonitorFixture {
    repo: EpisodeRepository,
    series_id: i32,
    _db: sonarr_db::Database,
}

impl MonitorFixture {
    async fn new() -> Self {
        let db = db().await;
        let repo = EpisodeRepository::new(db.pool());
        let series_id = SeriesRepository::new(db.pool())
            .insert(&series(1, "S"))
            .await
            .unwrap();
        MonitorFixture {
            repo,
            series_id,
            _db: db,
        }
    }

    async fn given(
        &self,
        season: i32,
        n: i32,
        has_file: bool,
        days: Option<i64>,
        mon: bool,
    ) -> i32 {
        let mut e = episode(self.series_id, season, n);
        e.episode_file_id = i32::from(has_file);
        e.air_date_utc = days.map(|d| Utc::now() + Duration::days(d));
        e.monitored = mon;
        self.repo.insert(&e).await.unwrap()
    }

    async fn set(&self, m: MonitorSelection, first: i32, last: i32) -> Vec<i32> {
        self.repo
            .set_monitored_for_series(self.series_id, m, first, last, Utc::now())
            .await
            .unwrap()
    }

    async fn monitored(&self) -> HashMap<i32, bool> {
        self.repo
            .get_episodes(self.series_id)
            .await
            .unwrap()
            .into_iter()
            .map(|e| (e.id, e.monitored))
            .collect()
    }
}

#[tokio::test]
async fn should_monitor_all_regular_episodes_and_unmonitor_specials_for_all() {
    let f = MonitorFixture::new().await;
    let special = f.given(0, 1, false, Some(-1), true).await;
    let aired = f.given(1, 1, false, Some(-1), false).await;
    let with_file = f.given(2, 1, true, Some(-1), false).await;
    f.set(MonitorSelection::All, 1, 2).await;
    let m = f.monitored().await;
    assert!(!m[&special]);
    assert!(m[&aired]);
    assert!(m[&with_file]);
}

#[tokio::test]
async fn should_unmonitor_everything_for_none() {
    let f = MonitorFixture::new().await;
    let a = f.given(0, 1, false, Some(-1), true).await;
    let b = f.given(1, 1, true, Some(-1), true).await;
    assert!(f.set(MonitorSelection::None, 1, 1).await.is_empty());
    let m = f.monitored().await;
    assert!(!m[&a] && !m[&b]);
}

#[tokio::test]
async fn should_monitor_missing_and_existing() {
    let f = MonitorFixture::new().await;
    let without = f.given(1, 1, false, Some(-1), false).await;
    let with = f.given(1, 2, true, Some(-1), true).await;
    f.set(MonitorSelection::Missing, 1, 1).await;
    let m = f.monitored().await;
    assert!(m[&without] && !m[&with]);

    f.set(MonitorSelection::Existing, 1, 1).await;
    let m = f.monitored().await;
    assert!(!m[&without] && m[&with]);
}

#[tokio::test]
async fn should_monitor_future_tba_and_recent() {
    let f = MonitorFixture::new().await;
    let past = f.given(1, 1, false, Some(-10), true).await;
    let old = f.given(1, 2, false, Some(-100), true).await;
    let future = f.given(1, 3, false, Some(10), false).await;
    let tba = f.given(1, 4, false, None, false).await;
    f.set(MonitorSelection::Future, 1, 1).await;
    let m = f.monitored().await;
    assert!(!m[&past] && !m[&old] && m[&future] && m[&tba]);

    f.set(MonitorSelection::Recent, 1, 1).await;
    let m = f.monitored().await;
    assert!(m[&past] && !m[&old] && m[&future] && m[&tba]);
}

#[tokio::test]
async fn should_monitor_pilot_first_and_last_season() {
    let f = MonitorFixture::new().await;
    let s1e1 = f.given(1, 1, false, Some(-1), false).await;
    let s1e2 = f.given(1, 2, false, Some(-1), false).await;
    let s2e1 = f.given(2, 1, false, Some(-1), false).await;
    f.set(MonitorSelection::Pilot, 1, 2).await;
    let m = f.monitored().await;
    assert!(m[&s1e1] && !m[&s1e2] && !m[&s2e1]);

    f.set(MonitorSelection::FirstSeason, 1, 2).await;
    let m = f.monitored().await;
    assert!(m[&s1e1] && m[&s1e2] && !m[&s2e1]);

    let seasons = f.set(MonitorSelection::LastSeason, 1, 2).await;
    let m = f.monitored().await;
    assert!(!m[&s1e1] && !m[&s1e2] && m[&s2e1]);
    assert_eq!(seasons, [2]);
}

#[tokio::test]
async fn should_only_change_specials_for_monitor_and_unmonitor_specials() {
    let f = MonitorFixture::new().await;
    let special = f.given(0, 1, false, Some(-1), false).await;
    let regular = f.given(1, 1, false, Some(-1), true).await;
    let seasons = f.set(MonitorSelection::MonitorSpecials, 1, 1).await;
    let m = f.monitored().await;
    assert!(m[&special] && m[&regular]);
    assert_eq!(seasons, [0, 1]);

    let seasons = f.set(MonitorSelection::UnmonitorSpecials, 1, 1).await;
    let m = f.monitored().await;
    assert!(!m[&special] && m[&regular]);
    assert_eq!(seasons, [1]);

    // Skip / Unknown change nothing and report monitored seasons.
    assert_eq!(f.set(MonitorSelection::Skip, 1, 1).await, [1]);
}

#[tokio::test]
async fn set_monitored_variants_and_file_id() {
    let db = db().await;
    let repo = EpisodeRepository::new(db.pool());
    let ids = repo
        .insert_many(&[episode(1, 1, 1), episode(1, 1, 2), episode(1, 2, 1)])
        .await
        .unwrap();
    repo.set_monitored(&ids[..2], false).await.unwrap();
    repo.set_monitored(&[], false).await.unwrap();
    assert!(!repo.get(ids[0]).await.unwrap().monitored);
    assert!(repo.get(ids[2]).await.unwrap().monitored);

    repo.set_monitored_flat(ids[0], true).await.unwrap();
    assert!(repo.get(ids[0]).await.unwrap().monitored);

    repo.set_monitored_by_season(1, 2, false).await.unwrap();
    assert!(!repo.get(ids[2]).await.unwrap().monitored);

    repo.set_file_id(ids[0], 42).await.unwrap();
    assert_eq!(repo.get(ids[0]).await.unwrap().episode_file_id, 42);
    repo.clear_file_id(ids[0], false).await.unwrap();
    let e = repo.get(ids[0]).await.unwrap();
    assert_eq!(e.episode_file_id, 0);
    assert!(e.monitored);
    repo.set_file_id(ids[0], 42).await.unwrap();
    repo.clear_file_id(ids[0], true).await.unwrap();
    assert!(!repo.get(ids[0]).await.unwrap().monitored);

    assert_eq!(repo.episode_ids_for_series(&[1]).await.unwrap().len(), 3);
    repo.delete_for_series(&[1]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 0);
}

// ---- MediaFileRepositoryFixture -------------------------------------------

#[tokio::test]
async fn episode_file_queries() {
    let db = db().await;
    let repo = EpisodeFileRepository::new(db.pool());
    let mut a = episode_file(12, 1, HDTV720P, "Season 1/a.mkv");
    a.media_info = Some(serde_json::json!({"videoCodec": "x264", "schemaRevision": 9}));
    a.release_group = Some("GRP".into());
    a.scene_name = Some("Show.S01E01.720p-GRP".into());
    a.quality = Json(QualityModel {
        quality: HDTV720P,
        revision: sonarr_db::repositories::media::Revision {
            version: 2,
            real: 1,
            is_repack: true,
        },
    });
    let b = episode_file(12, 2, SDTV, "Season 2/b.mkv");
    let c = episode_file(13, 1, SDTV, "c.mkv");
    let ids = repo.insert_many(&[a.clone(), b, c]).await.unwrap();
    let mut a_stored = a;
    a_stored.id = ids[0];
    assert_eq!(repo.get(ids[0]).await.unwrap(), a_stored);

    assert_eq!(repo.get_files_by_series(12).await.unwrap().len(), 2);
    assert_eq!(
        repo.get_files_by_series_ids(&[12, 13]).await.unwrap().len(),
        3
    );
    assert_eq!(repo.get_files_by_season(12, 2).await.unwrap().len(), 1);
    assert_eq!(repo.get_files_without_media_info().await.unwrap().len(), 2);
    assert_eq!(
        repo.get_files_with_relative_path(12, "Season 1/a.mkv")
            .await
            .unwrap()
            .len(),
        1
    );
    repo.delete_for_series(&[12]).await.unwrap();
    assert_eq!(repo.count().await.unwrap(), 1);
}
