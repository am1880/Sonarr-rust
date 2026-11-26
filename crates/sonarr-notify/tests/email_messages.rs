//! Email subjects/bodies (upstream `Email.cs`), MIME construction and the
//! settings validator (port of `EmailSettingsValidatorFixture`).

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use pretty_assertions::assert_eq;
use sonarr_notify::email::{
    Email, EmailEncryptionType, EmailMessage, EmailSettings, EmailTransport,
};
use sonarr_notify::{Notification, NotificationEvent, NotifyError};

#[derive(Default)]
struct Capture {
    sent: Mutex<Vec<EmailMessage>>,
    fail: bool,
}

#[async_trait]
impl EmailTransport for Capture {
    async fn send(
        &self,
        _settings: &EmailSettings,
        message: &EmailMessage,
    ) -> Result<(), NotifyError> {
        if self.fail {
            return Err(NotifyError::Other("connection refused".into()));
        }
        self.sent.lock().expect("lock").push(message.clone());
        Ok(())
    }
}

fn settings() -> EmailSettings {
    EmailSettings {
        server: "someserver".into(),
        port: 567,
        use_encryption: EmailEncryptionType::Always as i32,
        from: "dont@email.me".into(),
        to: vec!["dont@email.me".into()],
        ..EmailSettings::default()
    }
}

fn email() -> (Email, Arc<Capture>) {
    let capture = Arc::new(Capture::default());
    let settings = EmailSettings {
        cc: vec!["cc@example.com".into()],
        bcc: vec!["Hidden <bcc@example.com>".into()],
        ..settings()
    };
    (Email::with_transport(settings, capture.clone()), capture)
}

#[tokio::test]
async fn subjects_and_bodies() {
    let (e, capture) = email();
    e.on_grab(&fixtures::grab()).await.expect("grab");
    e.on_download(&fixtures::download(false))
        .await
        .expect("download");
    e.on_import_complete(&fixtures::import_complete())
        .await
        .expect("import complete");
    e.on_episode_file_delete(&fixtures::episode_delete())
        .await
        .expect("delete");
    e.on_series_add(&fixtures::series_add()).await.expect("add");
    e.on_series_delete(&fixtures::series_delete())
        .await
        .expect("series delete");
    e.on_health_issue(&fixtures::health())
        .await
        .expect("health");
    e.on_health_restored(&fixtures::health())
        .await
        .expect("restored");
    e.on_application_update(&fixtures::application_update())
        .await
        .expect("update");
    e.on_manual_interaction_required(&fixtures::manual_interaction())
        .await
        .expect("manual");
    e.test().await.expect("test");

    let sent = capture.sent.lock().expect("lock").clone();
    let pairs: Vec<(&str, &str)> = sent
        .iter()
        .map(|m| (m.subject.as_str(), m.body.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            (
                "Sonarr - Episode Grabbed",
                "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2] sent to queue."
            ),
            (
                "Sonarr - Episode Downloaded",
                "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2] Downloaded and sorted."
            ),
            (
                "Import Complete",
                "All expected episode files in The Office (US) - 2x01-2x02 downloaded and sorted."
            ),
            (
                "Sonarr - Episode Deleted",
                "The Office (US) - 2x01 - Episode 1 deleted."
            ),
            ("Sonarr - Series Added", "The Office (US) (2005) added"),
            ("Sonarr - Series Deleted", "The Office (US) (2005) deleted"),
            (
                "Sonarr - Health Check Failure",
                "Indexers unavailable due to failures: NZBgeek"
            ),
            (
                "Sonarr - Health Check Restored",
                "The following issue is now resolved: Indexers unavailable due to failures: NZBgeek"
            ),
            (
                "Sonarr - Application Updated",
                "Sonarr updated from 4.0.0.1 to 4.0.1.2"
            ),
            (
                "Sonarr - Manual Interaction",
                "The Office (US) - 2x01 - Episode 1 [WEBDL-1080p v2] requires manual interaction."
            ),
            (
                "Sonarr - Test Notification",
                "Success! You have properly configured your email notification settings"
            ),
        ]
    );
    assert_eq!(sent[0].from, "dont@email.me");
    assert_eq!(sent[0].to, ["dont@email.me"]);
    assert_eq!(sent[0].cc, ["cc@example.com"]);
    assert_eq!(sent[0].bcc, ["Hidden <bcc@example.com>"]);
}

#[test]
fn mime_message_construction() {
    let (e, _) = email();
    let message = e.build_message("Sonarr - Episode Grabbed", "Body text");
    let mime = message.to_lettre().expect("mime");
    let formatted = String::from_utf8(mime.formatted()).expect("utf8");
    assert!(formatted.contains("From: dont@email.me\r\n"), "{formatted}");
    assert!(formatted.contains("To: dont@email.me\r\n"));
    assert!(formatted.contains("Cc: cc@example.com\r\n"));
    // Bcc recipients are in the envelope only.
    assert!(!formatted.contains("bcc@example.com"));
    assert!(formatted.contains("Subject: Sonarr - Episode Grabbed\r\n"));
    assert!(formatted.contains("Content-Type: text/plain"));
    assert!(formatted.contains("Body text"));
    let envelope = mime.envelope();
    assert_eq!(envelope.to().len(), 3);
}

#[tokio::test]
async fn invalid_address_and_transport_errors() {
    let capture = Arc::new(Capture::default());
    let e = Email::with_transport(
        EmailSettings {
            to: vec!["sonarr".into()],
            ..settings()
        },
        capture.clone(),
    );
    assert!(matches!(
        e.on_grab(&fixtures::grab()).await,
        Err(NotifyError::InvalidConfig(_))
    ));
    assert!(capture.sent.lock().expect("lock").is_empty());

    let failing = Arc::new(Capture {
        fail: true,
        ..Capture::default()
    });
    let e = Email::with_transport(settings(), failing);
    let err = e.test().await.expect_err("fails");
    assert!(err.to_string().contains("Unable to send test message"));
}

#[test]
fn supports_and_name() {
    let e = Email::new(settings());
    assert_eq!(e.name(), "Email");
    assert!(!e.supports(NotificationEvent::Rename));
    assert!(e.supports(NotificationEvent::ManualInteractionRequired));
}

// Port of upstream EmailSettingsValidatorFixture.

#[test]
fn should_be_valid_if_all_settings_valid() {
    assert!(settings().validate().is_ok());
}

#[test]
fn should_not_be_valid_if_port_is_out_of_range() {
    let s = EmailSettings {
        port: 900_000,
        ..settings()
    };
    assert!(s.validate().is_err());
}

#[test]
fn should_not_be_valid_if_server_is_empty() {
    let s = EmailSettings {
        server: String::new(),
        ..settings()
    };
    assert!(s.validate().is_err());
}

#[test]
fn should_not_be_valid_if_from_is_empty() {
    let s = EmailSettings {
        from: String::new(),
        ..settings()
    };
    assert!(s.validate().is_err());
}

#[test]
fn should_not_be_valid_if_to_cc_or_bcc_is_invalid() {
    for email in ["sonarr", "email.me"] {
        let to = EmailSettings {
            to: vec![email.into()],
            ..settings()
        };
        assert!(to.validate().is_err(), "to {email}");
        let cc = EmailSettings {
            cc: vec![email.into()],
            ..settings()
        };
        assert!(cc.validate().is_err(), "cc {email}");
        let bcc = EmailSettings {
            bcc: vec![email.into()],
            ..settings()
        };
        assert!(bcc.validate().is_err(), "bcc {email}");
    }
}

#[test]
fn should_not_be_valid_if_to_bcc_cc_are_all_empty() {
    let s = EmailSettings {
        to: vec![],
        cc: vec![],
        bcc: vec![],
        ..settings()
    };
    assert!(s.validate().is_err());
}

#[test]
fn should_be_valid_if_only_one_recipient_list_is_set() {
    for (to, cc, bcc) in [
        (vec!["a@b.c".to_string()], vec![], vec![]),
        (vec![], vec!["a@b.c".to_string()], vec![]),
        (vec![], vec![], vec!["a@b.c".to_string()]),
    ] {
        let s = EmailSettings {
            to,
            cc,
            bcc,
            ..settings()
        };
        assert!(s.validate().is_ok());
    }
}

#[test]
fn settings_from_upstream_json() {
    let s: EmailSettings = serde_json::from_str(
        r#"{"server":"smtp.example.com","port":465,"useEncryption":1,"username":"u","password":"secret",
            "from":"Sonarr <sonarr@example.com>","to":["me@example.com"],"cc":[],"bcc":[]}"#,
    )
    .expect("settings");
    assert_eq!(s.encryption(), EmailEncryptionType::Always);
    s.validate().expect("valid");
    assert!(!format!("{s:?}").contains("secret"));
    let defaults = EmailSettings::default();
    assert_eq!(defaults.port, 587);
    assert_eq!(defaults.encryption(), EmailEncryptionType::Preferred);
}
