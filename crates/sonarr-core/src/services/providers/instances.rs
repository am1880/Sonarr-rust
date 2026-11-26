//! Live provider instances, cached per definition id and configuration
//! hash in the context's extensions (download clients keep login cookies
//! and sessions, indexers their RSS-sync position). An update or delete
//! drops the entry; a changed definition also misses by hash.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use sonarr_download::DownloadClient;
use sonarr_indexers::Indexer;
use sonarr_notify::Notification;

use super::kinds::{DownloadClientExtra, IndexerExtra, NotificationExtra};
use super::service::ProviderEnvironment;
use super::status::ProviderStatusService;
use super::{ports, ProviderDefinition, ProviderError, ProviderResult};
use crate::app::AppContext;

/// Instances of one provider kind.
pub(crate) struct InstanceCache<T: ?Sized> {
    entries: Mutex<HashMap<i32, (u64, Arc<T>)>>,
}

impl<T: ?Sized> Default for InstanceCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl<T: ?Sized> InstanceCache<T> {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<i32, (u64, Arc<T>)>> {
        match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    pub(crate) fn get(&self, id: i32, hash: u64) -> Option<Arc<T>> {
        self.lock()
            .get(&id)
            .filter(|(h, _)| *h == hash)
            .map(|(_, v)| v.clone())
    }

    pub(crate) fn insert(&self, id: i32, hash: u64, value: Arc<T>) {
        if id > 0 {
            self.lock().insert(id, (hash, value));
        }
    }

    pub(crate) fn remove(&self, id: i32) {
        self.lock().remove(&id);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }
}

/// Hash of everything an instance is built from.
pub(crate) fn config_hash<X: std::fmt::Debug>(d: &ProviderDefinition<X>) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{d:?}").hash(&mut h);
    h.finish()
}

pub(crate) struct IndexerInstances(pub(crate) InstanceCache<dyn Indexer>);
pub(crate) struct DownloadClientInstances(pub(crate) InstanceCache<dyn DownloadClient>);
pub(crate) struct NotificationInstances(pub(crate) InstanceCache<dyn Notification>);
struct IndexerShared(sonarr_indexers::SharedState);
struct DownloadHttp(Option<reqwest::Client>);

pub(crate) fn indexer_cache(ctx: &AppContext) -> CacheRef<dyn Indexer, IndexerInstances> {
    CacheRef(
        ctx.extensions()
            .get_or_init(|| IndexerInstances(InstanceCache::default())),
        |c| &c.0,
    )
}

pub(crate) fn download_client_cache(
    ctx: &AppContext,
) -> CacheRef<dyn DownloadClient, DownloadClientInstances> {
    CacheRef(
        ctx.extensions()
            .get_or_init(|| DownloadClientInstances(InstanceCache::default())),
        |c| &c.0,
    )
}

pub(crate) fn notification_cache(
    ctx: &AppContext,
) -> CacheRef<dyn Notification, NotificationInstances> {
    CacheRef(
        ctx.extensions()
            .get_or_init(|| NotificationInstances(InstanceCache::default())),
        |c| &c.0,
    )
}

/// A handle on one cache in the extensions.
pub(crate) struct CacheRef<T: ?Sized, W>(Arc<W>, fn(&W) -> &InstanceCache<T>);

impl<T: ?Sized, W> std::ops::Deref for CacheRef<T, W> {
    type Target = InstanceCache<T>;
    fn deref(&self) -> &InstanceCache<T> {
        (self.1)(&self.0)
    }
}

fn shared_state(ctx: &AppContext) -> sonarr_indexers::SharedState {
    let http = ctx.http().clone();
    ctx.extensions()
        .get_or_init(|| IndexerShared(sonarr_indexers::SharedState::new(http)))
        .0
        .clone()
}

fn indexer_definition(d: &ProviderDefinition<IndexerExtra>) -> sonarr_indexers::IndexerDefinition {
    sonarr_indexers::IndexerDefinition {
        id: d.id,
        name: d.name.clone(),
        priority: d.extra.priority,
        season_search_maximum_single_episode_age: d.extra.season_search_maximum_single_episode_age,
    }
}

/// A fresh (uncached) indexer for `d`.
pub(crate) fn build_indexer(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<IndexerExtra>,
) -> ProviderResult<Box<dyn Indexer>> {
    sonarr_indexers::create_indexer(
        &d.implementation,
        indexer_definition(d),
        &d.settings,
        env.ctx.http().clone(),
        &shared_state(&env.ctx),
    )
    .map_err(|e| ProviderError::Invalid(e.to_string()))
}

/// The cached indexer for `d`, built (and its RSS-sync position restored
/// from `IndexerStatus`) on a miss.
pub(crate) async fn indexer_instance(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<IndexerExtra>,
) -> ProviderResult<Arc<dyn Indexer>> {
    let cache = indexer_cache(&env.ctx);
    let hash = config_hash(d);
    if let Some(i) = cache.get(d.id, hash) {
        return Ok(i);
    }
    let indexer: Arc<dyn Indexer> = Arc::from(build_indexer(env, d)?);
    if d.id > 0 {
        let last = ProviderStatusService::indexers(&env.ctx)
            .last_rss_sync_release_info(d.id)
            .await?;
        indexer.set_last_rss_sync_release(last);
    }
    cache.insert(d.id, hash, indexer.clone());
    Ok(indexer)
}

/// Upstream `Newznab/Torznab.RequestAction("newznabCategories")` options,
/// serialised as upstream's `FieldSelectOption<int>`; `None` for other
/// implementations.
pub(crate) async fn newznab_category_options(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<IndexerExtra>,
) -> ProviderResult<Option<Vec<Value>>> {
    use sonarr_indexers::common::HttpIndexerBase;
    let shared = shared_state(&env.ctx);
    let base = || {
        HttpIndexerBase::new(
            indexer_definition(d),
            env.ctx.http().clone(),
            sonarr_indexers::DownloadProtocol::Usenet,
        )
        .with_rate_limit_service(shared.rate_limits.clone())
    };
    let settings = if d.settings.is_null() {
        Value::Object(Default::default())
    } else {
        d.settings.clone()
    };
    let invalid = |e: serde_json::Error| ProviderError::Invalid(format!("invalid settings: {e}"));
    let options = if d.implementation.eq_ignore_ascii_case("Newznab") {
        let s: sonarr_indexers::newznab::NewznabSettings =
            serde_json::from_value(settings).map_err(invalid)?;
        sonarr_indexers::newznab::Newznab::from_base(base(), s, shared.capabilities.clone())
            .category_options()
            .await
    } else if d.implementation.eq_ignore_ascii_case("Torznab") {
        let s: sonarr_indexers::torznab::TorznabSettings =
            serde_json::from_value(settings).map_err(invalid)?;
        sonarr_indexers::torznab::Torznab::from_base(base(), s, shared.capabilities.clone())
            .category_options()
            .await
    } else {
        return Ok(None);
    };
    Ok(Some(
        options
            .into_iter()
            .map(|o| {
                let mut v = serde_json::json!({
                    "value": o.value,
                    "name": o.name,
                    "order": 0,
                    "hint": o.hint,
                });
                if let (Some(p), Some(obj)) = (o.parent_value, v.as_object_mut()) {
                    obj.insert("parentValue".into(), Value::from(p));
                }
                v
            })
            .collect(),
    ))
}

fn download_http(ctx: &AppContext) -> reqwest::Client {
    let fallback = ctx.http().clone();
    ctx.extensions()
        .get_or_init(|| DownloadHttp(sonarr_download::common::http_client().ok()))
        .0
        .clone()
        .unwrap_or(fallback)
}

/// The cached download client for `d`.
pub(crate) async fn download_client_instance(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<DownloadClientExtra>,
) -> ProviderResult<Arc<dyn DownloadClient>> {
    let cache = download_client_cache(&env.ctx);
    let hash = config_hash(d);
    if let Some(c) = cache.get(d.id, hash) {
        return Ok(c);
    }
    let definition = sonarr_download::DownloadClientDefinition {
        id: d.id,
        name: d.name.clone(),
        priority: d.extra.priority,
        remove_completed_downloads: d.extra.remove_completed_downloads,
        remove_failed_downloads: d.extra.remove_failed_downloads,
        tags: d.tags.iter().copied().collect(),
    };
    let client: Arc<dyn DownloadClient> = Arc::from(
        sonarr_download::create_download_client(
            &d.implementation,
            definition,
            &d.settings,
            download_http(&env.ctx),
            ports::client_ports(&env.ctx),
        )
        .map_err(|e| ProviderError::Invalid(e.to_string()))?,
    );
    cache.insert(d.id, hash, client.clone());
    Ok(client)
}

fn notify_definition(
    d: &ProviderDefinition<NotificationExtra>,
) -> sonarr_notify::NotificationDefinition {
    let e = &d.extra;
    sonarr_notify::NotificationDefinition {
        id: d.id,
        name: d.name.clone(),
        implementation: d.implementation.clone(),
        config_contract: d.config_contract.clone(),
        tags: d.tags.iter().copied().collect(),
        on_grab: e.on_grab,
        on_download: e.on_download,
        on_upgrade: e.on_upgrade,
        on_import_complete: e.on_import_complete,
        on_rename: e.on_rename,
        on_series_add: e.on_series_add,
        on_series_delete: e.on_series_delete,
        on_episode_file_delete: e.on_episode_file_delete,
        on_episode_file_delete_for_upgrade: e.on_episode_file_delete_for_upgrade,
        on_health_issue: e.on_health_issue,
        include_health_warnings: e.include_health_warnings,
        on_health_restored: e.on_health_restored,
        on_application_update: e.on_application_update,
        on_manual_interaction_required: e.on_manual_interaction_required,
    }
}

/// A fresh notification for `d`.
pub(crate) async fn build_notification(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<NotificationExtra>,
) -> ProviderResult<Box<dyn Notification>> {
    let notify_ctx = env.notify_context().await?;
    sonarr_notify::create_notification(
        &d.implementation,
        notify_definition(d),
        &d.settings,
        env.ctx.http().clone(),
        notify_ctx,
    )
    .map_err(|e| ProviderError::Invalid(e.to_string()))
}

/// The cached notification for `d`.
pub(crate) async fn notification_instance(
    env: &ProviderEnvironment,
    d: &ProviderDefinition<NotificationExtra>,
) -> ProviderResult<Arc<dyn Notification>> {
    let cache = notification_cache(&env.ctx);
    let hash = config_hash(d);
    if let Some(n) = cache.get(d.id, hash) {
        return Ok(n);
    }
    let n: Arc<dyn Notification> = Arc::from(build_notification(env, d).await?);
    cache.insert(d.id, hash, n.clone());
    Ok(n)
}
