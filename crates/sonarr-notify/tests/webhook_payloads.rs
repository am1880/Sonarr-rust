//! Wire-format snapshots of every webhook payload (upstream
//! `WebhookBase.Build*`).

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use sonarr_notify::webhook::WebhookPayloadBuilder;

fn builder() -> WebhookPayloadBuilder {
    WebhookPayloadBuilder::new("Sonarr", "https://sonarr.example.com")
}

fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).expect("serialize")
}

/// Snapshots are kept under `tests/fixtures/webhook/snapshots`.
macro_rules! snapshot {
    ($value:expr) => {{
        let mut settings = insta::Settings::clone_current();
        settings.set_snapshot_path("fixtures/webhook/snapshots");
        settings.set_prepend_module_to_snapshot(false);
        settings.bind(|| insta::assert_snapshot!(json($value)));
    }};
}

#[test]
fn grab_payload() {
    snapshot!(&builder().grab(&fixtures::grab()));
}

#[test]
fn download_payload() {
    snapshot!(&builder().download(&fixtures::download(false)));
}

#[test]
fn upgrade_payload() {
    snapshot!(&builder().download(&fixtures::download(true)));
}

#[test]
fn download_without_release_payload_keeps_release_object() {
    let mut message = fixtures::download(false);
    message.release = None;
    let value = serde_json::to_value(builder().download(&message)).expect("value");
    assert_eq!(
        value["release"],
        serde_json::json!({ "indexerFlags": ["Freeleech"], "releaseType": "singleEpisode" })
    );
}

#[test]
fn import_complete_payload() {
    snapshot!(&builder().import_complete(&fixtures::import_complete()));
}

#[test]
fn rename_payload() {
    snapshot!(&builder().rename(&fixtures::rename()));
}

#[test]
fn episode_file_delete_payload() {
    snapshot!(&builder().episode_file_delete(&fixtures::episode_delete()));
}

#[test]
fn series_add_payload() {
    snapshot!(&builder().series_add(&fixtures::series_add()));
}

#[test]
fn series_delete_payload() {
    snapshot!(&builder().series_delete(&fixtures::series_delete()));
}

#[test]
fn health_payload() {
    snapshot!(&builder().health(&fixtures::health()));
}

#[test]
fn health_restored_payload() {
    snapshot!(&builder().health_restored(&fixtures::health()));
}

#[test]
fn application_update_payload() {
    snapshot!(&builder().application_update(&fixtures::application_update()));
}

#[test]
fn manual_interaction_payload() {
    snapshot!(&builder().manual_interaction_required(&fixtures::manual_interaction()));
}

#[test]
fn manual_interaction_without_series_omits_series() {
    let mut message = fixtures::manual_interaction();
    message.series = None;
    message.release = None;
    let value =
        serde_json::to_value(builder().manual_interaction_required(&message)).expect("value");
    assert!(value.get("series").is_none());
    assert_eq!(
        value["release"],
        serde_json::json!({ "releaseType": "unknown" })
    );
    assert_eq!(value["downloadStatus"], "Warning");
}

#[test]
fn test_event_payload() {
    snapshot!(&builder().test());
}

#[test]
fn event_type_is_last_and_pascal_case() {
    let text = serde_json::to_string(&builder().grab(&fixtures::grab())).expect("json");
    assert!(text.ends_with(
        r#""eventType":"Grab","instanceName":"Sonarr","applicationUrl":"https://sonarr.example.com"}"#
    ));
}
