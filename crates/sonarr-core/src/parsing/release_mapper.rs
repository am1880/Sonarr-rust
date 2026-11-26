//! [`ReleaseMapper`] (the decision engine's parsing port) implemented over
//! [`ParsingService`], the scene mappings and [`RemoteEpisodeAggregator`].

use std::sync::Arc;

use async_trait::async_trait;

use super::aggregation::RemoteEpisodeAggregator;
use super::ports::{EpisodeFinder, IndexerSettingsLookup, SceneMappingSource, SeriesFinder};
use super::service::ParsingService;
use crate::decision::ports::{PortResult, ReleaseMapper};
use crate::decision::search_criteria::SearchCriteria;
use crate::models::{ParsedEpisodeInfo, ReleaseInfo, RemoteEpisode};

/// The production [`ReleaseMapper`]: upstream `Parser`, `ParsingService`,
/// `SceneMappingService` and `RemoteEpisodeAggregationService` as the
/// decision maker uses them.
#[derive(Debug, Clone)]
pub struct ParsingReleaseMapper {
    parsing: ParsingService,
    aggregator: RemoteEpisodeAggregator,
}

impl ParsingReleaseMapper {
    pub fn new(parsing: ParsingService, aggregator: RemoteEpisodeAggregator) -> Self {
        Self {
            parsing,
            aggregator,
        }
    }

    /// Builds the parsing service and aggregator from their ports.
    pub fn from_ports(
        series: Arc<dyn SeriesFinder>,
        episodes: Arc<dyn EpisodeFinder>,
        scene_mappings: Arc<dyn SceneMappingSource>,
        indexers: Arc<dyn IndexerSettingsLookup>,
    ) -> Self {
        Self::new(
            ParsingService::new(series, episodes, scene_mappings),
            RemoteEpisodeAggregator::new(indexers),
        )
    }

    pub fn parsing_service(&self) -> &ParsingService {
        &self.parsing
    }
}

#[async_trait]
impl ReleaseMapper for ParsingReleaseMapper {
    fn parse_season_title(&self, title: &str) -> Option<ParsedEpisodeInfo> {
        sonarr_parser::title::parse_season_title(title)
    }

    async fn parse_special_episode_title(
        &self,
        parsed: Option<&ParsedEpisodeInfo>,
        release: &ReleaseInfo,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<Option<ParsedEpisodeInfo>> {
        self.parsing
            .parse_special_episode_title(
                parsed,
                &release.title,
                release.tvdb_id,
                release.tv_rage_id,
                release.imdb_id.as_deref(),
                search_criteria,
            )
            .await
    }

    async fn map(
        &self,
        parsed: &ParsedEpisodeInfo,
        release: &ReleaseInfo,
        search_criteria: Option<&SearchCriteria>,
    ) -> PortResult<RemoteEpisode> {
        let mut remote = self
            .parsing
            .map(
                parsed,
                release.tvdb_id,
                release.tv_rage_id,
                release.imdb_id.as_deref(),
                search_criteria,
            )
            .await?;
        remote.release = release.clone();
        Ok(remote)
    }

    async fn find_tvdb_id(
        &self,
        series_title: &str,
        release_title: &str,
        season_number: i32,
    ) -> PortResult<Option<i32>> {
        self.parsing
            .scene_mappings()
            .find_tvdb_id(series_title, release_title, season_number)
            .await
    }

    async fn augment(&self, remote_episode: &mut RemoteEpisode) -> PortResult<()> {
        self.aggregator.augment(remote_episode).await;
        Ok(())
    }
}
