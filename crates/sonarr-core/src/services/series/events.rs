//! `series` resource broadcasts from background work (upstream
//! `SeriesController`'s `IHandle<SeriesUpdatedEvent>` etc. calling
//! `BroadcastResourceChange`).
//!
//! The wire `SeriesResource` is built by the API crate, so it installs a
//! renderer with [`install_series_renderer`]; until one is installed
//! (nobody has opened the UI yet) background changes are not broadcast.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use serde_json::Value;

use crate::app::{AppContext, ResourceAction, ResourceEvent};
use crate::models::Series;

/// Builds the API resource JSON of a series.
pub type SeriesRenderer = Arc<
    dyn Fn(AppContext, Series) -> Pin<Box<dyn Future<Output = Option<Value>> + Send>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct RendererSlot(RwLock<Option<SeriesRenderer>>);

/// Installs (or replaces) the series resource renderer.
pub fn install_series_renderer(ctx: &AppContext, renderer: SeriesRenderer) {
    let slot = ctx.extensions().get_or_init(RendererSlot::default);
    let mut guard = match slot.0.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    *guard = Some(renderer);
}

/// Whether a renderer is installed.
pub fn has_series_renderer(ctx: &AppContext) -> bool {
    renderer(ctx).is_some()
}

fn renderer(ctx: &AppContext) -> Option<SeriesRenderer> {
    let slot = ctx.extensions().get::<RendererSlot>()?;
    let guard = match slot.0.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard.clone()
}

/// Broadcasts a `series` change with the series' API resource.
pub async fn publish_series(ctx: &AppContext, action: ResourceAction, series: &Series) {
    let Some(render) = renderer(ctx) else {
        return;
    };
    if let Some(resource) = render(ctx.clone(), series.clone()).await {
        ctx.events().publish(ResourceEvent {
            name: "series".into(),
            action,
            resource: Some(resource),
        });
    }
}

/// Broadcasts a `series` update for a series id (re-reads the series).
pub async fn publish_series_id(ctx: &AppContext, series_id: crate::ids::SeriesId) {
    if renderer(ctx).is_none() {
        return;
    }
    if let Ok(Some(series)) = super::SeriesService::new(ctx).find(series_id).await {
        publish_series(ctx, ResourceAction::Updated, &series).await;
    }
}
