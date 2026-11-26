//! Database-backed implementations of the `tv::ports` and
//! `parsing::ports::SeriesFinder` traits.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sonarr_db::repositories::media::{
    EpisodeRepository, SeriesRepository, SeriesRow, SeriesTranslationRepository,
};
use sonarr_db::repositories::profiles::RootFolderRepository;
use sqlx::SqlitePool;

use super::mapping::{
    episode_from_row, episode_to_row, series_from_row, series_to_row, to_document,
    translation_from_row, translation_to_row,
};
use crate::disk::path_ext::{get_clean_path, get_parent_path, is_parent_path, path_equals};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{AddSeriesOptions, Episode, Series, SeriesTranslation};
use crate::parsing::ports::{PortResult, SeriesFinder};
use crate::tv::events::TvEvent;
use crate::tv::ports::{
    AutoTagger, EpisodeStore, RootFolderLookup, SeriesStore, SeriesTranslationStore, TagChanges,
    TvEventSink,
};
use crate::tv::series_service::{find_by_title_inexact, TranslationChanges};
use crate::tv::{TvError, TvResult};

fn port<E: std::fmt::Display>(e: E) -> TvError {
    TvError::Port(e.to_string())
}

fn not_found_or_port(id: i32) -> impl FnOnce(sonarr_db::DbError) -> TvError {
    move |e| match e {
        sonarr_db::DbError::NotFound { .. } => TvError::SeriesNotFound(id),
        other => port(other),
    }
}

fn rows_to_series(rows: &[SeriesRow]) -> Vec<Series> {
    rows.iter().map(series_from_row).collect()
}

/// [`SeriesStore`] (and [`SeriesFinder`]) over the `Series` table.
#[derive(Debug, Clone)]
pub struct DbSeriesStore {
    repo: SeriesRepository,
}

impl DbSeriesStore {
    pub fn new(pool: &SqlitePool) -> Self {
        Self {
            repo: SeriesRepository::new(pool),
        }
    }

    pub fn repository(&self) -> &SeriesRepository {
        &self.repo
    }

    /// `FindByTvdbId`.
    pub async fn find_by_tvdb(&self, tvdb_id: i32) -> TvResult<Option<Series>> {
        Ok(self
            .repo
            .find_by_tvdb_id(tvdb_id)
            .await
            .map_err(port)?
            .as_ref()
            .map(series_from_row))
    }

    /// `GetSeries(ids)` (missing ids skipped).
    pub async fn get_many(&self, ids: &[SeriesId]) -> TvResult<Vec<Series>> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        Ok(rows_to_series(
            &self.repo.find_by_ids(&raw).await.map_err(port)?,
        ))
    }
}

#[async_trait]
impl SeriesStore for DbSeriesStore {
    async fn get(&self, id: SeriesId) -> TvResult<Series> {
        self.repo
            .get(id.get())
            .await
            .map(|r| series_from_row(&r))
            .map_err(not_found_or_port(id.get()))
    }

    async fn all(&self) -> TvResult<Vec<Series>> {
        Ok(rows_to_series(&self.repo.all().await.map_err(port)?))
    }

    async fn insert(&self, mut series: Series) -> TvResult<Series> {
        let id = self
            .repo
            .insert(&series_to_row(&series))
            .await
            .map_err(port)?;
        series.id = SeriesId::new(id);
        Ok(series)
    }

    async fn insert_many(&self, series: Vec<Series>) -> TvResult<Vec<Series>> {
        let rows: Vec<SeriesRow> = series.iter().map(series_to_row).collect();
        let ids = self.repo.insert_many(&rows).await.map_err(port)?;
        Ok(series
            .into_iter()
            .zip(ids)
            .map(|(mut s, id)| {
                s.id = SeriesId::new(id);
                s
            })
            .collect())
    }

    async fn update(&self, series: &Series) -> TvResult<()> {
        self.repo
            .update(&series_to_row(series))
            .await
            .map_err(not_found_or_port(series.id.get()))
    }

    async fn update_many(&self, series: &[Series]) -> TvResult<()> {
        let rows: Vec<SeriesRow> = series.iter().map(series_to_row).collect();
        self.repo.update_many(&rows).await.map_err(port)
    }

    async fn set_add_options(
        &self,
        id: SeriesId,
        add_options: Option<AddSeriesOptions>,
    ) -> TvResult<()> {
        let row = SeriesRow {
            id: id.get(),
            add_options: add_options.as_ref().map(to_document),
            ..Default::default()
        };
        self.repo
            .set_fields(&row, &["AddOptions"])
            .await
            .map_err(port)
    }

    async fn set_pending_paths(&self, series: &[(SeriesId, Option<String>)]) -> TvResult<()> {
        let rows: Vec<SeriesRow> = series
            .iter()
            .map(|(id, pending)| SeriesRow {
                id: id.get(),
                pending_path: pending.clone(),
                ..Default::default()
            })
            .collect();
        self.repo
            .set_fields_many(&rows, &["PendingPath"])
            .await
            .map_err(port)
    }

    async fn all_tvdb_ids(&self) -> TvResult<Vec<(SeriesId, i32)>> {
        Ok(self
            .repo
            .all_series_tvdb_ids()
            .await
            .map_err(port)?
            .into_iter()
            .map(|(id, tvdb)| (SeriesId::new(id), tvdb))
            .collect())
    }

    async fn all_paths(&self) -> TvResult<Vec<(SeriesId, String)>> {
        Ok(self
            .repo
            .all_series_paths()
            .await
            .map_err(port)?
            .into_iter()
            .map(|(id, path)| (SeriesId::new(id), path))
            .collect())
    }
}

#[async_trait]
impl SeriesFinder for DbSeriesStore {
    async fn find_all_by_title(&self, title: &str) -> PortResult<Vec<Series>> {
        let clean = sonarr_parser::title::clean_series_title(title);
        Ok(rows_to_series(&self.repo.find_all_by_title(&clean).await?))
    }

    async fn find_all_by_title_and_year(&self, title: &str, year: i32) -> PortResult<Vec<Series>> {
        let clean = sonarr_parser::title::clean_series_title(title);
        Ok(rows_to_series(
            &self.repo.find_all_by_title_and_year(&clean, year).await?,
        ))
    }

    async fn find_by_title_inexact(&self, title: &str) -> PortResult<Option<Series>> {
        let clean = sonarr_parser::title::clean_series_title(title);
        let candidates = rows_to_series(&self.repo.find_by_title_inexact(&clean).await?);
        Ok(find_by_title_inexact(&candidates, title).cloned())
    }

    async fn find_by_tvdb_id(&self, tvdb_id: i32) -> PortResult<Option<Series>> {
        Ok(self
            .repo
            .find_by_tvdb_id(tvdb_id)
            .await?
            .as_ref()
            .map(series_from_row))
    }

    async fn find_by_tv_rage_id(&self, tv_rage_id: i32) -> PortResult<Vec<Series>> {
        Ok(rows_to_series(
            &self.repo.find_by_tv_rage_id(tv_rage_id).await?,
        ))
    }

    async fn find_by_imdb_id(&self, imdb_id: &str) -> PortResult<Vec<Series>> {
        Ok(rows_to_series(&self.repo.find_by_imdb_id(imdb_id).await?))
    }

    async fn get_series(&self, id: SeriesId) -> PortResult<Option<Series>> {
        Ok(self
            .repo
            .find(id.get())
            .await?
            .as_ref()
            .map(series_from_row))
    }
}

/// [`EpisodeStore`] over the `Episodes` table (the series area's own
/// mapping; see [`super::mapping::episode_from_row`]).
#[derive(Debug, Clone)]
pub struct DbEpisodeStore {
    repo: EpisodeRepository,
}

impl DbEpisodeStore {
    pub fn new(pool: &SqlitePool) -> Self {
        Self {
            repo: EpisodeRepository::new(pool),
        }
    }
}

fn raw_ids(ids: &[EpisodeId]) -> Vec<i32> {
    ids.iter().map(|i| i.get()).collect()
}

#[async_trait]
impl EpisodeStore for DbEpisodeStore {
    async fn get(&self, id: EpisodeId) -> TvResult<Episode> {
        self.repo
            .get(id.get())
            .await
            .map(|r| episode_from_row(&r))
            .map_err(|e| match e {
                sonarr_db::DbError::NotFound { .. } => TvError::EpisodeNotFound(id.get()),
                other => port(other),
            })
    }

    async fn get_many(&self, ids: &[EpisodeId]) -> TvResult<Vec<Episode>> {
        Ok(self
            .repo
            .find_many(&raw_ids(ids))
            .await
            .map_err(port)?
            .iter()
            .map(episode_from_row)
            .collect())
    }

    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<Episode>> {
        Ok(self
            .repo
            .get_episodes(series_id.get())
            .await
            .map_err(port)?
            .iter()
            .map(episode_from_row)
            .collect())
    }

    async fn insert_many(&self, episodes: Vec<Episode>) -> TvResult<Vec<Episode>> {
        let rows: Vec<_> = episodes.iter().map(episode_to_row).collect();
        let ids = self.repo.insert_many(&rows).await.map_err(port)?;
        Ok(episodes
            .into_iter()
            .zip(ids)
            .map(|(mut e, id)| {
                e.id = EpisodeId::new(id);
                e
            })
            .collect())
    }

    async fn update_many(&self, episodes: &[Episode]) -> TvResult<()> {
        let rows: Vec<_> = episodes.iter().map(episode_to_row).collect();
        self.repo.update_many(&rows).await.map_err(port)
    }

    async fn delete_many(&self, ids: &[EpisodeId]) -> TvResult<()> {
        self.repo.delete_many(&raw_ids(ids)).await.map_err(port)
    }

    async fn set_monitored_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    ) -> TvResult<()> {
        self.repo
            .set_monitored_by_season(series_id.get(), season_number, monitored)
            .await
            .map(|_| ())
            .map_err(port)
    }

    async fn set_monitored(&self, ids: &[EpisodeId], monitored: bool) -> TvResult<()> {
        self.repo
            .set_monitored(&raw_ids(ids), monitored)
            .await
            .map_err(port)
    }
}

/// [`SeriesTranslationStore`] over `SeriesTranslations`.
#[derive(Debug, Clone)]
pub struct DbTranslationStore {
    repo: SeriesTranslationRepository,
}

impl DbTranslationStore {
    pub fn new(pool: &SqlitePool) -> Self {
        Self {
            repo: SeriesTranslationRepository::new(pool),
        }
    }

    /// Translations of every series.
    pub async fn all(&self) -> TvResult<Vec<SeriesTranslation>> {
        Ok(self
            .repo
            .all()
            .await
            .map_err(port)?
            .iter()
            .map(translation_from_row)
            .collect())
    }
}

#[async_trait]
impl SeriesTranslationStore for DbTranslationStore {
    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<SeriesTranslation>> {
        Ok(self
            .repo
            .get_translations(series_id.get())
            .await
            .map_err(port)?
            .iter()
            .map(translation_from_row)
            .collect())
    }

    async fn apply(&self, series_id: SeriesId, changes: &TranslationChanges) -> TvResult<()> {
        let existing = self
            .repo
            .get_translations(series_id.get())
            .await
            .map_err(port)?;
        let id_for = |t: &SeriesTranslation| {
            existing
                .iter()
                .find(|r| r.language == t.language.id)
                .map(|r| r.id)
        };

        let deletes: Vec<i32> = changes.to_delete.iter().filter_map(id_for).collect();
        if !deletes.is_empty() {
            self.repo.delete_many(&deletes).await.map_err(port)?;
        }

        let updates: Vec<_> = changes
            .to_update
            .iter()
            .filter_map(|t| {
                id_for(t).map(|id| {
                    let mut row = translation_to_row(t);
                    row.id = id;
                    row.series_id = series_id.get();
                    row
                })
            })
            .collect();
        if !updates.is_empty() {
            self.repo.update_many(&updates).await.map_err(port)?;
        }

        let inserts: Vec<_> = changes
            .to_add
            .iter()
            .map(|t| {
                let mut row = translation_to_row(t);
                row.series_id = series_id.get();
                row
            })
            .collect();
        if !inserts.is_empty() {
            self.repo.insert_many(&inserts).await.map_err(port)?;
        }
        Ok(())
    }
}

/// [`RootFolderLookup`] over `RootFolders`.
#[derive(Debug, Clone)]
pub struct DbRootFolders {
    pool: SqlitePool,
}

impl DbRootFolders {
    pub fn new(pool: &SqlitePool) -> Self {
        Self { pool: pool.clone() }
    }
}

/// Upstream `GetBestRootFolderPathInternal`: the longest configured root
/// folder that contains `path`, else the path's parent folder.
pub fn best_root_folder(roots: &[String], path: &str) -> Option<String> {
    match roots
        .iter()
        .filter(|r| is_parent_path(r, path) || path_equals(r, path))
        .max_by_key(|r| r.len())
    {
        Some(root) => get_clean_path(root),
        None => get_parent_path(path).and_then(|p| get_clean_path(&p)),
    }
}

#[async_trait]
impl RootFolderLookup for DbRootFolders {
    async fn best_root_folder_path(&self, path: &str) -> TvResult<Option<String>> {
        let roots = self.all_paths().await?;
        Ok(best_root_folder(&roots, path))
    }

    async fn all_paths(&self) -> TvResult<Vec<String>> {
        Ok(RootFolderRepository::new(&self.pool)
            .all()
            .await
            .map_err(port)?
            .into_iter()
            .map(|r| r.path)
            .collect())
    }
}

/// [`AutoTagger`] that never changes tags (auto tagging rules are not
/// evaluated yet).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAutoTagging;

#[async_trait]
impl AutoTagger for NoAutoTagging {
    async fn tag_changes(&self, _series: &Series) -> TvResult<TagChanges> {
        Ok(TagChanges::default())
    }
}

/// [`TvEventSink`] that keeps what was published, for the facade to act on
/// after the call.
#[derive(Debug, Clone, Default)]
pub struct CollectingEvents {
    events: Arc<Mutex<Vec<TvEvent>>>,
}

impl CollectingEvents {
    /// Takes every event published so far.
    pub fn take(&self) -> Vec<TvEvent> {
        match self.events.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }
}

impl TvEventSink for CollectingEvents {
    fn publish(&self, event: TvEvent) {
        match self.events.lock() {
            Ok(mut guard) => guard.push(event),
            Err(poisoned) => poisoned.into_inner().push(event),
        }
    }
}
