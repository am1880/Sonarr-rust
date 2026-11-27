//! The decision engine wired to the database: every
//! [`DecisionPorts`] port backed by the services that implement it, the
//! [`DiskLookup`] port over the local disk, and prioritisation with the
//! stored quality and delay profiles.

use std::sync::Arc;

use async_trait::async_trait;

use super::error::{ReleaseError, ReleaseResult};
use crate::app::AppContext;
use crate::decision::ports::{DiskLookup, PortResult};
use crate::decision::{
    prioritize_decisions, DecisionPorts, DecisionSettings, DownloadDecision, DownloadDecisionMaker,
    PrioritizationContext, TermMatcherService,
};
use crate::disk::local::LocalDiskProvider;
use crate::disk::provider::DiskProvider;
use crate::models::QualityProfile;
use crate::parsing::{InMemorySceneMappings, ParsingReleaseMapper, ParsingService};
use crate::services::activity::blocklist::BlocklistService;
use crate::services::activity::history::HistoryService;
use crate::services::activity::lookup::load_scene_mappings;
use crate::services::activity::queue::QueueService;
use crate::services::episodes::DbEpisodes;
use crate::services::providers::ports::DbIndexerLookup;
use crate::services::series::DbSeriesStore;
use crate::services::settings::{
    decision_settings, DbCustomFormatCalculator, QualityProfileService,
};

/// Upstream `IDiskProvider.GetAvailableSpace` / `FileExists` on the local
/// disk, off the async runtime.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalDiskLookup;

#[async_trait]
impl DiskLookup for LocalDiskLookup {
    async fn available_space(&self, path: &str) -> PortResult<Option<i64>> {
        let path = path.to_string();
        let space = tokio::task::spawn_blocking(move || {
            LocalDiskProvider::new().get_available_space(&path)
        })
        .await?;
        Ok(space.map(|s| i64::try_from(s).unwrap_or(i64::MAX)))
    }

    async fn file_exists(&self, path: &str) -> PortResult<bool> {
        let path = path.to_string();
        Ok(
            tokio::task::spawn_blocking(move || LocalDiskProvider::new().file_exists(&path))
                .await?,
        )
    }
}

/// The process-wide term matcher cache.
fn term_matcher(ctx: &AppContext) -> Arc<TermMatcherService> {
    ctx.extensions().get_or_init(TermMatcherService::new)
}

/// A [`ParsingService`] over the database and the stored scene mappings.
pub async fn parsing_service(ctx: &AppContext) -> ReleaseResult<ParsingService> {
    Ok(release_mapper(ctx).await?.parsing_service().clone())
}

async fn release_mapper(ctx: &AppContext) -> ReleaseResult<ParsingReleaseMapper> {
    let mappings = load_scene_mappings(ctx).await?;
    Ok(ParsingReleaseMapper::from_ports(
        Arc::new(DbSeriesStore::new(ctx.main_db().pool())),
        Arc::new(DbEpisodes::new(ctx)),
        Arc::new(InMemorySceneMappings::new(mappings)),
        Arc::new(DbIndexerLookup::new(ctx)),
    ))
}

/// Every port of the decision engine, backed by the database.
pub async fn decision_ports(ctx: &AppContext) -> ReleaseResult<DecisionPorts> {
    let episodes = Arc::new(DbEpisodes::new(ctx));
    let queue = Arc::new(QueueService::new(ctx));
    Ok(DecisionPorts {
        episodes: episodes.clone(),
        episode_files: episodes,
        quality_profiles: Arc::new(QualityProfileService::new(ctx)),
        history: Arc::new(HistoryService::new(ctx)),
        blocklist: Arc::new(BlocklistService::new(ctx)),
        indexers: Arc::new(DbIndexerLookup::new(ctx)),
        queue: queue.clone(),
        pending: queue,
        disk: Arc::new(LocalDiskLookup),
        custom_formats: Arc::new(DbCustomFormatCalculator::load(ctx).await?),
        release_mapper: Arc::new(release_mapper(ctx).await?),
        term_matcher: term_matcher(ctx),
    })
}

/// A decision run: the maker with every specification and real port, and
/// the settings snapshot it decides with.
#[derive(Debug, Clone)]
pub struct Decider {
    pub maker: DownloadDecisionMaker,
    pub settings: DecisionSettings,
}

impl Decider {
    /// Loads the ports and settings as of now.
    pub async fn load(ctx: &AppContext) -> ReleaseResult<Self> {
        Ok(Self {
            maker: DownloadDecisionMaker::with_all_specifications(decision_ports(ctx).await?),
            settings: decision_settings(ctx).await?,
        })
    }
}

/// Upstream `DownloadDecisionPriorizationService.PrioritizeDecisions` with
/// the stored quality and delay profiles.
pub async fn prioritize(
    ctx: &AppContext,
    decisions: Vec<DownloadDecision>,
    settings: &DecisionSettings,
) -> ReleaseResult<Vec<DownloadDecision>> {
    if decisions.is_empty() {
        return Ok(decisions);
    }
    let profiles: Vec<QualityProfile> = QualityProfileService::new(ctx).all().await?;
    Ok(prioritize_decisions(
        decisions,
        PrioritizationContext {
            download_propers_and_repacks: settings.config.download_propers_and_repacks,
            delay_profiles: &settings.delay_profiles,
            quality_profiles: &profiles,
            now: settings.now,
        },
    ))
}

impl From<tokio::task::JoinError> for ReleaseError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::Other(e.to_string())
    }
}
