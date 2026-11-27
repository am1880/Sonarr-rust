//! Controllers for the `series` feature area: series, lookup, editor,
//! import, folder, season pass, root folders and media covers.

use std::sync::Arc;

use axum::Router;
use sonarr_core::services::series::events::{has_series_renderer, install_series_renderer};
use sonarr_core::services::series::{RootFolderService, SeriesService};

use crate::state::AppState;

pub mod media_cover;
pub mod resource;
pub mod root_folder;
#[allow(clippy::module_inception)]
pub mod series;

/// Routes mounted at `/api/v3` (API-key policy).
pub fn v3_routes() -> Router<AppState> {
    Router::new()
        .merge(series::routes())
        .merge(root_folder::routes())
}

/// Routes under the UI policy (frontend pages and assets).
pub fn ui_routes() -> Router<AppState> {
    Router::new().merge(media_cover::routes())
}

/// Routes reachable without authentication.
pub fn anonymous_routes() -> Router<AppState> {
    Router::new()
}

/// Installs the `SeriesResource` renderer background work uses to
/// broadcast series changes (upstream `SeriesController`'s event handlers).
/// Called from the series handlers, so it is in place once a client loads
/// the series list.
pub fn install_hooks(state: &AppState) {
    let Ok(ctx) = state.core() else {
        return;
    };
    if has_series_renderer(ctx) {
        return;
    }
    let url_base = state.config().url_base.clone();
    install_series_renderer(
        ctx,
        Arc::new(move |ctx, series| {
            let url_base = url_base.clone();
            Box::pin(async move {
                let svc = SeriesService::new(&ctx);
                // Only this series' statistics (a refresh of every series
                // broadcasts each one).
                let statistics = svc.statistics(series.id).await.ok()?;
                let rc = resource::ResourceContext {
                    url_base,
                    statistics: std::iter::once((series.id, statistics)).collect(),
                    alternate_titles: svc.alternate_titles_for(&[series.tvdb_id]).await.ok()?,
                    root_folders: RootFolderService::new(&ctx)
                        .all()
                        .await
                        .ok()?
                        .into_iter()
                        .map(|r| r.path)
                        .collect(),
                };
                let resource = resource::series_resource(&ctx, &rc, &series, false).await;
                serde_json::to_value(resource).ok()
            })
        }),
    );
}
