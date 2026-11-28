use super::*;

const ALL_EVENTS: [NotificationEvent; 13] = [
    NotificationEvent::Grab,
    NotificationEvent::Download,
    NotificationEvent::Upgrade,
    NotificationEvent::ImportComplete,
    NotificationEvent::Rename,
    NotificationEvent::SeriesAdd,
    NotificationEvent::SeriesDelete,
    NotificationEvent::EpisodeFileDelete,
    NotificationEvent::EpisodeFileDeleteForUpgrade,
    NotificationEvent::HealthIssue,
    NotificationEvent::HealthRestored,
    NotificationEvent::ApplicationUpdate,
    NotificationEvent::ManualInteractionRequired,
];

fn build(implementation: &str) -> Box<dyn Notification> {
    create_notification(
        implementation,
        NotificationDefinition {
            id: 7,
            name: "My connection".into(),
            implementation: implementation.into(),
            ..Default::default()
        },
        &serde_json::Value::Null,
        reqwest::Client::new(),
        AppContext::default(),
    )
    .unwrap_or_else(|e| panic!("{implementation}: {e}"))
}

#[test]
fn every_stored_implementation_name_is_registered() {
    for name in [
        "Webhook",
        "Discord",
        "Slack",
        "Telegram",
        "Email",
        "CustomScript",
        "PlexServer",
        "MediaBrowser",
        "Xbmc",
        "Pushover",
        "Gotify",
        "Ntfy",
        "Apprise",
        "Notifiarr",
        "PushBullet",
        "MailGun",
        "SendGrid",
        "Signal",
        "Simplepush",
        "Prowl",
        "SynologyIndexer",
        "Trakt",
        "Join",
        "Pushcut",
        "Twitter",
    ] {
        let n = build(name);
        assert_eq!(n.definition().map(|d| d.id), Some(7), "{name}");
        assert!(implementation(name).is_some(), "{name}");
        assert!(default_settings(name).is_some(), "{name}");
        assert!(!settings_schema(name).is_empty(), "{name}");
    }
    assert_eq!(implementations().len(), DEFS.len());
}

#[test]
fn unknown_implementation_is_an_error() {
    let err = create_notification(
        "FutureNotifier",
        NotificationDefinition::default(),
        &serde_json::Value::Null,
        reqwest::Client::new(),
        AppContext::default(),
    )
    .err();
    assert!(
        matches!(err, Some(NotifyError::UnknownImplementation(ref n)) if n == "FutureNotifier")
    );
    assert!(settings_schema("FutureNotifier").is_empty());
    assert!(default_settings("FutureNotifier").is_none());
}

#[test]
fn invalid_settings_json_is_an_error() {
    let err = create_notification(
        "Discord",
        NotificationDefinition::default(),
        &serde_json::json!({ "grabFields": "not a list" }),
        reqwest::Client::new(),
        AppContext::default(),
    )
    .err();
    assert!(matches!(err, Some(NotifyError::Settings(_))));
}

/// The static `SupportsOn*` flags (from upstream's overridden methods)
/// agree with what each provider reports.
#[test]
fn supports_flags_match_providers() {
    for info in implementations() {
        let n = build(info.implementation);
        for event in ALL_EVENTS {
            assert_eq!(
                n.supports(event),
                info.supports(event),
                "{} {event:?}",
                info.implementation
            );
        }
    }
}

/// Every schema field names a property of the settings JSON the provider
/// reads (so stored settings, the schema and the Rust structs agree).
#[test]
fn schema_fields_exist_in_default_settings() {
    for info in implementations() {
        let defaults = default_settings(info.implementation).unwrap_or_default();
        let object = defaults.as_object().cloned().unwrap_or_default();
        for field in settings_schema(info.implementation) {
            // `[JsonIgnore]` upstream: only used by the UI, never stored.
            if (info.implementation, field.name.as_str()) == ("PlexServer", "server") {
                assert!(field.value.is_null());
                continue;
            }
            assert!(
                object.contains_key(&field.name),
                "{}: settings lack `{}` (have {:?})",
                info.implementation,
                field.name,
                object.keys().collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn provider_display_names_match_upstream() {
    for info in implementations() {
        assert_eq!(build(info.implementation).name(), info.name);
    }
}

#[test]
fn discord_schema_matches_upstream() {
    let fields = settings_schema("Discord");
    let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "webHookUrl",
            "username",
            "avatar",
            "author",
            "grabFields",
            "importFields",
            "manualInteractionFields"
        ]
    );
    let url = &fields[0];
    assert_eq!(url.label.as_deref(), Some("Webhook URL"));
    assert_eq!(url.field_type, FieldType::Textbox);
    assert_eq!(fields[1].privacy, PrivacyLevel::UserName);
    let grab = &fields[4];
    assert_eq!(grab.field_type.as_str(), "select");
    assert_eq!(grab.select_options[1].name, "Rating");
    assert_eq!(grab.value, serde_json::json!((0..=12).collect::<Vec<_>>()));
}

#[test]
fn tokens_and_privacy_are_resolved() {
    let plex = settings_schema("PlexServer");
    let ssl = plex.iter().find(|f| f.name == "useSsl").expect("useSsl");
    assert_eq!(
        ssl.help_text.as_deref(),
        Some("Connect to Plex over HTTPS instead of HTTP")
    );
    let token = plex.iter().find(|f| f.name == "authToken").expect("token");
    assert!(token.privacy.is_secret());

    let info = implementation("PlexServer").expect("plex");
    assert_eq!(info.name, "Plex Media Server");
    assert_eq!(info.config_contract, "PlexServerSettings");
    assert_eq!(
        info.info_link,
        "https://wiki.servarr.com/sonarr/supported#plexserver"
    );
    assert!(info.supports_on_upgrade && !info.supports_on_grab);

    let script = implementation("CustomScript").expect("script");
    assert_eq!(script.name, "Custom Script");
    assert!(script.message.is_some());
}

#[test]
fn definition_event_flags() {
    let def = NotificationDefinition {
        on_download: true,
        on_upgrade: true,
        on_episode_file_delete_for_upgrade: true,
        ..Default::default()
    };
    assert!(def.enable());
    assert!(def.is_enabled_for(NotificationEvent::Upgrade));
    assert!(!def.is_enabled_for(NotificationEvent::EpisodeFileDeleteForUpgrade));
    assert!(!NotificationDefinition::default().enable());
}
