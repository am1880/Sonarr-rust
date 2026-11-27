//! Upstream `FetchAndParseImportListService`: fetches every enabled list
//! (each on its own task, respecting its minimum refresh interval), records
//! each list's outcome in `ImportListStatus` and syncs `ImportListItems`.

use std::collections::HashSet;
use std::time::Duration;

use chrono::Utc;
use tokio::task::JoinSet;

use super::factory::LiveImportList;
use super::items::ImportListItemService;
use super::model::{FetchResult, ImportListError, ImportListItem};
use crate::app::AppContext;
use crate::services::providers::{
    ImportListDefinition, ImportListService, ProviderResult, ProviderStatusService,
};

/// One list's fetch outcome.
struct ListOutcome {
    id: i32,
    name: String,
    items: Vec<ImportListItem>,
    any_failure: bool,
}

/// Upstream `CleanupListItems`: distinct by title / TVDB id / IMDb id, with
/// the list's id and name.
fn cleanup(items: Vec<ImportListItem>, definition: &ImportListDefinition) -> Vec<ImportListItem> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|i| seen.insert((i.title.clone(), i.tvdb_id, i.imdb_id.clone())))
        .map(|mut i| {
            i.import_list_id = definition.id;
            i.import_list = definition.name.clone();
            i
        })
        .collect()
}

/// Fetches one list and records the outcome (upstream
/// `HttpImportListBase.FetchItems` / the `Fetch` overrides).
async fn fetch_one(ctx: AppContext, live: LiveImportList) -> ListOutcome {
    let id = live.definition.id;
    let name = live.definition.name.clone();
    let status = ProviderStatusService::import_lists(&ctx);
    let last = match status.status(id).await {
        Ok(s) => s.last_info_sync,
        Err(_) => None,
    };
    let result = live.list.fetch(last).await;
    if let Err(e) = ImportListService::new(&ctx)
        .store_updated_settings(&live)
        .await
    {
        tracing::warn!(list = %name, "unable to store renewed settings: {e}");
    }
    let recorded = match &result {
        Ok(_) => status.record_success(id).await,
        Err(ImportListError::Unchanged) => Ok(()),
        Err(ImportListError::Connection(m)) => {
            tracing::warn!("{} {m}", name);
            status.record_connection_failure(id).await
        }
        Err(ImportListError::TooManyRequests { retry_after }) => {
            tracing::warn!("API Request Limit reached for {name}");
            let wait = retry_after
                .filter(|d| !d.is_zero())
                .unwrap_or(Duration::from_secs(3600));
            status.record_failure(id, Some(wait)).await
        }
        Err(e) => {
            tracing::warn!("{name}: {e}");
            status.record_failure(id, None).await
        }
    };
    if let Err(e) = recorded {
        tracing::warn!(list = %name, "unable to record import list status: {e}");
    }
    match result {
        Ok(items) => ListOutcome {
            id,
            name,
            items: cleanup(items, &live.definition),
            any_failure: false,
        },
        Err(_) => ListOutcome {
            id,
            name,
            items: Vec::new(),
            any_failure: true,
        },
    }
}

/// Stores the items of a successful list and its sync status.
async fn record(ctx: &AppContext, result: &mut FetchResult, outcome: ListOutcome) {
    tracing::debug!(
        "Found {} reports from {}",
        outcome.items.len(),
        outcome.name
    );
    if !outcome.any_failure {
        let removed = match ImportListItemService::new(ctx)
            .sync_series_for_list(&outcome.items, outcome.id)
            .await
        {
            Ok(n) => n,
            Err(e) => {
                tracing::error!("Error during Import List Sync of {}: {e}", outcome.name);
                0
            }
        };
        if let Err(e) = ProviderStatusService::import_lists(ctx)
            .update_list_sync_status(outcome.id, removed > 0)
            .await
        {
            tracing::error!("Error during Import List Sync of {}: {e}", outcome.name);
        }
        result.series.extend(outcome.items);
    }
    result.any_failure |= outcome.any_failure;
}

async fn run_all(ctx: &AppContext, lists: Vec<LiveImportList>) -> FetchResult {
    let mut tasks = JoinSet::new();
    for live in lists {
        tasks.spawn(fetch_one(ctx.clone(), live));
    }
    let mut outcomes = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(outcome) => outcomes.push(outcome),
            Err(e) => tracing::error!("Error during Import List Sync: {e}"),
        }
    }
    // Deterministic order (upstream's is completion order).
    outcomes.sort_by_key(|o| o.id);
    let mut result = FetchResult::default();
    for outcome in outcomes {
        record(ctx, &mut result, outcome).await;
    }
    result
}

/// Upstream `Fetch()`: every list with automatic add on, not blocked, and
/// due by its minimum refresh interval.
pub async fn fetch(ctx: &AppContext) -> ProviderResult<FetchResult> {
    let lists = ImportListService::new(ctx)
        .automatic_add_enabled(true)
        .await?;
    if lists.is_empty() {
        tracing::debug!("No enabled import lists, skipping.");
        return Ok(FetchResult::default());
    }
    tracing::debug!("Available import lists {}", lists.len());
    let status = ProviderStatusService::import_lists(ctx);
    let now = Utc::now();
    let mut due = Vec::new();
    let total = lists.len();
    for live in lists {
        if let Some(last) = status.status(live.definition.id).await?.last_info_sync {
            let next = last + live.def.min_refresh_interval;
            if now < next {
                tracing::trace!(
                    "Skipping refresh of Import List {} ({}) due to minimum refresh interval. Next sync after {}",
                    live.def.name,
                    live.definition.name,
                    next
                );
                continue;
            }
        }
        due.push(live);
    }
    let mut result = run_all(ctx, due).await;
    let mut seen = HashSet::new();
    result
        .series
        .retain(|r| seen.insert((r.tvdb_id, r.imdb_id.clone(), r.title.clone())));
    tracing::debug!(
        "Found {} total reports from {} lists",
        result.series.len(),
        total
    );
    Ok(result)
}

/// Upstream `FetchSingleList(definition)`: ignores the refresh interval and
/// the blocked state.
pub async fn fetch_single(
    ctx: &AppContext,
    definition: &ImportListDefinition,
) -> ProviderResult<FetchResult> {
    if !definition.extra.enable_automatic_add {
        tracing::debug!("Import List {} is not enabled, skipping.", definition.name);
        return Ok(FetchResult::default());
    }
    let live = ImportListService::new(ctx).instance(definition).await?;
    Ok(run_all(ctx, vec![live]).await)
}
