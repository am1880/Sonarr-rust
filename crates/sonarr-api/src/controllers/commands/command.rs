//! `Sonarr.Api.V3/Commands/CommandController.cs`: `POST /command`,
//! `GET /command`, `GET /command/{id}`, `DELETE /command/{id}`.

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde_json::Value;
use sonarr_core::ids::CommandId;
use sonarr_core::services::commands::{
    command_resource_json, CommandBody, CommandError, CommandPriority, CommandQueueManager,
    CommandTrigger,
};

use crate::error::{ApiError, ApiResult, ValidationFailure};
use crate::extract::{ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/command", get(list).post(start_command))
        .route("/command/{id}", get(get_by_id).delete(cancel))
}

/// Maps command errors to upstream's responses.
pub fn command_error(e: CommandError) -> ApiError {
    match e {
        CommandError::CannotCancel => ApiError::Client {
            status: StatusCode::CONFLICT,
            message: e.to_string(),
        },
        // `.Single()` / `STJson.Deserialize` throw, which upstream's error
        // pipeline answers with a 500.
        other => ApiError::Internal(other.to_string()),
    }
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<Value>>> {
    let queue = CommandQueueManager::for_context(state.core()?);
    Ok(ApiJson::ok(
        queue
            .all_for_display()
            .iter()
            .map(command_resource_json)
            .collect(),
    ))
}

async fn resource_by_id(state: &AppState, id: i32) -> ApiResult<Value> {
    let queue = CommandQueueManager::for_context(state.core()?);
    match queue.get(CommandId::new(id)).await.map_err(command_error)? {
        Some(model) => Ok(command_resource_json(&model)),
        None => Err(ApiError::ModelNotFound(format!(
            "CommandModel with ID {id} does not exist"
        ))),
    }
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<Value>> {
    Ok(ApiJson::ok(resource_by_id(&state, id).await?))
}

async fn start_command(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJsonBody(resource): ApiJsonBody<Value>,
) -> ApiResult<Response> {
    let name = resource
        .as_object()
        .and_then(|o| {
            o.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("name"))
                .map(|(_, v)| v)
        })
        .cloned()
        .unwrap_or(Value::Null);
    let name = match name {
        Value::String(s) if !s.trim().is_empty() => s,
        Value::Null => {
            return Err(ApiError::Validation(vec![ValidationFailure::new(
                "Name",
                "'Name' must not be empty.",
            )
            .with_error_code("NotNullValidator")]))
        }
        Value::String(s) => {
            return Err(ApiError::Validation(vec![ValidationFailure::new(
                "Name",
                "'Name' must not be empty.",
            )
            .with_attempted_value(s)
            .with_error_code("NotEmptyValidator")]))
        }
        _ => {
            return Err(ApiError::ModelBinding(vec![(
                "$.name".into(),
                "The JSON value could not be converted to System.String.".into(),
            )]))
        }
    };

    let mut body = CommandBody::from_json(&resource, Some(&name)).map_err(command_error)?;
    let priority = if body.name == "ManualImport" {
        CommandPriority::High
    } else {
        CommandPriority::Normal
    };
    body.suppress_messages = !body.send_updates_to_client();
    body.set_send_updates_to_client(true);
    // Upstream reads the literal (non-standard) "UserAgent" header.
    body.client_user_agent = headers
        .get("UserAgent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let core = state.core()?;
    let tracked = CommandQueueManager::for_context(core)
        .push(body, priority, CommandTrigger::Manual)
        .await
        .map_err(command_error)?;

    let id = tracked.id.get();
    let resource = resource_by_id(&state, id).await?;
    let mut response = ApiJson::ok(resource)
        .with_status(StatusCode::CREATED)
        .into_response();
    let location = format!("{}/api/v3/command/{id}", state.config().url_base);
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

async fn cancel(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<StatusCode> {
    CommandQueueManager::for_context(state.core()?)
        .cancel(CommandId::new(id))
        .map_err(command_error)?;
    Ok(StatusCode::OK)
}
