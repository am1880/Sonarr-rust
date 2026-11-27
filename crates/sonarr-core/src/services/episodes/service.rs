//! `EpisodeService` (upstream `Tv/EpisodeService.cs`, the query and
//! monitoring parts) and `EpisodeCutoffService`.

use chrono::{DateTime, Utc};
use sonarr_db::repositories::media::{
    CutoffUnmetFilter, EpisodeRepository, MissingFilter, MonitoredFilter, Page, PagingSpec,
    QualitiesBelowCutoff,
};
use sqlx::SqlitePool;

use super::error::{EpisodeError, EpisodeResult};
use super::lookups;
use super::mapping::{
    episode_file_from_row, episode_from_owned_row, episode_from_row, episode_to_row,
    series_from_row,
};
use crate::app::AppContext;
use crate::ids::{EpisodeFileId, EpisodeId, SeriesId};
use crate::models::{Episode, EpisodeFile, QualityProfile, Series};
use crate::tv::episode_service::{find_episode_by_title, find_one_by_air_date};

/// An episode with its series (paged wanted/missing results).
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeWithSeries {
    pub episode: Episode,
    pub series: Series,
}

/// An episode with its series and file (cutoff-unmet results).
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeWithSeriesAndFile {
    pub episode: Episode,
    pub series: Series,
    pub episode_file: Option<EpisodeFile>,
}

/// Upstream `EpisodeCutoffService`: for each profile, the qualities ranked
/// below its (effective) cutoff.
pub fn qualities_below_cutoff(profiles: &[QualityProfile]) -> Vec<QualitiesBelowCutoff> {
    profiles
        .iter()
        .filter_map(|profile| {
            let cutoff = if profile.upgrade_allowed {
                profile.cutoff
            } else {
                profile
                    .first_allowed_quality()
                    .map(|q| q.id)
                    .unwrap_or(profile.cutoff)
            };
            let index = profile.get_index(cutoff, false).index;
            let quality_ids: Vec<i32> = profile
                .items
                .iter()
                .take(index)
                .flat_map(|i| i.qualities())
                .map(|q| q.id)
                .collect();
            (!quality_ids.is_empty()).then_some(QualitiesBelowCutoff {
                profile_id: profile.id.get(),
                quality_ids,
            })
        })
        .collect()
}

/// Episode queries and monitoring.
#[derive(Debug, Clone)]
pub struct EpisodeService {
    ctx: AppContext,
}

impl EpisodeService {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.ctx.main_db().pool()
    }

    fn repo(&self) -> EpisodeRepository {
        EpisodeRepository::new(self.pool())
    }

    fn map(rows: Vec<sonarr_db::repositories::media::EpisodeRow>) -> Vec<Episode> {
        rows.into_iter().map(episode_from_owned_row).collect()
    }

    /// `GetEpisode(id)`: `NotFound` when missing.
    pub async fn get(&self, id: EpisodeId) -> EpisodeResult<Episode> {
        self.find(id).await?.ok_or(EpisodeError::NotFound {
            entity: "Episode",
            id: id.get(),
        })
    }

    /// The episode, if it exists.
    pub async fn find(&self, id: EpisodeId) -> EpisodeResult<Option<Episode>> {
        Ok(self
            .repo()
            .find(id.get())
            .await?
            .as_ref()
            .map(episode_from_row))
    }

    /// `GetEpisodes(ids)`: like upstream, an error if any id is missing.
    pub async fn get_many(&self, ids: &[EpisodeId]) -> EpisodeResult<Vec<Episode>> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        Ok(Self::map(self.repo().get_many(&raw).await?))
    }

    /// `GetEpisodeBySeries`.
    pub async fn by_series(&self, series_id: SeriesId) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(self.repo().get_episodes(series_id.get()).await?))
    }

    /// `GetEpisodesBySeason`.
    pub async fn by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
    ) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(
            self.repo()
                .get_episodes_by_season(series_id.get(), season_number)
                .await?,
        ))
    }

    /// `GetEpisodesBySceneSeason`.
    pub async fn by_scene_season(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
    ) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(
            self.repo()
                .get_episodes_by_scene_season(series_id.get(), scene_season_number)
                .await?,
        ))
    }

    /// `GetEpisodesByFileId`.
    pub async fn by_file_id(&self, file_id: EpisodeFileId) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(
            self.repo().get_episodes_by_file_id(file_id.get()).await?,
        ))
    }

    /// `FindEpisode(seriesId, season, episode)`.
    pub async fn find_by_number(
        &self,
        series_id: SeriesId,
        season_number: i32,
        episode_number: i32,
    ) -> EpisodeResult<Option<Episode>> {
        Ok(self
            .repo()
            .find_by_number(series_id.get(), season_number, episode_number)
            .await?
            .as_ref()
            .map(episode_from_row))
    }

    /// `FindEpisode(seriesId, absoluteEpisodeNumber)`.
    pub async fn find_by_absolute(
        &self,
        series_id: SeriesId,
        absolute_episode_number: i32,
    ) -> EpisodeResult<Option<Episode>> {
        Ok(self
            .repo()
            .find_by_absolute_number(series_id.get(), absolute_episode_number)
            .await?
            .as_ref()
            .map(episode_from_row))
    }

    /// `FindEpisode(seriesId, date, part)`.
    pub async fn find_by_air_date(
        &self,
        series_id: SeriesId,
        air_date: &str,
        part: Option<i32>,
    ) -> EpisodeResult<Option<Episode>> {
        let episodes = Self::map(
            self.repo()
                .find_by_air_date(series_id.get(), air_date)
                .await?,
        );
        Ok(find_one_by_air_date(&episodes, air_date, part)?.cloned())
    }

    /// `FindEpisodeByTitle(seriesId, seasonNumber, releaseTitle)`.
    pub async fn find_by_title(
        &self,
        series_id: SeriesId,
        season_number: i32,
        release_title: &str,
    ) -> EpisodeResult<Option<Episode>> {
        let episodes = self.by_season(series_id, season_number).await?;
        Ok(find_episode_by_title(&episodes, release_title).cloned())
    }

    /// `FindEpisodesBySceneNumbering(seriesId, season, episode)`.
    pub async fn find_by_scene_numbering(
        &self,
        series_id: SeriesId,
        scene_season_number: i32,
        scene_episode_number: i32,
    ) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(
            self.repo()
                .find_by_scene_numbering(series_id.get(), scene_season_number, scene_episode_number)
                .await?,
        ))
    }

    /// `FindEpisodesBySceneNumbering(seriesId, sceneAbsoluteEpisodeNumber)`.
    pub async fn find_by_scene_absolute(
        &self,
        series_id: SeriesId,
        scene_absolute_episode_number: i32,
    ) -> EpisodeResult<Vec<Episode>> {
        Ok(Self::map(
            self.repo()
                .find_by_scene_absolute_number(series_id.get(), scene_absolute_episode_number)
                .await?,
        ))
    }

    /// `SetEpisodeMonitored(id, monitored)`: `NotFound` when missing.
    pub async fn set_episode_monitored(
        &self,
        id: EpisodeId,
        monitored: bool,
    ) -> EpisodeResult<Episode> {
        let mut episode = self.get(id).await?;
        self.repo().set_monitored_flat(id.get(), monitored).await?;
        episode.monitored = monitored;
        tracing::debug!(
            "Monitored flag for Episode:{} was set to {}",
            episode.id,
            monitored
        );
        Ok(episode)
    }

    /// `SetMonitored(ids, monitored)`.
    pub async fn set_monitored(&self, ids: &[EpisodeId], monitored: bool) -> EpisodeResult<()> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        Ok(self.repo().set_monitored(&raw, monitored).await?)
    }

    /// `SetMonitoredBySeason`.
    pub async fn set_monitored_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    ) -> EpisodeResult<()> {
        Ok(self
            .repo()
            .set_monitored_by_season(series_id.get(), season_number, monitored)
            .await?)
    }

    /// Inserts episodes and returns them with their ids.
    pub async fn insert_many(&self, episodes: &[Episode]) -> EpisodeResult<Vec<Episode>> {
        let rows: Vec<_> = episodes.iter().map(episode_to_row).collect();
        let ids = self.repo().insert_many(&rows).await?;
        Ok(episodes
            .iter()
            .zip(ids)
            .map(|(e, id)| Episode {
                id: EpisodeId::new(id),
                ..e.clone()
            })
            .collect())
    }

    /// `UpdateEpisodes`.
    pub async fn update_many(&self, episodes: &[Episode]) -> EpisodeResult<()> {
        let rows: Vec<_> = episodes.iter().map(episode_to_row).collect();
        Ok(self.repo().update_many(&rows).await?)
    }

    /// Deletes episodes by id.
    pub async fn delete_many(&self, ids: &[EpisodeId]) -> EpisodeResult<()> {
        let raw: Vec<i32> = ids.iter().map(|i| i.get()).collect();
        Ok(self.repo().delete_many(&raw).await?)
    }

    /// `EpisodesBetweenDates(start, end, includeUnmonitored)` (v4 includes
    /// specials), ordered by air date.
    pub async fn between_dates(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        include_unmonitored: bool,
    ) -> EpisodeResult<Vec<Episode>> {
        let mut episodes = Self::map(
            self.repo()
                .episodes_between_dates(start, end, include_unmonitored, true)
                .await?,
        );
        episodes.sort_by_key(|e| e.air_date_utc);
        Ok(episodes)
    }

    /// `EpisodesWithoutFiles(pagingSpec)` (wanted/missing; v4 includes
    /// specials).
    pub async fn missing(
        &self,
        spec: &PagingSpec,
        monitored: MonitoredFilter,
    ) -> EpisodeResult<Page<EpisodeWithSeries>> {
        let filter = MissingFilter {
            monitored,
            include_specials: true,
            series_tags: Vec::new(),
        };
        let page = self
            .repo()
            .episodes_without_files(spec, &filter, Utc::now())
            .await?;
        let mut series = SeriesCache::default();
        Ok(map_page(page, |r| EpisodeWithSeries {
            episode: episode_from_owned_row(r.episode),
            series: series.get(&r.series),
        }))
    }

    /// `EpisodeCutoffService.EpisodesWhereCutoffUnmet(pagingSpec)`.
    pub async fn cutoff_unmet(
        &self,
        spec: &PagingSpec,
        monitored: MonitoredFilter,
    ) -> EpisodeResult<Page<EpisodeWithSeriesAndFile>> {
        let formats = lookups::all_custom_formats(self.pool()).await?;
        let profiles = lookups::all_quality_profiles(self.pool(), &formats).await?;
        let below = qualities_below_cutoff(&profiles);
        let filter = CutoffUnmetFilter {
            monitored,
            include_specials: false,
            series_tags: Vec::new(),
            qualities: Vec::new(),
        };
        let page = self
            .repo()
            .episodes_where_cutoff_unmet(spec, &below, &filter)
            .await?;
        let mut series = SeriesCache::default();
        Ok(map_page(page, |r| EpisodeWithSeriesAndFile {
            episode: episode_from_owned_row(r.episode),
            series: series.get(&r.series),
            episode_file: r.episode_file.as_ref().map(episode_file_from_row),
        }))
    }

    /// The series of these episodes that exist, by id.
    pub async fn series_for(
        &self,
        ids: &[SeriesId],
    ) -> EpisodeResult<std::collections::BTreeMap<SeriesId, Series>> {
        lookups::find_series(self.pool(), ids).await
    }

    /// `ISeriesService.GetSeries`.
    pub async fn series(&self, id: SeriesId) -> EpisodeResult<Series> {
        lookups::get_series(self.pool(), id).await
    }

    /// Upstream `TagService.GetTag` over a comma-separated list.
    pub async fn parse_tags(&self, tags: Option<&str>) -> EpisodeResult<Vec<i32>> {
        lookups::parse_tags(self.pool(), tags).await
    }
}

/// Series models of a page's rows, mapped once per series (a page often
/// holds many episodes of the same series).
#[derive(Default)]
struct SeriesCache(std::collections::HashMap<i32, Series>);

impl SeriesCache {
    fn get(&mut self, row: &sonarr_db::repositories::media::SeriesRow) -> Series {
        self.0
            .entry(row.id)
            .or_insert_with(|| series_from_row(row))
            .clone()
    }
}

fn map_page<A, B>(page: Page<A>, f: impl FnMut(A) -> B) -> Page<B> {
    Page {
        page: page.page,
        page_size: page.page_size,
        sort_key: page.sort_key,
        sort_direction: page.sort_direction,
        total_records: page.total_records,
        records: page.records.into_iter().map(f).collect(),
    }
}
