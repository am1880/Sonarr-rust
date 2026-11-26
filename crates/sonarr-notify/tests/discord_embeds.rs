//! Discord embeds (upstream `Discord.cs`) and delivery.

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use sonarr_notify::discord::{Discord, DiscordSettings};
use sonarr_notify::Notification;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn discord(settings: DiscordSettings) -> Discord {
    Discord::new(settings, "Sonarr").expect("client")
}

fn settings() -> DiscordSettings {
    DiscordSettings {
        web_hook_url: "http://localhost/hook".into(),
        ..DiscordSettings::default()
    }
}

/// Serialises a payload, checking and removing the (time-dependent)
/// embed timestamps.
fn value<T: serde::Serialize>(payload: &T) -> Value {
    let mut v = serde_json::to_value(payload).expect("json");
    if let Some(embeds) = v.get_mut("embeds").and_then(Value::as_array_mut) {
        for embed in embeds {
            if let Some(obj) = embed.as_object_mut() {
                if let Some(ts) = obj.remove("timestamp") {
                    let ts = ts.as_str().expect("timestamp string");
                    // DateTime.UtcNow.ToString("O"): 7 fraction digits.
                    assert_eq!(ts.len(), "2024-01-01T00:00:00.0000000Z".len(), "{ts}");
                    assert!(ts.ends_with('Z'));
                }
            }
        }
    }
    v
}

fn author() -> Value {
    json!({
        "name": "Sonarr",
        "icon_url": "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/256.png"
    })
}

const LINKS: &str = "[The TVDB](https://thetvdb.com/?tab=series&id=73244) / [Trakt](https://trakt.tv/search/tvdb/73244?id_type=show) / [IMDB](https://imdb.com/title/tt0386676/)";

#[test]
fn grab_embed() {
    let payload = discord(DiscordSettings {
        username: Some("Bot".into()),
        avatar: Some("https://example.com/a.png".into()),
        ..settings()
    })
    .build_grab(&fixtures::grab());
    assert_eq!(
        value(&payload),
        json!({
            "username": "Bot",
            "avatar_url": "https://example.com/a.png",
            "embeds": [{
                "description": "Episode Grabbed",
                "title": "The Office (US) - 2x01 - Episode 1",
                "color": 16761392,
                "url": "http://thetvdb.com/?tab=series&id=73244",
                "author": author(),
                "thumbnail": { "url": "https://artworks.thetvdb.com/poster.jpg" },
                "image": { "url": "https://artworks.thetvdb.com/fanart.jpg" },
                "fields": [
                    { "name": "Overview", "value": "Overview 1", "inline": false },
                    { "name": "Rating", "value": "8.6", "inline": false },
                    { "name": "Genres", "value": "Comedy, Sitcom", "inline": false },
                    { "name": "Quality", "value": "WEBDL-1080p", "inline": true },
                    { "name": "Group", "value": "GRP", "inline": false },
                    { "name": "Size", "value": "1.5 GB", "inline": true },
                    { "name": "Links", "value": LINKS, "inline": false },
                    { "name": "Release", "value": "```The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP```", "inline": false },
                    { "name": "Indexer", "value": "NZBgeek", "inline": false },
                    { "name": "Custom Formats", "value": "Proper", "inline": false },
                    { "name": "Custom Format Score", "value": "10", "inline": false }
                ]
            }]
        })
    );
}

#[test]
fn grab_fields_follow_selection_order() {
    let payload = discord(DiscordSettings {
        author: Some("Custom".into()),
        grab_fields: vec![10, 3],
        ..settings()
    })
    .build_grab(&fixtures::grab());
    let v = value(&payload);
    let embed = &v["embeds"][0];
    assert_eq!(embed["author"]["name"], "Custom");
    assert!(embed.get("thumbnail").is_none());
    assert!(embed.get("image").is_none());
    assert_eq!(
        embed["fields"],
        json!([
            { "name": "Indexer", "value": "NZBgeek", "inline": false },
            { "name": "Quality", "value": "WEBDL-1080p", "inline": true }
        ])
    );
}

#[test]
fn download_and_upgrade_embeds() {
    let d = discord(DiscordSettings {
        import_fields: (0..=14).collect(),
        ..settings()
    });

    let v = value(&d.build_download(&fixtures::download(false)));
    let embed = &v["embeds"][0];
    assert_eq!(embed["description"], "Episode Imported");
    assert_eq!(embed["color"], 2605644);
    assert_eq!(
        embed["fields"],
        json!([
            { "name": "Overview", "value": "Overview 1", "inline": false },
            { "name": "Rating", "value": "8.6", "inline": false },
            { "name": "Genres", "value": "Comedy, Sitcom", "inline": false },
            { "name": "Quality", "value": "WEBDL-1080p", "inline": true },
            { "name": "Codecs", "value": "h264 / EAC3 5.1", "inline": true },
            { "name": "Group", "value": "GRP", "inline": false },
            { "name": "Size", "value": "1.2 GB", "inline": true },
            { "name": "Languages", "value": "eng/eng/fre", "inline": false },
            { "name": "Subtitles", "value": "eng", "inline": false },
            { "name": "Links", "value": LINKS, "inline": false },
            { "name": "Release", "value": "```The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP```", "inline": false },
            { "name": "Custom Formats", "value": "Proper", "inline": false },
            { "name": "Custom Format Score", "value": "10", "inline": false }
        ])
    );

    let v = value(&d.build_download(&fixtures::download(true)));
    assert_eq!(v["embeds"][0]["description"], "Episode Upgraded");
    assert_eq!(v["embeds"][0]["color"], 4089856);
}

#[test]
fn import_complete_embed() {
    let v = value(&discord(settings()).build_import_complete(&fixtures::import_complete()));
    let embed = &v["embeds"][0];
    assert_eq!(embed["description"], "Import Complete");
    assert_eq!(
        embed["title"],
        "The Office (US) - 2x01x02 - Episode 1 + Episode 2"
    );
    let fields = embed["fields"].as_array().expect("fields");
    let size = fields.iter().find(|f| f["name"] == "Size").expect("size");
    // No release: sum of the file sizes (2 x 1.2 GB).
    assert_eq!(size["value"], "2.4 GB");
    let release = fields
        .iter()
        .find(|f| f["name"] == "Release")
        .expect("release");
    assert_eq!(release["value"], "```The.Office.US.S02.1080p.WEB-DL-GRP```");
}

#[test]
fn other_event_embeds() {
    let d = discord(settings());

    assert_eq!(
        value(&d.build_rename(&fixtures::rename())),
        json!({ "content": "Renamed", "embeds": [{ "title": "The Office (US)", "color": 0 }] })
    );

    let v = value(&d.build_episode_file_delete(&fixtures::episode_delete()));
    assert_eq!(v["embeds"][0]["description"], "Episode Deleted");
    assert_eq!(v["embeds"][0]["color"], 15749200);
    assert_eq!(
        v["embeds"][0]["fields"],
        json!([
            { "name": "Reason", "value": "Manual", "inline": false },
            { "name": "File name", "value": "```/tv/The Office (US)/Season 02/The Office (US) - S02E01.mkv```", "inline": false }
        ])
    );

    // Series add/delete embeds carry no timestamp.
    let v = serde_json::to_value(d.build_series_add(&fixtures::series_add())).expect("json");
    assert_eq!(
        v["embeds"][0],
        json!({
            "description": "Series Added",
            "title": "The Office (US)",
            "color": 2605644,
            "url": "http://thetvdb.com/?tab=series&id=73244",
            "author": author(),
            "thumbnail": { "url": "https://artworks.thetvdb.com/poster.jpg" },
            "image": { "url": "https://artworks.thetvdb.com/fanart.jpg" },
            "fields": [{ "name": "Links", "value": LINKS, "inline": false }]
        })
    );
    let v = value(&d.build_series_delete(&fixtures::series_delete()));
    assert_eq!(
        v["embeds"][0]["description"],
        "Series removed and all files were deleted"
    );
    assert_eq!(v["embeds"][0]["color"], 15749200);

    let v = value(&d.build_health_issue(&fixtures::health()));
    assert_eq!(
        v["embeds"][0],
        json!({
            "description": "Indexers unavailable due to failures: NZBgeek",
            "title": "IndexerStatusCheck",
            "color": 16753920,
            "author": author()
        })
    );
    let mut error = fixtures::health();
    error.kind = sonarr_notify::HealthCheckResult::Error;
    assert_eq!(
        value(&d.build_health_issue(&error))["embeds"][0]["color"],
        15749200
    );

    let v = value(&d.build_health_restored(&fixtures::health()));
    assert_eq!(
        v["embeds"][0]["title"],
        "Health Issue Resolved: IndexerStatusCheck"
    );
    assert_eq!(
        v["embeds"][0]["description"],
        "The following issue is now resolved: Indexers unavailable due to failures: NZBgeek"
    );

    let v = value(&d.build_application_update(&fixtures::application_update()));
    assert_eq!(
        v["embeds"][0],
        json!({
            "title": "Application Updated",
            "color": 16761392,
            "author": author(),
            "fields": [
                { "name": "Previous Version", "value": "4.0.0.1", "inline": false },
                { "name": "New Version", "value": "4.0.1.2", "inline": false }
            ]
        })
    );
}

#[test]
fn manual_interaction_embed() {
    let d = discord(settings());
    let v = value(&d.build_manual_interaction_required(&fixtures::manual_interaction()));
    let embed = &v["embeds"][0];
    assert_eq!(embed["description"], "Manual interaction needed");
    assert_eq!(embed["title"], "The Office (US) - 2x01 - Episode 1");
    let names: Vec<&str> = embed["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|f| f["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["Overview", "Rating", "Genres", "Quality", "Group", "Size", "Links", "Download"]
    );

    let mut message = fixtures::manual_interaction();
    message.series = None;
    message.episodes.clear();
    let v = value(&d.build_manual_interaction_required(&message));
    let embed = &v["embeds"][0];
    assert!(embed.get("title").is_none());
    assert!(embed.get("url").is_none());
    assert_eq!(embed["thumbnail"], json!({}));
}

#[test]
fn daily_and_multi_season_titles() {
    let d = discord(settings());
    let mut grab = fixtures::grab();
    grab.series.series_type = sonarr_notify::SeriesType::Daily;
    let v = value(&d.build_grab(&grab));
    assert_eq!(
        v["embeds"][0]["title"],
        "The Office (US) - 2005-09-20 - Episode 1"
    );

    let mut grab = fixtures::grab();
    let mut other = fixtures::episode(1);
    other.season_number = 3;
    grab.episodes.push(other);
    let v = value(&d.build_grab(&grab));
    assert_eq!(v["embeds"][0]["title"], "The Office (US) - Seasons 2-3");
}

#[test]
fn overview_is_truncated() {
    let mut grab = fixtures::grab();
    grab.episodes[0].overview = Some("a".repeat(301));
    let v = value(&discord(settings()).build_grab(&grab));
    let overview = &v["embeds"][0]["fields"][0]["value"];
    assert_eq!(overview.as_str().map(str::len), Some(303));
    assert!(overview.as_str().unwrap_or_default().ends_with("a..."));
}

#[tokio::test]
async fn posts_payloads_to_webhook_url() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/webhooks/1/token"))
        .and(header("content-type", "application/json"))
        .respond_with(ResponseTemplate::new(204))
        .expect(3)
        .mount(&server)
        .await;

    let d = discord(DiscordSettings {
        web_hook_url: format!("{}/api/webhooks/1/token", server.uri()),
        ..DiscordSettings::default()
    });
    d.on_grab(&fixtures::grab()).await.expect("grab");
    d.on_health_issue(&fixtures::health())
        .await
        .expect("health");
    d.test().await.expect("test");

    let requests = server.received_requests().await.expect("requests");
    let test: Value = serde_json::from_slice(&requests[2].body).expect("json");
    let content = test["content"].as_str().expect("content");
    assert!(content.starts_with("Test message from Sonarr posted at "));
    assert!(test.get("embeds").is_none());
}

#[tokio::test]
async fn failed_post_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let d = discord(DiscordSettings {
        web_hook_url: server.uri(),
        ..DiscordSettings::default()
    });
    assert!(d.on_grab(&fixtures::grab()).await.is_err());
    assert!(d.test().await.is_err());
}

#[test]
fn settings_from_upstream_json() {
    let s: DiscordSettings = serde_json::from_str(
        r#"{"webHookUrl":"https://discord.com/api/webhooks/1/x","username":"Sonarr","grabFields":[0,1],"importFields":[],"manualInteractionFields":[7]}"#,
    )
    .expect("settings");
    assert_eq!(s.grab_fields, [0, 1]);
    assert!(s.import_fields.is_empty());
    s.validate().expect("valid");
    let defaults = DiscordSettings::default();
    assert_eq!(defaults.grab_fields.len(), 13);
    assert_eq!(defaults.import_fields.len(), 13);
    assert_eq!(defaults.manual_interaction_fields.len(), 10);
}
