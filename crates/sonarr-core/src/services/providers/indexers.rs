//! Indexer selection (upstream `IndexerFactory.RssEnabled`,
//! `AutomaticSearchEnabled`, `InteractiveSearchEnabled`, `ResolveIndexer`)
//! and RSS-sync bookkeeping.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use sonarr_indexers::Indexer;

use super::kinds::IndexerKind;
use super::status::ProviderStatusService;
use super::{
    instances, tags_match, IndexerDefinition, ProviderError, ProviderResult, ProviderService,
};

/// A configured indexer with its live instance.
#[derive(Clone)]
pub struct LiveIndexer {
    pub definition: IndexerDefinition,
    pub indexer: Arc<dyn Indexer>,
}

impl std::fmt::Debug for LiveIndexer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveIndexer")
            .field("id", &self.definition.id)
            .field("name", &self.definition.name)
            .finish_non_exhaustive()
    }
}

/// Which capability an indexer must have enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexerUse {
    Rss,
    AutomaticSearch,
    InteractiveSearch,
}

impl ProviderService<IndexerKind> {
    /// The live instance of `definition` (cached per id and settings).
    pub async fn instance(
        &self,
        definition: &IndexerDefinition,
    ) -> ProviderResult<Arc<dyn Indexer>> {
        instances::indexer_instance(self.env(), definition).await
    }

    /// Upstream `FindByName` (exact, case-sensitive).
    pub async fn find_by_name(&self, name: &str) -> ProviderResult<Option<IndexerDefinition>> {
        Ok(self.all().await?.into_iter().find(|d| d.name == name))
    }

    /// Upstream `GetAvailableProviders` filtered to `usage`, without
    /// blocked indexers when `filter_blocked`, and to indexers whose tags
    /// match `tags` when given (no tags = all series).
    pub async fn enabled_for(
        &self,
        usage: IndexerUse,
        filter_blocked: bool,
        tags: Option<&BTreeSet<i32>>,
    ) -> ProviderResult<Vec<LiveIndexer>> {
        let blocked: HashSet<i32> = if filter_blocked {
            ProviderStatusService::indexers(self.ctx())
                .blocked_providers()
                .await?
                .into_iter()
                .map(|s| s.provider_id)
                .collect()
        } else {
            HashSet::new()
        };
        let mut out = Vec::new();
        for d in self.all().await? {
            let wanted = match usage {
                IndexerUse::Rss => d.extra.enable_rss,
                IndexerUse::AutomaticSearch => d.extra.enable_automatic_search,
                IndexerUse::InteractiveSearch => d.extra.enable_interactive_search,
            };
            if !wanted || blocked.contains(&d.id) {
                continue;
            }
            if tags.is_some_and(|t| !tags_match(&d.tags, t)) {
                continue;
            }
            let Ok(indexer) = self.instance(&d).await else {
                tracing::warn!(indexer = %d.name, "skipping indexer with unusable settings");
                continue;
            };
            // Upstream `Active()`: only indexers with valid settings.
            if !indexer.validate().is_valid() {
                continue;
            }
            out.push(LiveIndexer {
                definition: d,
                indexer,
            });
        }
        Ok(out)
    }

    /// Upstream `RssEnabled`.
    pub async fn rss_enabled(&self, filter_blocked: bool) -> ProviderResult<Vec<LiveIndexer>> {
        self.enabled_for(IndexerUse::Rss, filter_blocked, None)
            .await
    }

    /// Upstream `AutomaticSearchEnabled`.
    pub async fn automatic_search_enabled(
        &self,
        filter_blocked: bool,
    ) -> ProviderResult<Vec<LiveIndexer>> {
        self.enabled_for(IndexerUse::AutomaticSearch, filter_blocked, None)
            .await
    }

    /// Upstream `InteractiveSearchEnabled`.
    pub async fn interactive_search_enabled(
        &self,
        filter_blocked: bool,
    ) -> ProviderResult<Vec<LiveIndexer>> {
        self.enabled_for(IndexerUse::InteractiveSearch, filter_blocked, None)
            .await
    }

    /// Upstream `ResolveIndexer(id, name)`.
    pub async fn resolve_indexer(
        &self,
        id: Option<i32>,
        name: Option<&str>,
    ) -> ProviderResult<Option<IndexerDefinition>> {
        let all = self.all().await?;
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        let by_name = name.and_then(|n| all.iter().find(|d| d.name.eq_ignore_ascii_case(n)));
        let id = id.filter(|i| *i > 0);
        let by_id = id.and_then(|i| all.iter().find(|d| d.id == i));
        if let (Some(i), None) = (id, by_id) {
            return Err(ProviderError::Unavailable(format!(
                "Indexer with ID '{i}' could not be found"
            )));
        }
        if let (Some(n), None) = (name, by_name) {
            tracing::warn!("Indexer with name '{n}' could not be found");
            return Ok(None);
        }
        if let (Some(a), Some(b)) = (by_name, by_id) {
            if a.id != b.id {
                return Err(ProviderError::Unavailable(format!(
                    "Indexer with name '{}' does not match indexer with ID '{}'",
                    name.unwrap_or_default(),
                    b.id
                )));
            }
        }
        Ok(by_id.or(by_name).cloned())
    }

    /// Persists the indexer's RSS-sync position after `fetch_recent`
    /// (upstream `IndexerStatusService.UpdateRssSyncStatus`).
    pub async fn save_rss_sync_position(&self, live: &LiveIndexer) -> ProviderResult<()> {
        let release = live.indexer.last_rss_sync_release();
        ProviderStatusService::indexers(self.ctx())
            .update_rss_sync_status(live.definition.id, release.as_ref())
            .await
    }
}
