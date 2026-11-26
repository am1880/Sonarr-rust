//! Upstream `Parser/ParsingService.cs`: finds the series and episodes a
//! parsed release refers to.

use std::collections::HashSet;
use std::sync::Arc;

use sonarr_parser::title::{clean_series_title, parse_release_group, parse_title};
use thiserror::Error;
use tracing::{debug, trace};

use super::ports::{EpisodeFinder, PortResult, SceneMappingSource, SeriesFinder};
use super::validate::validate_for_series_type;
use crate::decision::search_criteria::SearchCriteria;
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{
    Episode, ParsedEpisodeInfo, RemoteEpisode, SceneMapping, Series, SeriesMatchType,
    SeriesTitleInfo,
};

/// Upstream `SeasonType.Official`.
pub const OFFICIAL_SEASON_TYPE: &str = "official";

/// Upstream `FindSeriesResult`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FindSeriesResult {
    pub series: Option<Series>,
    pub match_type: SeriesMatchType,
    pub ambiguous_series: Vec<Series>,
}

impl FindSeriesResult {
    fn new(series: Option<Series>, match_type: SeriesMatchType) -> Self {
        Self {
            series,
            match_type,
            ambiguous_series: Vec::new(),
        }
    }

    /// Upstream `CreateResult`: `Unknown` when no series was found.
    fn create(series: Option<Series>, match_type: SeriesMatchType) -> Self {
        let match_type = if series.is_some() {
            match_type
        } else {
            SeriesMatchType::Unknown
        };
        Self::new(series, match_type)
    }
}

/// Upstream's LINQ `SingleOrDefault` found several matching search-criteria
/// episodes (upstream throws `InvalidOperationException`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("Sequence contains more than one matching element: {0}")]
pub struct MultipleMatchingEpisodes(pub String);

fn single_or_none<'a>(
    episodes: &'a [Episode],
    what: &str,
    predicate: impl Fn(&Episode) -> bool,
) -> Result<Option<&'a Episode>, MultipleMatchingEpisodes> {
    let mut matches = episodes.iter().filter(|e| predicate(e));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(MultipleMatchingEpisodes(what.to_string()));
    }
    Ok(first)
}

/// Whether the series uses the official (TVDB aired) episode order. A
/// missing value is treated as the default, `"official"`.
pub fn uses_official_season_order(series: &Series) -> bool {
    series
        .season_type
        .as_deref()
        .is_none_or(|t| t == OFFICIAL_SEASON_TYPE)
}

fn non_negative(value: Option<i32>) -> Option<i32> {
    value.filter(|v| *v >= 0)
}

fn is_blank(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim().is_empty())
}

/// Upstream `MapSeasonNumber`: the TVDB season a scene season maps to.
pub fn map_season_number(
    scene_mapping: &SceneMapping,
    season_number: Option<i32>,
    is_season_title: bool,
) -> Option<i32> {
    let mut mapped = season_number;

    if let (Some(tvdb_season), Some(scene_season), Some(season)) = (
        scene_mapping.season_number,
        scene_mapping.scene_season_number,
        season_number,
    ) {
        if tvdb_season >= 0 && scene_season <= season {
            mapped = Some(season + tvdb_season - scene_season);
        }
    }

    if is_season_title {
        if let Some(season) = non_negative(scene_mapping.scene_season_number)
            .or(non_negative(scene_mapping.season_number))
        {
            // Assign the season number from the mapping so we have a valid season number.
            mapped = Some(season);
        }
    }

    if scene_mapping.scene_origin.as_deref() != Some("tvdb")
        && scene_mapping.kind.as_deref() == Some("XemService")
        && season_number == Some(1)
    {
        if let Some(scene_season) = non_negative(scene_mapping.scene_season_number) {
            if Some(scene_season) != season_number {
                mapped = Some(scene_season);
            }
        }
    }

    mapped
}

/// Upstream `AddAmbiguousSeries`.
fn add_ambiguous_series(matches: &[Series], ambiguous: Option<&mut Vec<Series>>) {
    if let Some(ambiguous) = ambiguous {
        for series in matches {
            if ambiguous.iter().all(|a| a.id != series.id) {
                ambiguous.push(series.clone());
            }
        }
    }
}

/// Upstream `SelectTitleMatch`: the single title match, otherwise none
/// (several matches are recorded as ambiguous).
fn select_title_match(matches: Vec<Series>, ambiguous: Option<&mut Vec<Series>>) -> Option<Series> {
    if matches.len() == 1 {
        return matches.into_iter().next();
    }
    add_ambiguous_series(&matches, ambiguous);
    None
}

/// Upstream `SelectSeries`: picks among series sharing an id by title.
fn select_series(
    matches: Vec<Series>,
    series_title: Option<&str>,
    ambiguous: Option<&mut Vec<Series>>,
) -> Option<Series> {
    if matches.len() <= 1 {
        return matches.into_iter().next();
    }

    let clean_title = series_title.map(clean_series_title);
    if let Some(clean_title) = clean_title.as_deref().filter(|t| !t.trim().is_empty()) {
        let title_matches: Vec<&Series> = matches
            .iter()
            .filter(|s| {
                s.clean_title == clean_title
                    || s.clean_original_title.as_deref() == Some(clean_title)
            })
            .collect();
        if let [single] = title_matches.as_slice() {
            return Some((*single).clone());
        }
    }

    debug!(
        "ID matches multiple series ({}), unable to select one for '{}'",
        matches
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        series_title.unwrap_or_default()
    );
    add_ambiguous_series(&matches, ambiguous);
    None
}

/// Maps parsed releases to series and episodes (upstream `ParsingService`).
#[derive(Clone)]
pub struct ParsingService {
    series: Arc<dyn SeriesFinder>,
    episodes: Arc<dyn EpisodeFinder>,
    scene_mappings: Arc<dyn SceneMappingSource>,
}

impl std::fmt::Debug for ParsingService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsingService").finish_non_exhaustive()
    }
}

impl ParsingService {
    pub fn new(
        series: Arc<dyn SeriesFinder>,
        episodes: Arc<dyn EpisodeFinder>,
        scene_mappings: Arc<dyn SceneMappingSource>,
    ) -> Self {
        Self {
            series,
            episodes,
            scene_mappings,
        }
    }

    /// The scene-mapping source this service uses.
    pub fn scene_mappings(&self) -> &Arc<dyn SceneMappingSource> {
        &self.scene_mappings
    }

    /// Upstream `GetSeries(title)`.
    pub async fn get_series(&self, title: &str) -> PortResult<Option<Series>> {
        Ok(self.get_series_match(title).await?.series)
    }

    /// Upstream `GetSeriesMatch(title)`.
    pub async fn get_series_match(&self, title: &str) -> PortResult<FindSeriesResult> {
        let mut ambiguous = Vec::new();
        let mut result = self.find_series_by_title(title, &mut ambiguous).await?;

        if result.series.is_none() && !ambiguous.is_empty() {
            debug!(
                "Title {} matches multiple series: {}",
                title,
                ambiguous
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            result.ambiguous_series = ambiguous;
        }

        Ok(result)
    }

    async fn find_series_by_title(
        &self,
        title: &str,
        ambiguous: &mut Vec<Series>,
    ) -> PortResult<FindSeriesResult> {
        let Some(parsed) = parse_title(title) else {
            let matches = self.series.find_all_by_title(title).await?;
            return Ok(FindSeriesResult::create(
                select_title_match(matches, Some(ambiguous)),
                SeriesMatchType::Title,
            ));
        };

        let first_season = parsed.season_numbers.first().copied().unwrap_or(-1);
        let tvdb_id = self
            .scene_mappings
            .find_tvdb_id(&parsed.series_title, &parsed.release_title, first_season)
            .await?;

        if let Some(tvdb_id) = tvdb_id {
            return Ok(FindSeriesResult::create(
                self.series.find_by_tvdb_id(tvdb_id).await?,
                SeriesMatchType::Alias,
            ));
        }

        let matches = self.series.find_all_by_title(&parsed.series_title).await?;
        let mut series = select_title_match(matches, Some(ambiguous));

        if series.is_none() {
            series = self.get_series_by_all_titles(&parsed, ambiguous).await?;
        }

        if series.is_none() {
            let info = &parsed.series_title_info;
            let matches = self
                .series
                .find_all_by_title_and_year(&info.title_without_year, info.year)
                .await?;
            series = select_title_match(matches, Some(ambiguous));
        }

        Ok(FindSeriesResult::create(series, SeriesMatchType::Title))
    }

    /// Upstream `GetSeriesByAllTitles`: every title of an `A AKA B` release
    /// must resolve to the same TVDB id.
    async fn get_series_by_all_titles(
        &self,
        parsed: &ParsedEpisodeInfo,
        ambiguous: &mut Vec<Series>,
    ) -> PortResult<Option<Series>> {
        let year = parsed.series_title_info.year;
        let first_season = parsed.season_numbers.first().copied().unwrap_or(-1);
        let mut found_series: Option<Series> = None;
        let mut found_tvdb_id: Option<i32> = None;

        for title in &parsed.series_title_info.all_titles {
            let series = if year > 0 {
                let matches = self.series.find_all_by_title_and_year(title, year).await?;
                match select_title_match(matches, Some(ambiguous)) {
                    Some(series) => Some(series),
                    // Fall back to title + year being part of the title, this will allow
                    // matching series with the same name that include the year in the title.
                    None => {
                        let matches = self
                            .series
                            .find_all_by_title(&format!("{title} {year}"))
                            .await?;
                        select_title_match(matches, Some(ambiguous))
                    }
                }
            } else {
                let matches = self.series.find_all_by_title(title).await?;
                select_title_match(matches, Some(ambiguous))
            };

            let tvdb_id = match &series {
                Some(series) => Some(series.tvdb_id),
                None => {
                    self.scene_mappings
                        .find_tvdb_id(title, &parsed.release_title, first_season)
                        .await?
                }
            };

            let Some(tvdb_id) = tvdb_id else {
                trace!("Title {} not matching any series.", title);
                continue;
            };

            if let Some(found) = found_tvdb_id {
                if found != tvdb_id {
                    trace!(
                        "Title {} both matches tvdbid {} and {}, no series selected.",
                        parsed.series_title,
                        found,
                        tvdb_id
                    );
                    return Ok(None);
                }
            }

            if found_series.is_none() {
                found_series = series;
            }
            found_tvdb_id = Some(tvdb_id);
        }

        if found_series.is_none() {
            if let Some(tvdb_id) = found_tvdb_id {
                found_series = self.series.find_by_tvdb_id(tvdb_id).await?;
            }
        }

        Ok(found_series)
    }

    /// Upstream `GetSeriesAliasTitleAndYear`.
    async fn get_series_alias_title_and_year(
        &self,
        parsed: &ParsedEpisodeInfo,
    ) -> PortResult<Option<Series>> {
        let info = &parsed.series_title_info;
        let first_season = parsed.season_numbers.first().copied().unwrap_or(-1);
        let tvdb_id = self
            .scene_mappings
            .find_tvdb_id(
                &info.title_without_year,
                &parsed.release_title,
                first_season,
            )
            .await?;

        if let Some(tvdb_id) = tvdb_id {
            if let Some(series) = self.series.find_by_tvdb_id(tvdb_id).await? {
                if series.year == info.year {
                    return Ok(Some(series));
                }
            }
        }

        Ok(None)
    }

    /// Upstream `Map(parsedEpisodeInfo, tvdbId, tvRageId, imdbId,
    /// searchCriteria)`. Ids of `0` / a blank IMDb id mean "unknown".
    pub async fn map(
        &self,
        parsed: &ParsedEpisodeInfo,
        tvdb_id: i32,
        tv_rage_id: i32,
        imdb_id: Option<&str>,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode> {
        self.map_internal(parsed, tvdb_id, tv_rage_id, imdb_id, None, search_criteria)
            .await
    }

    /// Upstream `Map(parsedEpisodeInfo, series)`.
    pub async fn map_to_series(
        &self,
        parsed: &ParsedEpisodeInfo,
        series: &Series,
    ) -> PortResult<RemoteEpisode> {
        self.map_internal(parsed, 0, 0, None, Some(series.clone()), None)
            .await
    }

    /// Upstream `Map(parsedEpisodeInfo, seriesId, episodeIds)`.
    pub async fn map_to_episodes(
        &self,
        parsed: &ParsedEpisodeInfo,
        series_id: SeriesId,
        episode_ids: &[EpisodeId],
    ) -> PortResult<RemoteEpisode> {
        Ok(RemoteEpisode {
            parsed_episode_info: parsed.clone(),
            series: self.series.get_series(series_id).await?,
            episodes: self.episodes.episodes_by_ids(episode_ids).await?,
            ..Default::default()
        })
    }

    async fn map_internal(
        &self,
        parsed: &ParsedEpisodeInfo,
        tvdb_id: i32,
        tv_rage_id: i32,
        imdb_id: Option<&str>,
        series: Option<Series>,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode> {
        let season_number = parsed.season_numbers.first().copied();
        let scene_mapping = self
            .scene_mappings
            .find_scene_mapping(
                &parsed.series_title,
                &parsed.release_title,
                season_number.unwrap_or(-1),
            )
            .await?;

        let mut remote = RemoteEpisode {
            parsed_episode_info: parsed.clone(),
            scene_mapping: scene_mapping.clone(),
            mapped_season_number: season_number,
            ..Default::default()
        };

        // For now we just detect tvdb vs scene, but we can do multiple 'origins' in the future.
        let mut scene_source = true;
        if let Some(mapping) = &scene_mapping {
            remote.mapped_season_number =
                map_season_number(mapping, season_number, parsed.is_season_title);

            if mapping.scene_origin.as_deref() == Some("tvdb") {
                scene_source = false;
            }
        }

        let mut series = series;
        if series.is_none() {
            if let Some(found) = self
                .find_series(
                    parsed,
                    tvdb_id,
                    tv_rage_id,
                    imdb_id,
                    scene_mapping.as_ref(),
                    search_criteria,
                )
                .await?
            {
                series = found.series;
                remote.series_match_type = found.match_type;
                remote.ambiguous_series = found.ambiguous_series;
            }
        }

        if let Some(series) = series {
            // Non-official order doesn't support remapped season numbers, clearing it out.
            if !uses_official_season_order(&series) {
                if season_number.is_some() {
                    remote.mapped_season_number = season_number;
                }
                remote.scene_mapping = None;
                scene_source = false;
            }

            if let Some(mapped) = remote.mapped_season_number {
                if validate_for_series_type(parsed, &series, true) {
                    remote.episodes = self
                        .get_episodes_internal(
                            parsed,
                            &series,
                            mapped,
                            scene_source,
                            search_criteria,
                        )
                        .await?;
                }
            }

            remote.series = Some(series);
        }

        remote.languages = parsed.languages.clone();

        if let Some(criteria) = search_criteria {
            let requested: HashSet<EpisodeId> = criteria.episodes.iter().map(|e| e.id).collect();
            remote.episode_requested = remote.episodes.iter().any(|e| requested.contains(&e.id));
        }

        Ok(remote)
    }

    /// Upstream `GetEpisodes(parsedEpisodeInfo, series, sceneSource,
    /// searchCriteria)`.
    pub async fn get_episodes(
        &self,
        parsed: &ParsedEpisodeInfo,
        series: &Series,
        scene_source: bool,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Vec<Episode>> {
        if scene_source {
            let remote = self
                .map_internal(parsed, 0, 0, None, Some(series.clone()), search_criteria)
                .await?;
            return Ok(remote.episodes);
        }

        let Some(&first_season) = parsed.season_numbers.first() else {
            return Ok(Vec::new());
        };

        self.get_episodes_internal(parsed, series, first_season, scene_source, search_criteria)
            .await
    }

    async fn get_episodes_internal(
        &self,
        parsed: &ParsedEpisodeInfo,
        series: &Series,
        mapped_season_number: i32,
        scene_source: bool,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Vec<Episode>> {
        if parsed.full_season {
            if parsed.is_multi_season() {
                return self
                    .get_multi_season_episodes(parsed, series, scene_source)
                    .await;
            }
            return self
                .get_season_episodes(series, mapped_season_number, scene_source)
                .await;
        }

        if parsed.is_daily() {
            let air_date = parsed.air_date.as_deref().unwrap_or_default();
            let episode = self
                .get_daily_episode(series, air_date, parsed.daily_part, search_criteria)
                .await?;
            return Ok(episode.into_iter().collect());
        }

        if parsed.is_absolute_numbering() {
            return self
                .get_anime_episodes(series, parsed, mapped_season_number, scene_source)
                .await;
        }

        if parsed.is_possible_scene_season_special() {
            if let Some(special) = self
                .parse_special_episode_title_for_series(Some(parsed), &parsed.release_title, series)
                .await?
            {
                if let Some(&special_season) = special.season_numbers.first() {
                    // Use the season number and disable scene source since the season/episode
                    // numbers that were returned are not scene numbers.
                    return self
                        .get_standard_episodes(
                            series,
                            &special,
                            special_season,
                            false,
                            search_criteria,
                        )
                        .await;
                }
            }
        }

        if parsed.special && mapped_season_number != 0 {
            return Ok(Vec::new());
        }

        self.get_standard_episodes(
            series,
            parsed,
            mapped_season_number,
            scene_source,
            search_criteria,
        )
        .await
    }

    /// Upstream `ParseSpecialEpisodeTitle(parsedEpisodeInfo, releaseTitle,
    /// tvdbId, tvRageId, imdbId, searchCriteria)`.
    pub async fn parse_special_episode_title(
        &self,
        parsed: Option<&ParsedEpisodeInfo>,
        release_title: &str,
        tvdb_id: i32,
        tv_rage_id: i32,
        imdb_id: Option<&str>,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Option<ParsedEpisodeInfo>> {
        if let Some(criteria) = search_criteria {
            let criteria_series = &criteria.series;
            let matches_criteria = (tvdb_id != 0 && tvdb_id == criteria_series.tvdb_id)
                || (tv_rage_id != 0 && tv_rage_id == criteria_series.tv_rage_id)
                || (!is_blank(imdb_id) && imdb_id == criteria_series.imdb_id.as_deref());

            if matches_criteria {
                return self
                    .parse_special_episode_title_for_series(parsed, release_title, criteria_series)
                    .await;
            }
        }

        let mut series = self.get_series(release_title).await?;

        if series.is_none() {
            series = self.series.find_by_title_inexact(release_title).await?;
        }

        if series.is_none() && tvdb_id > 0 {
            series = self.series.find_by_tvdb_id(tvdb_id).await?;
        }

        let series_title = parsed.map(|p| p.series_title.as_str());

        if series.is_none() && tv_rage_id > 0 {
            let matches = self.series.find_by_tv_rage_id(tv_rage_id).await?;
            series = select_series(matches, series_title, None);
        }

        if series.is_none() {
            if let Some(imdb_id) = imdb_id.filter(|id| !id.trim().is_empty()) {
                let matches = self.series.find_by_imdb_id(imdb_id).await?;
                series = select_series(matches, series_title, None);
            }
        }

        let Some(series) = series else {
            debug!("No matching series {}", release_title);
            return Ok(None);
        };

        self.parse_special_episode_title_for_series(parsed, release_title, &series)
            .await
    }

    /// Upstream `ParseSpecialEpisodeTitle(parsedEpisodeInfo, releaseTitle,
    /// series)`: finds a season-0 episode whose title appears in the release
    /// title.
    pub async fn parse_special_episode_title_for_series(
        &self,
        parsed: Option<&ParsedEpisodeInfo>,
        release_title: &str,
        series: &Series,
    ) -> PortResult<Option<ParsedEpisodeInfo>> {
        // SxxE00 episodes are sometimes mapped via TheXEM, don't use episode title parsing in that case.
        if let Some(parsed) = parsed {
            if parsed.is_possible_scene_season_special() && series.use_scene_numbering {
                let season = parsed.season_numbers.first().copied().unwrap_or(0);
                if !self
                    .episodes
                    .find_episodes_by_scene_numbering(series.id, season, 0)
                    .await?
                    .is_empty()
                {
                    return Ok(Some(parsed.clone()));
                }
            }
        }

        // Find special episode in series season 0.
        let Some(episode) = self
            .episodes
            .find_episode_by_title(series.id, 0, release_title)
            .await?
        else {
            return Ok(None);
        };

        let info = ParsedEpisodeInfo {
            release_title: release_title.to_string(),
            series_title: series.title.clone(),
            series_title_info: SeriesTitleInfo {
                title: series.title.clone(),
                ..Default::default()
            },
            season_numbers: vec![episode.season_number],
            episode_numbers: vec![episode.episode_number],
            full_season: false,
            quality: sonarr_parser::quality::parse_quality(release_title),
            release_group: parse_release_group(release_title),
            languages: sonarr_parser::language::parse_languages(release_title),
            special: true,
            ..Default::default()
        };

        debug!(
            "Found special episode {} for title '{}'",
            info, release_title
        );
        Ok(Some(info))
    }

    async fn get_season_episodes(
        &self,
        series: &Series,
        mapped_season_number: i32,
        scene_source: bool,
    ) -> PortResult<Vec<Episode>> {
        if series.use_scene_numbering && scene_source {
            let episodes = self
                .episodes
                .episodes_by_scene_season(series.id, mapped_season_number)
                .await?;

            // If episodes were found by the scene season number return them, otherwise fallback
            // to look-up by season number.
            if !episodes.is_empty() {
                return Ok(episodes);
            }
        }

        self.episodes
            .episodes_by_season(series.id, mapped_season_number)
            .await
    }

    async fn get_multi_season_episodes(
        &self,
        parsed: &ParsedEpisodeInfo,
        series: &Series,
        scene_source: bool,
    ) -> PortResult<Vec<Episode>> {
        let scene_mappings = if scene_source {
            self.scene_mappings
                .find_scene_mappings(
                    &parsed.series_title,
                    &parsed.release_title,
                    series.tvdb_id,
                    &parsed.season_numbers,
                )
                .await?
        } else {
            Default::default()
        };

        let series_episodes = self.episodes.episodes_by_series(series.id).await?;
        let mut episodes: Vec<Episode> = Vec::new();
        let mut seen: HashSet<EpisodeId> = HashSet::new();

        for &season_number in &parsed.season_numbers {
            let mut mapped_season_number = season_number;
            let mut season_scene_source = scene_source;

            if let Some(mapping) = scene_mappings.get(&season_number) {
                mapped_season_number =
                    map_season_number(mapping, Some(season_number), false).unwrap_or(season_number);
                season_scene_source = mapping.scene_origin.as_deref() != Some("tvdb");
            }

            let mut season_episodes: Vec<&Episode> =
                if series.use_scene_numbering && season_scene_source {
                    series_episodes
                        .iter()
                        .filter(|e| e.scene_season_number == Some(mapped_season_number))
                        .collect()
                } else {
                    Vec::new()
                };

            if season_episodes.is_empty() {
                season_episodes = series_episodes
                    .iter()
                    .filter(|e| e.season_number == mapped_season_number)
                    .collect();
            }

            for episode in season_episodes {
                if seen.insert(episode.id) {
                    episodes.push(episode.clone());
                }
            }
        }

        Ok(episodes)
    }

    /// Upstream `FindSeries`.
    async fn find_series(
        &self,
        parsed: &ParsedEpisodeInfo,
        tvdb_id: i32,
        tv_rage_id: i32,
        imdb_id: Option<&str>,
        scene_mapping: Option<&SceneMapping>,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Option<FindSeriesResult>> {
        if let Some(mapping) = scene_mapping {
            if let Some(criteria) = search_criteria {
                if criteria.series.tvdb_id == mapping.tvdb_id {
                    return Ok(Some(FindSeriesResult::new(
                        Some(criteria.series.clone()),
                        SeriesMatchType::Alias,
                    )));
                }
            }

            return Ok(match self.series.find_by_tvdb_id(mapping.tvdb_id).await? {
                Some(series) => Some(FindSeriesResult::new(Some(series), SeriesMatchType::Alias)),
                None => {
                    debug!("No matching series {}", parsed.series_title);
                    None
                }
            });
        }

        let imdb_id = imdb_id.filter(|id| !id.trim().is_empty());

        if let Some(criteria) = search_criteria {
            let criteria_series = &criteria.series;
            let clean_title = clean_series_title(&parsed.series_title);

            if let Some(original) = criteria_series
                .clean_original_title
                .as_deref()
                .filter(|t| !t.trim().is_empty())
            {
                if original == clean_title {
                    return Ok(Some(FindSeriesResult::new(
                        Some(criteria_series.clone()),
                        SeriesMatchType::Title,
                    )));
                }
            }

            if criteria_series.clean_title == clean_title {
                return Ok(Some(FindSeriesResult::new(
                    Some(criteria_series.clone()),
                    SeriesMatchType::Title,
                )));
            }

            if tvdb_id > 0 && tvdb_id == criteria_series.tvdb_id {
                debug!(
                    "Found matching series by TVDB ID {}, an alias may be needed for: {}",
                    tvdb_id, parsed.series_title
                );
                return Ok(Some(FindSeriesResult::new(
                    Some(criteria_series.clone()),
                    SeriesMatchType::Id,
                )));
            }

            if tv_rage_id > 0 && tv_rage_id == criteria_series.tv_rage_id && tvdb_id <= 0 {
                debug!(
                    "Found matching series by TVRage ID {}, an alias may be needed for: {}",
                    tv_rage_id, parsed.series_title
                );
                return Ok(Some(FindSeriesResult::new(
                    Some(criteria_series.clone()),
                    SeriesMatchType::Id,
                )));
            }

            if let Some(imdb_id) = imdb_id {
                if Some(imdb_id) == criteria_series.imdb_id.as_deref() && tvdb_id <= 0 {
                    debug!(
                        "Found matching series by IMDb ID {}, an alias may be needed for: {}",
                        imdb_id, parsed.series_title
                    );
                    return Ok(Some(FindSeriesResult::new(
                        Some(criteria_series.clone()),
                        SeriesMatchType::Id,
                    )));
                }
            }
        }

        let mut ambiguous: Vec<Series> = Vec::new();
        let mut match_type = SeriesMatchType::Unknown;

        let matches = self.series.find_all_by_title(&parsed.series_title).await?;
        let mut series = select_title_match(matches, Some(&mut ambiguous));

        if series.is_some() {
            match_type = SeriesMatchType::Title;
        }

        if series.is_none() {
            // Upstream only skips this when `AllTitles` is null; an empty list
            // matches nothing either way.
            series = self
                .get_series_by_all_titles(parsed, &mut ambiguous)
                .await?;
            match_type = SeriesMatchType::Title;
        }

        if series.is_none() && parsed.series_title_info.year > 0 {
            let info = &parsed.series_title_info;
            let matches = self
                .series
                .find_all_by_title_and_year(&info.title_without_year, info.year)
                .await?;
            series = select_title_match(matches, Some(&mut ambiguous));
            match_type = SeriesMatchType::Title;

            if series.is_none() {
                series = self.get_series_alias_title_and_year(parsed).await?;
                match_type = SeriesMatchType::Alias;
            }
        }

        if series.is_none() && tvdb_id > 0 {
            series = self.series.find_by_tvdb_id(tvdb_id).await?;

            if series.is_some() {
                debug!(
                    "Found matching series by TVDB ID {}, an alias may be needed for: {}",
                    tvdb_id, parsed.series_title
                );
                match_type = SeriesMatchType::Id;
            }
        }

        if series.is_none() && tv_rage_id > 0 && tvdb_id <= 0 {
            let matches = self.series.find_by_tv_rage_id(tv_rage_id).await?;
            series = select_series(matches, Some(&parsed.series_title), Some(&mut ambiguous));

            if series.is_some() {
                debug!(
                    "Found matching series by TVRage ID {}, an alias may be needed for: {}",
                    tv_rage_id, parsed.series_title
                );
                match_type = SeriesMatchType::Id;
            }
        }

        if series.is_none() && tvdb_id <= 0 {
            if let Some(imdb_id) = imdb_id {
                let matches = self.series.find_by_imdb_id(imdb_id).await?;
                series = select_series(matches, Some(&parsed.series_title), Some(&mut ambiguous));

                if series.is_some() {
                    debug!(
                        "Found matching series by IMDb ID {}, an alias may be needed for: {}",
                        imdb_id, parsed.series_title
                    );
                    match_type = SeriesMatchType::Id;
                }
            }
        }

        match series {
            Some(series) => Ok(Some(FindSeriesResult::new(Some(series), match_type))),
            None if !ambiguous.is_empty() => {
                debug!(
                    "Unable to select a series for {}, matches multiple series: {}",
                    parsed.series_title,
                    ambiguous
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                Ok(Some(FindSeriesResult {
                    series: None,
                    match_type: SeriesMatchType::Unknown,
                    ambiguous_series: ambiguous,
                }))
            }
            None => {
                debug!("No matching series {}", parsed.series_title);
                Ok(None)
            }
        }
    }

    async fn get_daily_episode(
        &self,
        series: &Series,
        air_date: &str,
        part: Option<i32>,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Option<Episode>> {
        if let Some(criteria) = search_criteria {
            if let Some(episode) = single_or_none(&criteria.episodes, air_date, |e| {
                e.air_date.as_deref() == Some(air_date)
            })? {
                return Ok(Some(episode.clone()));
            }
        }

        self.episodes
            .find_episode_by_air_date(series.id, air_date, part)
            .await
    }

    async fn get_anime_episodes(
        &self,
        series: &Series,
        parsed: &ParsedEpisodeInfo,
        _season_number: i32,
        scene_source: bool,
    ) -> PortResult<Vec<Episode>> {
        let mut result = Vec::new();

        let scene_season_number = self
            .scene_mappings
            .get_scene_season_number(&parsed.series_title, &parsed.release_title)
            .await?;

        for &absolute in &parsed.absolute_episode_numbers {
            let mut episodes: Vec<Episode> = Vec::new();

            if parsed.special {
                episodes.extend(self.episodes.find_episode(series.id, 0, absolute).await?);
            } else if scene_source {
                // Is there a reason why we excluded season 1 from this handling before?
                // Might have something to do with the scene name to season number check.
                // If this needs to be reverted tests will need to be added.
                if let Some(scene_season) = scene_season_number {
                    episodes = self
                        .episodes
                        .find_episodes_by_scene_numbering(series.id, scene_season, absolute)
                        .await?;

                    if episodes.is_empty() {
                        episodes.extend(
                            self.episodes
                                .find_episode(series.id, scene_season, absolute)
                                .await?,
                        );
                    }
                } else if parsed.season_number() > 1 && parsed.episode_numbers.is_empty() {
                    let season = parsed.season_number();
                    episodes = self
                        .episodes
                        .find_episodes_by_scene_numbering(series.id, season, absolute)
                        .await?;

                    if episodes.is_empty() {
                        episodes.extend(
                            self.episodes
                                .find_episode(series.id, season, absolute)
                                .await?,
                        );
                    }
                } else {
                    episodes = self
                        .episodes
                        .find_episodes_by_scene_absolute(series.id, absolute)
                        .await?;

                    // Don't allow multiple results without a scene name mapping.
                    if episodes.len() > 1 {
                        episodes.clear();
                    }
                }
            }

            if episodes.is_empty() {
                episodes.extend(
                    self.episodes
                        .find_episode_by_absolute(series.id, absolute)
                        .await?,
                );
            }

            for episode in episodes {
                debug!(
                    "Using absolute episode number {} for: {} - TVDB: {}x{:02}",
                    absolute, series.title, episode.season_number, episode.episode_number
                );
                result.push(episode);
            }
        }

        Ok(result)
    }

    async fn get_standard_episodes(
        &self,
        series: &Series,
        parsed: &ParsedEpisodeInfo,
        mapped_season_number: i32,
        scene_source: bool,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Vec<Episode>> {
        let mut result = Vec::new();
        let parsed_season = parsed.season_numbers.first().copied().unwrap_or(-1);

        for &episode_number in &parsed.episode_numbers {
            if series.use_scene_numbering && scene_source {
                let mut episodes: Vec<Episode> = match search_criteria {
                    Some(criteria) => criteria
                        .episodes
                        .iter()
                        .filter(|e| {
                            e.scene_season_number == Some(parsed_season)
                                && e.scene_episode_number == Some(episode_number)
                        })
                        .cloned()
                        .collect(),
                    None => Vec::new(),
                };

                if episodes.is_empty() {
                    episodes = self
                        .episodes
                        .find_episodes_by_scene_numbering(
                            series.id,
                            mapped_season_number,
                            episode_number,
                        )
                        .await?;
                }

                if let Some(first) = episodes.first() {
                    debug!(
                        "Using Scene to TVDB Mapping for: {} - Scene: {}x{:02} - TVDB: {}",
                        series.title,
                        first.scene_season_number.unwrap_or_default(),
                        first.scene_episode_number.unwrap_or_default(),
                        episodes
                            .iter()
                            .map(|e| format!("{}x{:02}", e.season_number, e.episode_number))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    result.extend(episodes);
                    continue;
                }
            }

            let mut episode = None;

            if let Some(criteria) = search_criteria {
                episode = single_or_none(
                    &criteria.episodes,
                    &format!("{mapped_season_number}x{episode_number:02}"),
                    |e| {
                        e.season_number == mapped_season_number
                            && e.episode_number == episode_number
                    },
                )?
                .cloned();
            }

            if episode.is_none() {
                episode = self
                    .episodes
                    .find_episode(series.id, mapped_season_number, episode_number)
                    .await?;
            }

            match episode {
                Some(episode) => result.push(episode),
                None => debug!("Unable to find {}", parsed),
            }
        }

        Ok(result)
    }
}
