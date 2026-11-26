//! Port implementations backed by the provider tables:
//!
//! - [`DbIndexerLookup`]: the decision engine's
//!   [`IndexerLookup`](crate::decision::ports::IndexerLookup) (tags,
//!   minimum seeders, blocked status) and the parser's
//!   [`IndexerSettingsLookup`](crate::parsing::ports::IndexerSettingsLookup)
//!   (`multiLanguages`);
//! - [`client_ports`]: the download crate's `ClientPorts` (seed goals from
//!   the grab's indexer, blocklisted torrent hashes).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use sonarr_db::repositories::media::{BlocklistRepository, DownloadHistoryRepository};

use super::fields::get_path;
use super::status::ProviderStatusService;
use super::{IndexerDefinition, IndexerService};
use crate::app::AppContext;
use crate::decision::ports::{IndexerInfo, IndexerLookup, IndexerStatus, PortResult};
use crate::ids::{IndexerId, TagId};
use crate::parsing::ports::{IndexerLanguageSettings, IndexerSettingsLookup};

/// Indexer definitions and status over the database.
#[derive(Debug, Clone)]
pub struct DbIndexerLookup {
    ctx: AppContext,
}

impl DbIndexerLookup {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }
}

fn indexer_info(d: &IndexerDefinition) -> IndexerInfo {
    IndexerInfo {
        id: IndexerId::from(d.id),
        name: d.name.clone(),
        tags: d.tags.iter().map(|t| TagId::from(*t)).collect(),
        minimum_seeders: get_path(&d.settings, "minimumSeeders")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok()),
    }
}

fn language_settings(d: &IndexerDefinition) -> IndexerLanguageSettings {
    IndexerLanguageSettings {
        multi_languages: get_path(&d.settings, "multiLanguages")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_i64)
                    .filter_map(|v| i32::try_from(v).ok())
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[async_trait]
impl IndexerLookup for DbIndexerLookup {
    async fn indexer(&self, id: IndexerId) -> PortResult<Option<IndexerInfo>> {
        let d = IndexerService::new(&self.ctx).find(id.get()).await?;
        Ok(d.as_ref().map(indexer_info))
    }

    async fn blocked_status(&self, id: IndexerId) -> PortResult<Option<IndexerStatus>> {
        let status = ProviderStatusService::indexers(&self.ctx)
            .repository()
            .find_by_provider_id(id.get())
            .await?;
        let now = Utc::now();
        Ok(status
            .filter(|s| s.disabled_till.is_some_and(|t| t > now))
            .map(|s| IndexerStatus {
                indexer_id: id,
                disabled_till: s.disabled_till,
            }))
    }
}

#[async_trait]
impl IndexerSettingsLookup for DbIndexerLookup {
    async fn find_indexer(&self, id: IndexerId) -> PortResult<Option<IndexerLanguageSettings>> {
        let d = IndexerService::new(&self.ctx).find(id.get()).await?;
        Ok(d.as_ref().map(language_settings))
    }

    async fn find_indexer_by_name(
        &self,
        name: &str,
    ) -> PortResult<Option<IndexerLanguageSettings>> {
        let d = IndexerService::new(&self.ctx).find_by_name(name).await?;
        Ok(d.as_ref().map(language_settings))
    }
}

/// Upstream `SeedConfigProvider.GetSeedConfiguration(indexerId,
/// fullSeason)`: the seed goals in the indexer's `seedCriteria` settings.
pub async fn indexer_seed_configuration(
    ctx: &AppContext,
    indexer_id: i32,
    full_season: bool,
) -> Option<sonarr_download::TorrentSeedConfiguration> {
    if indexer_id == 0 {
        return None;
    }
    let d = IndexerService::new(ctx).find(indexer_id).await.ok()??;
    let criteria = get_path(&d.settings, "seedCriteria")?;
    if !criteria.is_object() {
        return None;
    }
    let ratio = get_path(criteria, "seedRatio").and_then(Value::as_f64);
    let key = if full_season {
        "seasonPackSeedTime"
    } else {
        "seedTime"
    };
    let seed_time = get_path(criteria, key)
        .and_then(Value::as_u64)
        .map(|m| Duration::from_secs(m.saturating_mul(60)));
    Some(sonarr_download::TorrentSeedConfiguration { ratio, seed_time })
}

/// Upstream `DownloadSeedConfigProvider` over `DownloadHistory`.
struct DbSeedConfig {
    ctx: AppContext,
}

#[async_trait]
impl sonarr_download::SeedConfigProvider for DbSeedConfig {
    async fn get_seed_configuration(
        &self,
        info_hash: &str,
    ) -> Option<sonarr_download::TorrentSeedConfiguration> {
        let hash = info_hash.trim().to_uppercase();
        if hash.is_empty() {
            return None;
        }
        let history = DownloadHistoryRepository::new(self.ctx.main_db().pool())
            .find_by_download_id(&hash)
            .await
            .ok()?;
        // `GetLatestGrab`: the newest `DownloadGrabbed` (1) entry.
        let grab = history.into_iter().find(|h| h.event_type == 1)?;
        let title = grab
            .release
            .as_ref()
            .and_then(|r| get_path(r, "title"))
            .and_then(Value::as_str)?
            .to_string();
        let parsed = sonarr_parser::title::parse_title(&title)?;
        indexer_seed_configuration(&self.ctx, grab.indexer_id, parsed.full_season).await
    }
}

/// Upstream `BlocklistService.BlocklistedTorrentHash`.
struct DbBlocklist {
    ctx: AppContext,
}

#[async_trait]
impl sonarr_download::TorrentBlocklist for DbBlocklist {
    async fn is_blocklisted_torrent_hash(&self, series_id: i32, info_hash: &str) -> bool {
        BlocklistRepository::new(self.ctx.main_db().pool())
            .blocklisted_by_torrent_info_hash(series_id, info_hash)
            .await
            .map(|rows| {
                rows.iter().any(|r| {
                    r.torrent_info_hash
                        .as_deref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(info_hash))
                })
            })
            .unwrap_or(false)
    }
}

/// The ports every download client is built with.
pub fn client_ports(ctx: &AppContext) -> sonarr_download::ClientPorts {
    sonarr_download::ClientPorts {
        seed_config: Some(Arc::new(DbSeedConfig { ctx: ctx.clone() })),
        blocklist: Some(Arc::new(DbBlocklist { ctx: ctx.clone() })),
    }
}
