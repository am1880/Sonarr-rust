//! The SignalR hub at `/signalr/messages` (upstream `NzbDrone.SignalR`
//! `MessageHub`, mapped with `RequireAuthorization("SignalR")`), speaking
//! the ASP.NET Core SignalR protocol the frontend's `@microsoft/signalr`
//! client uses:
//!
//! - `POST /signalr/messages/negotiate[?negotiateVersion=1]` offers the
//!   WebSockets transport (text and binary);
//! - the WebSocket at `/signalr/messages` speaks the JSON hub protocol:
//!   records end with `0x1e`, the client's handshake
//!   `{"protocol":"json","version":1}` is answered with `{}`, pings
//!   (`{"type":6}`) go out every 15 seconds, and every [`ResourceEvent`] is
//!   sent as `{"type":1,"target":"receiveMessage","arguments":[message]}`
//!   with upstream v4's `SignalRMessage` (`{"body":{"resource",
//!   "action"},"name"}`; v4 has no `version`).
//! - On connect the client receives `{"name":"version","body":{"version"}}`
//!   (`MessageHub.OnConnectedAsync`).
//!
//! Authentication is the `SignalR` API-key scheme: the `access_token` query
//! parameter, else `X-Api-Key`, else `Authorization: Bearer`.
//! Server-sent events and long polling are not offered.

use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use axum::Router;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sonarr_core::app::{EventBus, ResourceEvent};
use tokio::sync::broadcast::error::RecvError;

use crate::auth::constant_time_eq;
use crate::json::ApiJson;
use crate::query::QueryParams;
use crate::state::AppState;

/// The JSON hub protocol's record separator.
pub const RECORD_SEPARATOR: char = '\u{1e}';

/// SignalR's default server keep-alive interval.
pub const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// How long a client may take to send its handshake.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// The hub's routes (mounted with the anonymous routes; they carry their
/// own API-key check).
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/signalr/messages/negotiate", post(negotiate))
        .route("/signalr/messages", any(connect))
}

/// Upstream `ApiKeyAuthenticationHandler` with `QueryName = "access_token"`.
pub fn signalr_api_key(query: Option<&str>, headers: &HeaderMap) -> Option<String> {
    let q = QueryParams::parse(query);
    if q.contains("access_token") {
        return q.get("access_token").map(str::to_string);
    }
    if let Some(v) = headers.get("x-api-key") {
        return v.to_str().ok().map(str::to_string);
    }
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.replace("Bearer ", ""))
}

/// Whether the request carries the configured API key.
pub fn signalr_authorized(state: &AppState, query: Option<&str>, headers: &HeaderMap) -> bool {
    let config = state.config();
    match signalr_api_key(query, headers) {
        Some(key) if !key.trim().is_empty() => {
            constant_time_eq(config.api_key.as_bytes(), key.as_bytes())
        }
        _ => false,
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

async fn negotiate(State(state): State<AppState>, req: Request) -> Response {
    if !signalr_authorized(&state, req.uri().query(), req.headers()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let version = QueryParams::parse(req.uri().query())
        .get("negotiateVersion")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0);
    let transports = json!([{
        "transport": "WebSockets",
        "transferFormats": ["Text", "Binary"]
    }]);
    let body = if version >= 1 {
        json!({
            "negotiateVersion": 1,
            "connectionId": new_id(),
            "connectionToken": new_id(),
            "availableTransports": transports,
        })
    } else {
        json!({
            "negotiateVersion": 0,
            "connectionId": new_id(),
            "availableTransports": transports,
        })
    };
    ApiJson::typed(body).into_response()
}

async fn connect(
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if !signalr_authorized(&state, uri.query(), &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(ws) = ws else {
        // Only the WebSockets transport is offered.
        return (StatusCode::BAD_REQUEST, "WebSockets transport required").into_response();
    };
    let core = match state.core() {
        Ok(core) => core.clone(),
        Err(e) => return e.into_response(),
    };
    let version = state.config().version.clone();
    let events = core.events().clone();
    ws.on_upgrade(move |socket| async move {
        if let Err(e) = serve_connection(socket, events, version).await {
            tracing::debug!("SignalR connection closed: {e}");
        }
    })
}

/// A hub protocol record.
pub fn record(value: &Value) -> String {
    let mut text = value.to_string();
    text.push(RECORD_SEPARATOR);
    text
}

/// `{"type":1,"target":"receiveMessage","arguments":[message]}`.
pub fn invocation(message: Value) -> Value {
    json!({ "type": 1, "target": "receiveMessage", "arguments": [message] })
}

/// Resources upstream v4 broadcasts: the `RestControllerWithSignalR`
/// controllers (and the calendar / wanted views of episodes). Other
/// resource events stay internal; the UI logs an error for any name it has
/// no handler for.
const BROADCAST_RESOURCES: &[&str] = &[
    "calendar",
    "command",
    "downloadclient",
    "episode",
    "episodefile",
    "health",
    "importlist",
    "indexer",
    "metadata",
    "notification",
    "qualitydefinition",
    "queue",
    "queue/details",
    "queue/status",
    "rootfolder",
    "series",
    "system/task",
    "tag",
    "wanted/cutoff",
    "wanted/missing",
];

/// Whether a resource event is sent to SignalR clients.
pub fn is_broadcast(name: &str) -> bool {
    BROADCAST_RESOURCES.contains(&name)
}

/// Upstream v4 `SignalRMessage` for a resource change:
/// `{"body":{"resource","action"},"name"}` (null resource omitted).
pub fn signalr_message(event: &ResourceEvent) -> Value {
    let mut body = serde_json::Map::new();
    if let Some(resource) = &event.resource {
        body.insert("resource".into(), resource.clone());
    }
    body.insert("action".into(), Value::String(event.action.as_str().into()));
    json!({ "body": Value::Object(body), "name": event.name })
}

/// `MessageHub.OnConnectedAsync`'s message.
pub fn version_message(version: &str) -> Value {
    json!({ "body": { "version": version }, "name": "version" })
}

#[derive(Debug, thiserror::Error)]
enum ConnectionError {
    #[error("websocket: {0}")]
    Socket(#[from] axum::Error),
    #[error("handshake: {0}")]
    Handshake(String),
}

async fn serve_connection(
    socket: WebSocket,
    events: EventBus,
    version: String,
) -> Result<(), ConnectionError> {
    let (mut sink, mut stream) = socket.split();
    // Subscribe before the handshake so no event is lost.
    let mut rx = events.subscribe();

    let handshake = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        while let Some(message) = stream.next().await {
            match message? {
                Message::Text(text) => return Ok::<_, ConnectionError>(Some(text.to_string())),
                Message::Binary(bytes) => {
                    return Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
                }
                Message::Close(_) => return Ok(None),
                _ => {}
            }
        }
        Ok(None)
    })
    .await
    .map_err(|_| ConnectionError::Handshake("timed out".into()))??;
    let Some(handshake) = handshake else {
        return Ok(());
    };
    let first = handshake.split(RECORD_SEPARATOR).next().unwrap_or("");
    let request: Value =
        serde_json::from_str(first).map_err(|e| ConnectionError::Handshake(e.to_string()))?;
    let protocol = request
        .get("protocol")
        .and_then(Value::as_str)
        .unwrap_or("");
    if protocol != "json" {
        let error = json!({ "error": format!("The protocol '{protocol}' is not supported.") });
        sink.send(Message::Text(record(&error).into())).await?;
        let _ = sink.close().await;
        return Ok(());
    }
    sink.send(Message::Text(record(&json!({})).into())).await?;
    sink.send(Message::Text(
        record(&invocation(version_message(&version))).into(),
    ))
    .await?;

    let mut keep_alive =
        tokio::time::interval_at(tokio::time::Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    loop {
        tokio::select! {
            incoming = stream.next() => {
                let Some(incoming) = incoming else { break };
                match incoming? {
                    Message::Text(text) => {
                        if client_closed(&text) {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            event = rx.recv() => {
                match event {
                    Ok(event) if !is_broadcast(&event.name) => {}
                    Ok(event) => {
                        let text = record(&invocation(signalr_message(&event)));
                        sink.send(Message::Text(text.into())).await?;
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::debug!("SignalR client lagged, {skipped} messages dropped");
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = keep_alive.tick() => {
                sink.send(Message::Text(record(&json!({ "type": 6 })).into())).await?;
            }
        }
    }
    let _ = sink.close().await;
    Ok(())
}

/// Whether the client's records include a close message (`type` 7). Pings
/// (6) and anything else are ignored: the hub has no client-callable
/// methods.
fn client_closed(text: &str) -> bool {
    text.split(RECORD_SEPARATOR)
        .filter(|r| !r.trim().is_empty())
        .filter_map(|r| serde_json::from_str::<Value>(r).ok())
        .any(|v| v.get("type").and_then(Value::as_i64) == Some(7))
}
