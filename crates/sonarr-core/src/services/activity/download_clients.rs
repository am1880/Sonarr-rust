//! The enabled download clients (upstream `IDownloadClientFactory
//! .DownloadHandlingEnabled()` / `IProvideDownloadClient.Get`), built from
//! the `DownloadClients` rows with [`sonarr_download::create_download_client`].
//!
//! Clients keep per-instance state (sessions, cookies), so instances are
//! cached per process in [`AppContext::extensions`] and rebuilt only when
//! their row changes. A private copy until the providers area shares its
//! client factory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sonarr_db::repositories::providers::{DownloadClientRepository, DownloadClientRow};
use sonarr_download::ClientPorts;
/// Download client types callers (and tests) need to supply or inspect
/// clients without depending on `sonarr-download` directly.
pub use sonarr_download::{
    DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadClientInfo,
    DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus,
    DownloadProtocol as ClientProtocol, RemoteRelease, ValidationFailure,
};

use super::blocklist::BlocklistService;
use super::error::ActivityResult;
use crate::app::AppContext;

struct Entry {
    row: Option<DownloadClientRow>,
    client: Arc<dyn DownloadClient>,
}

/// Process-wide cache of client instances, keyed by definition id.
#[derive(Default)]
pub struct DownloadClientCache {
    entries: Mutex<HashMap<i32, Entry>>,
}

impl DownloadClientCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<i32, Entry>> {
        match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

fn cache(ctx: &AppContext) -> Arc<DownloadClientCache> {
    ctx.extensions().get_or_init(DownloadClientCache::default)
}

/// Uses `client` for the definition `id` instead of building one from its
/// row (tests, or a caller that already holds the instance). The row must
/// still exist and be enabled for the client to be used.
pub fn pin_client(ctx: &AppContext, id: i32, client: Arc<dyn DownloadClient>) {
    cache(ctx).lock().insert(id, Entry { row: None, client });
}

/// The definition fields a client is built with.
pub fn definition_of(row: &DownloadClientRow) -> DownloadClientDefinition {
    DownloadClientDefinition {
        id: row.id,
        name: row.name.clone(),
        priority: row.priority,
        remove_completed_downloads: row.remove_completed_downloads,
        remove_failed_downloads: row.remove_failed_downloads,
        tags: row.tags.iter().copied().collect(),
    }
}

fn instance(ctx: &AppContext, row: &DownloadClientRow) -> Option<Arc<dyn DownloadClient>> {
    let cache = cache(ctx);
    if let Some(entry) = cache.lock().get(&row.id) {
        if entry.row.is_none() || entry.row.as_ref() == Some(row) {
            return Some(entry.client.clone());
        }
    }
    let ports = ClientPorts {
        seed_config: None,
        blocklist: Some(Arc::new(BlocklistService::new(ctx))),
    };
    match sonarr_download::create_download_client(
        &row.implementation,
        definition_of(row),
        &row.settings,
        ctx.http().clone(),
        ports,
    ) {
        Ok(client) => {
            let client: Arc<dyn DownloadClient> = Arc::from(client);
            cache.lock().insert(
                row.id,
                Entry {
                    row: Some(row.clone()),
                    client: client.clone(),
                },
            );
            Some(client)
        }
        Err(e) => {
            tracing::warn!(client = %row.name, error = %e, "unable to create download client");
            None
        }
    }
}

/// Enabled clients, by priority then name.
pub async fn enabled_clients(ctx: &AppContext) -> ActivityResult<Vec<Arc<dyn DownloadClient>>> {
    let mut rows = DownloadClientRepository::new(ctx.main_db().pool())
        .all()
        .await?;
    rows.retain(|r| r.enable);
    rows.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.name.cmp(&b.name)));
    Ok(rows.iter().filter_map(|r| instance(ctx, r)).collect())
}

/// `IProvideDownloadClient.Get(id)`: the client of this definition, if it
/// exists (enabled or not).
pub async fn client_by_id(
    ctx: &AppContext,
    id: i32,
) -> ActivityResult<Option<Arc<dyn DownloadClient>>> {
    let row = DownloadClientRepository::new(ctx.main_db().pool())
        .find(id)
        .await?;
    Ok(row.as_ref().and_then(|r| instance(ctx, r)))
}
