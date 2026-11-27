//! Shared fixture of the `svc_extras_*` tests: an in-memory database, a
//! temporary library with one series ("Series Title", three season 1
//! episodes) and a downloads folder. Media info is faked (no ffprobe):
//! files named "sample" run 20 seconds, others 45 minutes.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use sonarr_core::app::AppContext;
use sonarr_core::ids::SeriesId;
use sonarr_core::models::{Episode, EpisodeFile, LocalEpisode, MediaInfo, Series};
use sonarr_core::services::episodes::{EpisodeFileService, EpisodeService};
use sonarr_core::services::extras::ExtrasEnv;
use sonarr_core::services::imports::{set_media_info_provider, MediaInfoProvider};
use sonarr_core::services::series::SeriesService;
use sonarr_core::services::settings::ConfigService;
use sonarr_db::encoding::{Json, StringList};
use sonarr_db::repositories::media::{EpisodeRepository, EpisodeRow, SeriesRepository, SeriesRow};
use sonarr_db::repositories::profiles::{
    QualityProfileRepository, RootFolderRepository, RootFolderRow,
};
use sonarr_db::repositories::providers::{MetadataRepository, MetadataRow};
use sonarr_db::{Database, DbKind};

pub struct FakeMediaInfo;

#[async_trait]
impl MediaInfoProvider for FakeMediaInfo {
    async fn media_info(&self, path: &str) -> Option<MediaInfo> {
        let run_time = if path.to_lowercase().contains("sample") {
            Duration::from_secs(20)
        } else {
            Duration::from_secs(45 * 60)
        };
        Some(MediaInfo {
            schema_revision: 14,
            width: 1280,
            height: 720,
            run_time,
            ..Default::default()
        })
    }
}

pub struct Fixture {
    pub ctx: AppContext,
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub tv: PathBuf,
    pub downloads: PathBuf,
    pub series: Series,
    pub episodes: Vec<Episode>,
}

pub fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

impl Fixture {
    pub async fn new() -> Self {
        Self::with_series(|_| {}).await
    }

    /// A fixture whose series row is adjusted by `edit` before insertion.
    pub async fn with_series(edit: impl FnOnce(&mut SeriesRow)) -> Self {
        let db = Database::open_in_memory(DbKind::Main).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let ctx = AppContext::new(db, None, root.join("config"), reqwest::Client::new());
        sonarr_core::services::settings::on_startup(&ctx)
            .await
            .unwrap();
        set_media_info_provider(&ctx, Arc::new(FakeMediaInfo));
        let config = ConfigService::new(&ctx);
        config
            .set_value("SkipFreeSpaceCheckWhenImporting", "True")
            .await
            .unwrap();
        config.set_value("ImportExtraFiles", "True").await.unwrap();
        config
            .set_value("ExtraFileExtensions", "srt,nfo,jpg")
            .await
            .unwrap();

        let tv = root.join("tv");
        let downloads = root.join("downloads");
        std::fs::create_dir_all(&tv).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        let pool = ctx.main_db().pool();
        RootFolderRepository::new(pool)
            .insert(RootFolderRow {
                id: 0,
                path: s(&tv),
            })
            .await
            .unwrap();

        let profile_id = QualityProfileRepository::new(pool).all().await.unwrap()[0].id;
        let series_path = tv.join("Series Title");
        std::fs::create_dir_all(series_path.join("Season 1")).unwrap();
        let mut row = SeriesRow {
            tvdb_id: 1234,
            title: "Series Title".into(),
            clean_title: "seriestitle".into(),
            sort_title: Some("series title".into()),
            title_slug: Some("series-title".into()),
            path: s(&series_path),
            images: serde_json::json!([]),
            seasons: Some(serde_json::json!([
                {"seasonNumber": 1, "monitored": true, "images": []}
            ])),
            monitored: true,
            season_folder: true,
            runtime: 45,
            quality_profile_id: profile_id,
            original_language: 1,
            year: 2020,
            added: Utc::now(),
            genres: StringList(vec![]),
            tags: Json(Default::default()),
            ..Default::default()
        };
        edit(&mut row);
        let series_id = SeriesRepository::new(pool).insert(&row).await.unwrap();
        let repo = EpisodeRepository::new(pool);
        for n in 1..=3 {
            repo.insert(&EpisodeRow {
                series_id,
                season_number: 1,
                episode_number: n,
                tvdb_id: 1000 + n,
                title: Some(format!("Episode {n}")),
                overview: Some(format!("Overview {n}")),
                monitored: true,
                air_date_utc: Some(Utc.with_ymd_and_hms(2020, 1, n as u32, 1, 0, 0).unwrap()),
                air_date: Some(format!("2020-01-{n:02}")),
                ..Default::default()
            })
            .await
            .unwrap();
        }
        let series = SeriesService::new(&ctx)
            .get(SeriesId::new(series_id))
            .await
            .unwrap();
        let episodes = EpisodeService::new(&ctx)
            .by_series(series.id)
            .await
            .unwrap();
        Self {
            ctx,
            dir,
            root,
            tv,
            downloads,
            series,
            episodes,
        }
    }

    pub fn series_path(&self) -> PathBuf {
        PathBuf::from(&self.series.path)
    }

    pub async fn env(&self) -> ExtrasEnv {
        ExtrasEnv::load(&self.ctx).await.unwrap()
    }

    pub async fn set(&self, key: &str, value: &str) {
        ConfigService::new(&self.ctx)
            .set_value(key, value)
            .await
            .unwrap();
    }

    /// Adds an episode file row (and the file, unless it exists) linked to
    /// the episodes with the given numbers.
    pub async fn add_episode_file(&self, relative_path: &str, numbers: &[i32]) -> EpisodeFile {
        let full = self.series_path().join(relative_path);
        if !full.exists() {
            write(&full, "video");
        }
        let file = EpisodeFileService::new(&self.ctx)
            .add(&EpisodeFile {
                series_id: self.series.id,
                season_number: 1,
                relative_path: relative_path.into(),
                size: 5,
                date_added: Utc::now(),
                ..Default::default()
            })
            .await
            .unwrap();
        let repo = EpisodeRepository::new(self.ctx.main_db().pool());
        for e in self
            .episodes
            .iter()
            .filter(|e| numbers.contains(&e.episode_number))
        {
            repo.set_file_id(e.id.get(), file.id.get()).await.unwrap();
        }
        file
    }

    pub async fn episodes_of(&self, file: &EpisodeFile) -> Vec<Episode> {
        EpisodeFileService::new(&self.ctx)
            .episodes_of(file.id)
            .await
            .unwrap()
    }

    /// A local episode for a downloaded file (season 1, the given
    /// episodes), as the import decision would build it.
    pub fn local(&self, path: &Path, numbers: &[i32]) -> LocalEpisode {
        LocalEpisode {
            path: s(path),
            file_episode_info: sonarr_parser::title::parse_path(&s(path)),
            series: Some(self.series.clone()),
            episodes: self
                .episodes
                .iter()
                .filter(|e| numbers.contains(&e.episode_number))
                .cloned()
                .collect(),
            ..Default::default()
        }
    }

    /// Defines a metadata consumer in the `Metadata` table.
    pub async fn add_consumer(
        &self,
        implementation: &str,
        enable: bool,
        settings: serde_json::Value,
    ) {
        MetadataRepository::new(self.ctx.main_db().pool())
            .insert(&mut MetadataRow {
                id: 0,
                enable,
                name: implementation.into(),
                implementation: implementation.into(),
                settings,
                config_contract: format!("{implementation}Settings"),
            })
            .await
            .unwrap();
    }
}
