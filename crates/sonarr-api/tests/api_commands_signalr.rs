//! The SignalR hub over a real socket, as `@microsoft/signalr` drives it.

use std::net::SocketAddr;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sonarr_api::{ApiConfig, AppState};
use sonarr_core::app::{AppContext, ResourceAction, ResourceEvent};
use sonarr_db::{Database, DbKind};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const KEY: &str = "0123456789abcdef0123456789abcdef";

async fn serve() -> (SocketAddr, AppContext) {
    let db = Database::open_in_memory(DbKind::Main).await.unwrap();
    let ctx = AppContext::new(db, None, "/tmp/sonarr-test", reqwest::Client::new());
    let config = ApiConfig {
        api_key: KEY.into(),
        version: "4.0.0.1".into(),
        ..ApiConfig::default()
    };
    let app = sonarr_api::router(AppState::new(config).with_core(ctx.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, ctx)
}

fn records(message: Message) -> Vec<Value> {
    let text = match message {
        Message::Text(t) => t.to_string(),
        other => panic!("unexpected frame {other:?}"),
    };
    assert!(text.ends_with('\u{1e}'), "records end with 0x1e: {text:?}");
    text.split('\u{1e}')
        .filter(|r| !r.is_empty())
        .map(|r| serde_json::from_str(r).unwrap())
        .collect()
}

async fn next_records<S>(ws: &mut S) -> Vec<Value>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("frame in time")
            .expect("open")
            .expect("ok");
        if matches!(frame, Message::Text(_)) {
            return records(frame);
        }
    }
}

#[tokio::test]
async fn negotiate_requires_the_access_token() {
    let (addr, _ctx) = serve().await;
    let client = reqwest::Client::new();
    let url = format!("http://{addr}/signalr/messages/negotiate?negotiateVersion=1");
    let res = client.post(&url).send().await.unwrap();
    assert_eq!(res.status(), 401);

    let res = client
        .post(format!("{url}&access_token={KEY}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["negotiateVersion"], json!(1));
    assert!(body["connectionToken"].is_string());
    assert_eq!(
        body["availableTransports"][0]["transport"],
        json!("WebSockets")
    );
    assert_eq!(
        body["availableTransports"][0]["transferFormats"],
        json!(["Text", "Binary"])
    );

    let res = client
        .post(format!("http://{addr}/signalr/messages/negotiate"))
        .header("Authorization", format!("Bearer {KEY}"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);

    let ws = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/signalr/messages?access_token=wrong"
    ))
    .await;
    assert!(ws.is_err(), "a wrong key is refused before the upgrade");
}

#[tokio::test]
async fn websocket_handshake_version_and_forwarded_events() {
    let (addr, ctx) = serve().await;
    let client = reqwest::Client::new();
    let negotiated: Value = client
        .post(format!(
            "http://{addr}/signalr/messages/negotiate?access_token={KEY}&negotiateVersion=1"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = negotiated["connectionToken"].as_str().unwrap();

    // Browsers send Accept-Encoding on the upgrade; compression must not
    // touch the 101 response.
    let mut request = format!("ws://{addr}/signalr/messages?access_token={KEY}&id={token}")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Accept-Encoding", "gzip, deflate, br".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();

    ws.send(Message::Text(
        "{\"protocol\":\"json\",\"version\":1}\u{1e}".into(),
    ))
    .await
    .unwrap();

    let mut received = next_records(&mut ws).await;
    assert_eq!(received.remove(0), json!({}), "handshake response");
    if received.is_empty() {
        received = next_records(&mut ws).await;
    }
    assert_eq!(
        received[0],
        json!({
            "type": 1,
            "target": "receiveMessage",
            "arguments": [{"body": {"version": "4.0.0.1"}, "name": "version"}]
        })
    );

    // Client pings are accepted.
    ws.send(Message::Text("{\"type\":6}\u{1e}".into()))
        .await
        .unwrap();

    ctx.events().publish(ResourceEvent {
        name: "command".into(),
        action: ResourceAction::Updated,
        resource: Some(json!({"id": 3, "name": "RssSync"})),
    });
    // Not a SignalR resource upstream: the UI has no handler for it and
    // logs "Unable to find handler for customfilter".
    ctx.events().publish(ResourceEvent {
        name: "customfilter".into(),
        action: ResourceAction::Created,
        resource: None,
    });
    ctx.events().publish(ResourceEvent {
        name: "health".into(),
        action: ResourceAction::Sync,
        resource: None,
    });

    let mut messages = Vec::new();
    while messages.len() < 2 {
        messages.extend(next_records(&mut ws).await);
    }
    assert_eq!(
        messages[0],
        json!({
            "type": 1,
            "target": "receiveMessage",
            "arguments": [{
                "body": {"resource": {"id": 3, "name": "RssSync"}, "action": "updated"},
                "name": "command"
            }]
        })
    );
    assert_eq!(
        messages[1]["arguments"][0],
        json!({"body": {"action": "sync"}, "name": "health"})
    );

    ws.send(Message::Text("{\"type\":7}\u{1e}".into()))
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = ws.next().await {
            match frame {
                Ok(Message::Close(_)) | Err(_) => return,
                _ => {}
            }
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "server closes after the client's close message"
    );
}

#[tokio::test]
async fn unsupported_protocol_gets_an_error() {
    let (addr, _ctx) = serve().await;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/signalr/messages?access_token={KEY}"
    ))
    .await
    .unwrap();
    ws.send(Message::Text(
        "{\"protocol\":\"messagepack\",\"version\":1}\u{1e}".into(),
    ))
    .await
    .unwrap();
    let records = next_records(&mut ws).await;
    assert!(records[0]["error"]
        .as_str()
        .unwrap()
        .contains("messagepack"));
}
