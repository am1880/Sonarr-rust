//! `Sonarr.Http/Frontend/InitializeJsonController.cs`: `GET /initialize.json`
//! (UI policy). The body is built line by line exactly as upstream's
//! `StringBuilder`, with string values JSON-escaped.

use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;

use crate::config::ApiConfig;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/initialize.json", get(initialize))
}

async fn initialize(State(state): State<AppState>) -> impl IntoResponse {
    let body = initialize_json(&state.config());
    ([(header::CONTENT_TYPE, "application/json")], body)
}

fn quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// The `initialize.json` document.
pub fn initialize_json(config: &ApiConfig) -> String {
    let lines = [
        "{".to_string(),
        format!(
            "  \"apiRoot\": {},",
            quoted(&format!("{}/api/v3", config.url_base))
        ),
        format!("  \"apiKey\": {},", quoted(&config.api_key)),
        format!("  \"release\": {},", quoted(&config.release())),
        format!("  \"version\": {},", quoted(&config.version)),
        format!("  \"instanceName\": {},", quoted(&config.instance_name)),
        format!("  \"theme\": {},", quoted(&config.theme)),
        format!("  \"branch\": {},", quoted(&config.branch.to_lowercase())),
        format!("  \"analytics\": {},", config.analytics_active()),
        format!("  \"userHash\": {},", quoted(&config.user_hash)),
        format!("  \"urlBase\": {},", quoted(&config.url_base)),
        format!("  \"isProduction\": {}", config.is_production),
        "}".to_string(),
    ];
    let mut out = lines.join("\n");
    out.push('\n');
    out
}
