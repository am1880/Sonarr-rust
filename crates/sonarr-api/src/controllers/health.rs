//! `Sonarr.Api.V3/Health/HealthController.cs`: `GET /api/v3/health`
//! (`GetResourceById` is a `[NonAction]` upstream, so there is no
//! `/health/{id}`).

use axum::extract::State;
use axum::routing::get;
use axum::Router;

use crate::error::ApiResult;
use crate::json::ApiJson;
use crate::resources::HealthResource;
use crate::services::HealthCheck;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/health", get(health))
}

async fn health(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<HealthResource>>> {
    let checks = state.health.health_checks().await?;
    Ok(ApiJson::ok(checks.iter().map(health_resource).collect()))
}

/// `HealthResourceMapper.ToResource`.
pub fn health_resource(check: &HealthCheck) -> HealthResource {
    HealthResource {
        id: 0,
        source: Some(check.source.clone()),
        r#type: check.kind,
        message: Some(check.message.clone()),
        wiki_url: check.wiki_url.clone(),
    }
}

/// [`crate::services::HealthProvider`] over the core health service
/// (`sonarr_core::services::maintenance::health`): the cached results of
/// the last runs, as upstream `HealthCheckService.Results()`.
pub struct CoreHealth {
    ctx: sonarr_core::app::AppContext,
}

impl CoreHealth {
    pub fn new(ctx: sonarr_core::app::AppContext) -> Self {
        Self { ctx }
    }
}

/// Converts a core result.
pub fn from_core(check: &sonarr_core::services::maintenance::health::HealthCheck) -> HealthCheck {
    use sonarr_core::services::maintenance::health::HealthCheckResult as Core;
    HealthCheck {
        source: check.source.clone(),
        kind: match check.kind {
            Core::Ok => crate::resources::HealthCheckResult::Ok,
            Core::Notice => crate::resources::HealthCheckResult::Notice,
            Core::Warning => crate::resources::HealthCheckResult::Warning,
            Core::Error => crate::resources::HealthCheckResult::Error,
        },
        message: check.message.clone(),
        wiki_url: check.wiki_url.clone(),
    }
}

#[async_trait::async_trait]
impl crate::services::HealthProvider for CoreHealth {
    async fn health_checks(&self) -> Result<Vec<HealthCheck>, crate::services::ServiceError> {
        let service = sonarr_core::services::maintenance::health::HealthCheckService::for_context(
            &self.ctx,
        );
        Ok(service.results().iter().map(from_core).collect())
    }
}
