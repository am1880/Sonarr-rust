//! Kodi tests (ports `Xbmc/OnDownloadFixture`, `Xbmc/Json/UpdateFixture`,
//! `Xbmc/Json/GetSeriesPathFixture`).

use serde_json::json;
use sonarr_notify::kodi::{find_series_path, TvShow, Xbmc, XbmcSettings};
use sonarr_notify::{
    DownloadMessage, EpisodeFileInfo, GrabMessage, Notification, NotificationEvent, NotifyError,
    SeriesInfo,
};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/kodi/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn kodi(server: &MockServer, settings: XbmcSettings) -> Xbmc {
    let settings = XbmcSettings {
        host: "127.0.0.1".into(),
        port: i32::from(server.address().port()),
        ..settings
    };
    Xbmc::with_client(settings, client())
}

/// Matches a JSON-RPC call with exactly these params.
fn rpc_exact(rpc_method: &'static str, params: serde_json::Value) -> impl wiremock::Match {
    move |req: &wiremock::Request| {
        let Ok(body) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
            return false;
        };
        body["method"] == rpc_method && body["params"] == params
    }
}

fn ok() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(r#"{"id":"1","jsonrpc":"2.0","result":"OK"}"#)
}

async fn mount_rpc(server: &MockServer, rpc_method: &str, response: ResponseTemplate, times: u64) {
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(body_partial_json(
            json!({"jsonrpc": "2.0", "method": rpc_method}),
        ))
        .respond_with(response)
        .expect(times)
        .mount(server)
        .await;
}

async fn mount_no_players(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(body_partial_json(
            json!({"method": "Player.GetActivePlayers"}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"id":"1","jsonrpc":"2.0","result":[]}"#),
        )
        .mount(server)
        .await;
}

async fn mount_tv_shows(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(body_partial_json(json!({
            "method": "VideoLibrary.GetTvShows",
            "params": [["file", "imdbnumber"]]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_string(fixture("tvshows.json")))
        .mount(server)
        .await;
}

fn series(tvdb_id: i32, title: &str) -> SeriesInfo {
    SeriesInfo {
        id: tvdb_id,
        tvdb_id,
        title: title.into(),
        path: "/tv/x".into(),
        ..Default::default()
    }
}

fn shows() -> Vec<TvShow> {
    (1..=3)
        .map(|i| TvShow {
            tv_show_id: i,
            label: format!("Label{i}"),
            imdb_number: if i == 1 { "5".into() } else { "0".into() },
            file: format!("File{i}"),
        })
        .collect()
}

#[test]
fn get_series_path_returns_none_when_series_is_not_found() {
    assert_eq!(
        find_series_path(&shows(), &series(1000, "Does not exist")),
        None
    );
}

#[test]
fn get_series_path_returns_path_when_tvdb_id_matches() {
    assert_eq!(
        find_series_path(&shows(), &series(5, "TV Show")).as_deref(),
        Some("File1")
    );
}

#[test]
fn get_series_path_returns_path_when_title_matches() {
    assert_eq!(
        find_series_path(&shows(), &series(1000, "Label1")).as_deref(),
        Some("File1")
    );
}

#[test]
fn get_series_path_does_not_fail_when_imdb_number_is_not_a_number() {
    let mut shows = shows();
    for s in &mut shows {
        s.imdb_number = "tt12345".into();
    }
    shows[2].imdb_number = "5".into();
    assert_eq!(
        find_series_path(&shows, &series(5, "TV Show")).as_deref(),
        Some("File3")
    );
}

#[tokio::test]
async fn should_update_using_series_path() {
    let server = MockServer::start().await;
    mount_no_players(&server).await;
    mount_tv_shows(&server).await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(rpc_exact(
            "VideoLibrary.Scan",
            json!(["smb://server/TV/Series Title/"]),
        ))
        .respond_with(ok())
        .expect(1)
        .mount(&server)
        .await;

    kodi(&server, XbmcSettings::default())
        .update(&series(5, "Whatever"))
        .await
        .unwrap();
}

#[tokio::test]
async fn should_update_all_paths_when_series_path_not_found() {
    let server = MockServer::start().await;
    mount_no_players(&server).await;
    mount_tv_shows(&server).await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(rpc_exact("VideoLibrary.Scan", json!([])))
        .respond_with(ok())
        .expect(1)
        .mount(&server)
        .await;

    kodi(&server, XbmcSettings::default())
        .update(&series(1000, "Not 30 Rock"))
        .await
        .unwrap();
}

#[tokio::test]
async fn should_skip_update_while_video_is_playing() {
    let server = MockServer::start().await;
    mount_rpc(
        &server,
        "Player.GetActivePlayers",
        ResponseTemplate::new(200).set_body_string(
            r#"{"id":"1","jsonrpc":"2.0","result":[{"playerid":1,"type":"video"}]}"#,
        ),
        1,
    )
    .await;
    mount_rpc(&server, "VideoLibrary.GetTvShows", ok(), 0).await;
    mount_rpc(&server, "VideoLibrary.Scan", ok(), 0).await;

    kodi(&server, XbmcSettings::default())
        .update(&series(5, "x"))
        .await
        .unwrap();
}

#[tokio::test]
async fn always_update_ignores_active_players() {
    let server = MockServer::start().await;
    mount_rpc(&server, "Player.GetActivePlayers", ok(), 0).await;
    mount_tv_shows(&server).await;
    mount_rpc(&server, "VideoLibrary.Scan", ok(), 1).await;

    let settings = XbmcSettings {
        always_update: true,
        ..Default::default()
    };
    kodi(&server, settings)
        .update(&series(5, "x"))
        .await
        .unwrap();
}

fn download_message(upgrade: bool) -> DownloadMessage {
    DownloadMessage {
        message: "Series - S01E01".into(),
        series: series(5, "Series Title"),
        old_files: if upgrade {
            vec![EpisodeFileInfo::default()]
        } else {
            Vec::new()
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn should_not_clean_if_no_episode_was_replaced() {
    let server = MockServer::start().await;
    mount_no_players(&server).await;
    mount_tv_shows(&server).await;
    mount_rpc(&server, "VideoLibrary.Scan", ok(), 1).await;
    mount_rpc(&server, "VideoLibrary.Clean", ok(), 0).await;

    let settings = XbmcSettings {
        update_library: true,
        clean_library: true,
        ..Default::default()
    };
    let n = kodi(&server, settings);
    n.on_download(&download_message(false)).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn should_clean_if_episode_was_replaced() {
    let server = MockServer::start().await;
    mount_no_players(&server).await;
    mount_tv_shows(&server).await;
    mount_rpc(&server, "VideoLibrary.Scan", ok(), 1).await;
    mount_rpc(&server, "VideoLibrary.Clean", ok(), 1).await;

    let settings = XbmcSettings {
        update_library: true,
        clean_library: true,
        ..Default::default()
    };
    let n = kodi(&server, settings);
    n.on_download(&download_message(true)).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn sends_gui_notification_with_basic_auth() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(header("authorization", "Basic dXNlcjpwYXNz"))
        .and(header("content-type", "application/json"))
        .and(body_partial_json(json!({
            "jsonrpc": "2.0",
            "method": "GUI.ShowNotification",
            "params": [
                "Sonarr - Grabbed",
                "Series - S01E01",
                "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png",
                7000
            ]
        })))
        .respond_with(ok())
        .expect(1)
        .mount(&server)
        .await;

    let settings = XbmcSettings {
        notify: true,
        username: "user".into(),
        password: "pass".into(),
        display_time: 7,
        ..Default::default()
    };
    let message = GrabMessage {
        message: "Series - S01E01".into(),
        ..Default::default()
    };
    let n = kodi(&server, settings);
    n.on_grab(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
}

#[tokio::test]
async fn notify_disabled_sends_nothing() {
    let server = MockServer::start().await;
    let message = GrabMessage::default();
    let n = kodi(&server, XbmcSettings::default());
    n.on_grab(&message).await.unwrap();
    // Library updates run on `process_queue`, like upstream.
    n.process_queue().await.unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn json_rpc_errors_are_reported() {
    let server = MockServer::start().await;
    mount_rpc(
        &server,
        "GUI.ShowNotification",
        ResponseTemplate::new(200).set_body_string(
            r#"{"error":{"code":-32602,"message":"Invalid params."},"id":"1","jsonrpc":"2.0"}"#,
        ),
        1,
    )
    .await;
    let err = kodi(&server, XbmcSettings::default())
        .test()
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Unable to send test message: XBMC Json Error. Code = -32602, Message: Invalid params."
    );
}

#[tokio::test]
async fn test_sends_notification_even_when_notify_is_off() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/jsonrpc"))
        .and(rpc_exact(
            "GUI.ShowNotification",
            json!([
                "Test Notification",
                "Success! Kodi has been successfully configured!",
                "https://raw.github.com/Sonarr/Sonarr/develop/Logo/64.png",
                5000
            ]),
        ))
        .respond_with(ok())
        .expect(1)
        .mount(&server)
        .await;
    kodi(&server, XbmcSettings::default()).test().await.unwrap();
}

#[tokio::test]
async fn test_maps_http_errors() {
    let server = MockServer::start().await;
    mount_rpc(
        &server,
        "GUI.ShowNotification",
        ResponseTemplate::new(401),
        1,
    )
    .await;
    let err = kodi(&server, XbmcSettings::default())
        .test()
        .await
        .unwrap_err();
    assert!(
        matches!(err, NotifyError::Other(ref m) if m.contains("401")),
        "{err}"
    );
}

#[test]
fn supports_every_event() {
    let k = Xbmc::with_client(XbmcSettings::default(), client());
    assert_eq!(k.name(), "Kodi");
    assert!(k.supports(NotificationEvent::Grab));
    assert!(k.supports(NotificationEvent::ManualInteractionRequired));
}

#[test]
fn settings_defaults_match_upstream() {
    let s: XbmcSettings = serde_json::from_str(r#"{"host":"kodi"}"#).unwrap();
    assert_eq!(s.port, 8080);
    assert_eq!(s.url_base, "/jsonrpc");
    assert_eq!(s.display_time, 5);
    assert!(s.validate().is_ok());
    let bad = XbmcSettings {
        host: "kodi".into(),
        display_time: 1,
        ..Default::default()
    };
    assert!(bad.validate().is_err());
}
