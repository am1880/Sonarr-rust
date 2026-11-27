//! Upstream `Indexers/FetchAndParseRssService.cs`, plus the status
//! bookkeeping upstream's `HttpIndexerBase.FetchReleases` does around each
//! request (success/failure with back-off, the last RSS release).

use std::future::Future;
use std::time::Duration;

use tokio::task::JoinSet;
use tracing::{debug, error, warn};

use super::convert::cleanup_releases;
use super::error::ReleaseResult;
use crate::app::AppContext;
use crate::models::ReleaseInfo;
use crate::services::providers::{IndexerService, LiveIndexer, ProviderStatusService};

/// Upstream's back-off when an indexer reports its request limit without a
/// `Retry-After`.
const REQUEST_LIMIT_BACKOFF: Duration = Duration::from_secs(3600);

/// Records the outcome of an indexer request the way upstream's
/// `FetchReleases` catch blocks do. Errors never contain the indexer's URL
/// or API key.
pub(crate) async fn record_indexer_result(
    ctx: &AppContext,
    live: &LiveIndexer,
    result: &Result<Vec<sonarr_indexers::ReleaseInfo>, sonarr_indexers::IndexerError>,
) {
    use sonarr_indexers::IndexerError as E;
    let id = live.definition.id;
    let name = &live.definition.name;
    let status = ProviderStatusService::indexers(ctx);
    let mut failure = true;
    let recorded = match result {
        Ok(_) => {
            failure = false;
            super::download::record_provider_success(
                ctx,
                &status,
                crate::services::maintenance::health::ProviderType::Indexer,
                id,
            )
            .await
        }
        Err(E::RequestLimitReached { retry_after }) => {
            let backoff = retry_after
                .filter(|d| !d.is_zero())
                .unwrap_or(REQUEST_LIMIT_BACKOFF);
            warn!(
                "API Request Limit reached for {}. Disabled for {:?}",
                name, backoff
            );
            status.record_failure(id, Some(backoff)).await
        }
        Err(E::Unsupported(message)) => {
            debug!("{} does not support this request: {}", name, message);
            failure = false;
            Ok(())
        }
        Err(E::Http(e)) if e.is_connect() => {
            warn!("Unable to connect to indexer {}: {}", name, e);
            status.record_connection_failure(id).await
        }
        Err(E::Auth(_)) => {
            warn!("Invalid API Key for {}", name);
            status.record_failure(id, None).await
        }
        Err(e) => {
            warn!("{}: {}", name, e);
            status.record_failure(id, None).await
        }
    };
    match recorded {
        Ok(()) if failure => super::download::provider_failure_recorded(
            ctx,
            crate::services::maintenance::health::ProviderType::Indexer,
            id,
        ),
        Ok(()) => {}
        Err(e) => error!("Unable to record the status of indexer {}: {}", name, e),
    }
}

/// Runs `request` against every indexer concurrently, isolating failures:
/// a failing indexer contributes no releases. Results keep the indexers'
/// order.
pub(crate) async fn run_on_indexers<F, Fut>(
    ctx: &AppContext,
    indexers: Vec<LiveIndexer>,
    context: String,
    request: F,
) -> Vec<ReleaseInfo>
where
    F: Fn(LiveIndexer) -> Fut,
    Fut: Future<Output = Result<Vec<sonarr_indexers::ReleaseInfo>, sonarr_indexers::IndexerError>>
        + Send
        + 'static,
{
    let mut tasks = JoinSet::new();
    for (index, live) in indexers.into_iter().enumerate() {
        let ctx = ctx.clone();
        let fut = request(live.clone());
        let context = context.clone();
        tasks.spawn(async move {
            let result = fut.await;
            record_indexer_result(&ctx, &live, &result).await;
            match result {
                Ok(releases) => (index, cleanup_releases(releases, &live.definition.settings)),
                Err(sonarr_indexers::IndexerError::Unsupported(_)) => (index, Vec::new()),
                Err(e) => {
                    error!("{} ({}): {}", context, live.definition.name, e);
                    (index, Vec::new())
                }
            }
        });
    }
    let mut batches = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(batch) => batches.push(batch),
            Err(e) => error!("{}: {}", context, e),
        }
    }
    batches.sort_by_key(|(index, _)| *index);
    batches.into_iter().flat_map(|(_, r)| r).collect()
}

/// Upstream `FetchAndParseRssService.Fetch`: the recent releases of every
/// RSS-enabled indexer that is not blocked, fetched concurrently. Each
/// indexer's newest release is stored as its RSS-sync position.
pub async fn fetch_rss(ctx: &AppContext) -> ReleaseResult<Vec<ReleaseInfo>> {
    let indexers = IndexerService::new(ctx).rss_enabled(true).await?;

    if indexers.is_empty() {
        warn!("No available indexers. check your configuration.");
        return Ok(Vec::new());
    }

    debug!("Available indexers {}", indexers.len());

    let save_ctx = ctx.clone();
    let result = run_on_indexers(ctx, indexers, "Error during RSS Sync".into(), move |live| {
        let ctx = save_ctx.clone();
        async move {
            let releases = live.indexer.fetch_recent().await?;
            if let Err(e) = IndexerService::new(&ctx)
                .save_rss_sync_position(&live)
                .await
            {
                error!(
                    "Unable to store the RSS sync position of {}: {}",
                    live.definition.name, e
                );
            }
            Ok(releases)
        }
    })
    .await;

    debug!("Found {} reports", result.len());
    Ok(result)
}
