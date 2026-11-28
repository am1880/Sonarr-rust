//! Import lists, ported from upstream `NzbDrone.Core/ImportLists`.
//!
//! - [`provider`] holds the [`ImportList`] trait and the registry of
//!   implementations, one module per provider ([`sonarr`], [`custom`],
//!   [`plex`], [`imdb`], [`trakt`], [`simkl`], [`my_anime_list`]). The
//!   generic provider machinery (`services::providers`, `ImportListKind`)
//!   takes schemas, default settings, validation, tests and request
//!   actions from here.
//! - [`factory`] holds live instances, `AutomaticAddEnabled`, blocked lists.
//! - [`fetch`] holds `FetchAndParseImportListService`.
//! - [`items`] holds `ImportListItemService`.
//! - [`sync`] holds `ImportListSyncService` (the `ImportListSync` command and the
//!   list-sync clean-up).
//!
//! List settings hold credentials and tokens: they are never logged.

pub mod anilist;
pub mod custom;
pub mod factory;
pub mod fetch;
mod http;
pub mod imdb;
pub mod items;
pub mod model;
pub mod my_anime_list;
mod oauth;
pub mod plex;
pub mod plex_rss;
pub mod provider;
mod schema;
pub mod simkl;
pub mod sonarr;
pub mod sync;
pub mod trakt;

pub use factory::LiveImportList;
pub use items::ImportListItemService;
pub use model::{
    FetchResult, ImportListError, ImportListItem, ImportListResult, ImportListType, ListSyncLevel,
};
pub use provider::{
    endpoints, implementations, install_endpoints, ImportList, ImportListDef, ImportListEndpoints,
    ListEnv,
};
pub use sync::{ImportListSyncService, SyncSummary};

use crate::app::{AppContext, ResourceAction};
use crate::services::commands::{
    types, CommandBody, CommandError, CommandPriority, CommandQueueManager, CommandTrigger,
    HandlerRegistry,
};

/// Registers `ImportListSync`.
pub fn register_handlers(registry: &mut HandlerRegistry) {
    registry.register_fn("ImportListSync", |ctx, command| async move {
        let body: types::ImportListSync = command.body.typed()?;
        let summary = ImportListSyncService::new(&ctx)
            .execute(body.definition_id)
            .await
            .map_err(|e| CommandError::Failed(e.to_string()))?;
        if !summary.message.is_empty() {
            CommandQueueManager::for_context(&ctx).set_message(command.id, summary.message);
        }
        Ok(())
    });
}

/// Start-up work: reacts to import list changes the way upstream's
/// handlers do (`ImportListUpdatedHandler` queues a sync of the updated
/// list; on delete `ImportListItemService` drops the list's items and
/// `ImportListSyncService` tries a library clean-up).
pub async fn start(ctx: &AppContext) {
    ctx.extensions().get_or_init(|| spawn_event_listener(ctx));
}

/// Marker: the listener of this context is running.
struct EventListener;

fn spawn_event_listener(ctx: &AppContext) -> EventListener {
    let mut events = ctx.events().subscribe();
    let ctx = ctx.clone();
    tokio::spawn(async move {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            if event.name != "importlist" {
                continue;
            }
            let Some(id) = event
                .resource
                .as_ref()
                .and_then(|r| r.get("id"))
                .and_then(serde_json::Value::as_i64)
                .and_then(|i| i32::try_from(i).ok())
            else {
                continue;
            };
            match event.action {
                ResourceAction::Updated => {
                    let body = CommandBody::from_typed(&types::ImportListSync {
                        definition_id: Some(id),
                    });
                    match body {
                        Ok(body) => {
                            if let Err(e) = CommandQueueManager::for_context(&ctx)
                                .push(body, CommandPriority::Normal, CommandTrigger::Unspecified)
                                .await
                            {
                                tracing::warn!("Unable to queue import list sync: {e}");
                            }
                        }
                        Err(e) => tracing::warn!("Unable to queue import list sync: {e}"),
                    }
                }
                ResourceAction::Deleted => {
                    if let Err(e) = ImportListItemService::new(&ctx).delete_for_list(id).await {
                        tracing::warn!("Unable to delete items of import list {id}: {e}");
                    }
                    if let Err(e) = ImportListSyncService::new(&ctx).try_clean_library().await {
                        tracing::warn!("List sync clean-up failed: {e}");
                    }
                }
                _ => {}
            }
        }
    });
    EventListener
}
