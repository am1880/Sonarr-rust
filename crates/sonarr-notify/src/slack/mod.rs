//! Slack notification (incoming webhook with attachments), ported from
//! upstream `NzbDrone.Core/Notifications/Slack`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::common;
use crate::common::dotnet::{self, format_season_numbers};
use crate::common::{post_json, validate_url};
use crate::messages::*;
use crate::{Notification, NotifyError};

/// `SlackSettings`, as stored in the `Notifications.Settings` column.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SlackSettings {
    pub web_hook_url: String,
    pub username: Option<String>,
    pub icon: Option<String>,
    pub channel: Option<String>,
}

impl std::fmt::Debug for SlackSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlackSettings")
            .field("username", &self.username)
            .field("icon", &self.icon)
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

impl SlackSettings {
    /// Upstream `SlackSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        validate_url(&self.web_hook_url, "WebHookUrl")?;
        if self.username.as_deref().is_none_or(str::is_empty) {
            return Err(NotifyError::InvalidConfig(
                "Username: must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

/// Slack `Attachment`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Attachment {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `SlackPayload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlackPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(rename = "icon_emoji", skip_serializing_if = "Option::is_none")]
    pub icon_emoji: Option<String>,
    #[serde(rename = "icon_url", skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
}

/// The Slack notification.
pub struct Slack {
    settings: SlackSettings,
    machine_name: String,
    client: reqwest::Client,
}

/// `Environment.MachineName`.
fn machine_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .or_else(|| {
            std::fs::read_to_string("/proc/sys/kernel/hostname")
                .ok()
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty())
        })
        .unwrap_or_else(|| "localhost".to_string())
}

/// Upstream Slack `GetTitle`.
pub fn attachment_title(series: &SeriesInfo, episodes: &[EpisodeInfo]) -> String {
    let Some(first) = episodes.first() else {
        return series.title.clone();
    };
    if series.series_type == SeriesType::Daily {
        return format!(
            "{} - {} - {}",
            series.title,
            first.air_date.as_deref().unwrap_or_default(),
            first.title
        );
    }
    let seasons: Vec<i32> = episodes.iter().map(|e| e.season_number).collect();
    let mut distinct = seasons.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() > 1 {
        return format!("{} - {}", series.title, format_season_numbers(&seasons));
    }
    let numbers: String = episodes
        .iter()
        .map(|e| format!("x{:02}", e.episode_number))
        .collect();
    let titles = episodes
        .iter()
        .map(|e| e.title.as_str())
        .collect::<Vec<_>>()
        .join(" + ");
    format!(
        "{} - {}{} - {}",
        series.title, first.season_number, numbers, titles
    )
}

fn attachment(
    fallback: Option<&str>,
    title: &str,
    text: Option<&str>,
    color: Option<&str>,
) -> Attachment {
    Attachment {
        fallback: fallback.map(str::to_string),
        title: Some(title.to_string()),
        text: text.map(str::to_string),
        color: color.map(str::to_string),
    }
}

impl Slack {
    pub fn new(settings: SlackSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, common::http_client()?))
    }

    pub fn with_client(settings: SlackSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            machine_name: machine_name(),
            client,
        }
    }

    /// Overrides the machine name used as the title of application-update
    /// and manual-interaction attachments.
    pub fn with_machine_name(mut self, machine_name: impl Into<String>) -> Self {
        self.machine_name = machine_name.into();
        self
    }

    pub fn settings(&self) -> &SlackSettings {
        &self.settings
    }

    /// Upstream `CreatePayload`.
    pub fn create_payload(
        &self,
        message: &str,
        attachments: Option<Vec<Attachment>>,
    ) -> SlackPayload {
        let mut payload = SlackPayload {
            text: Some(message.to_string()),
            username: self.settings.username.clone(),
            icon_emoji: None,
            icon_url: None,
            channel: None,
            attachments,
        };
        if let Some(icon) = self
            .settings
            .icon
            .as_deref()
            .filter(|i| !i.trim().is_empty())
        {
            if icon.starts_with(':') && icon.ends_with(':') {
                payload.icon_emoji = Some(icon.to_string());
            } else {
                payload.icon_url = Some(icon.to_string());
            }
        }
        if let Some(channel) = self
            .settings
            .channel
            .as_deref()
            .filter(|c| !c.trim().is_empty())
        {
            payload.channel = Some(channel.to_string());
        }
        payload
    }

    pub fn build_grab(&self, m: &GrabMessage) -> SlackPayload {
        self.create_payload(
            &format!("Grabbed: {}", m.message),
            Some(vec![attachment(
                Some(&m.message),
                &m.series.title,
                Some(&m.message),
                Some("warning"),
            )]),
        )
    }

    pub fn build_download(&self, m: &DownloadMessage) -> SlackPayload {
        self.create_payload(
            &format!("Imported: {}", m.message),
            Some(vec![attachment(
                Some(&m.message),
                &m.series.title,
                Some(&m.message),
                Some("good"),
            )]),
        )
    }

    pub fn build_import_complete(&self, m: &ImportCompleteMessage) -> SlackPayload {
        self.create_payload(
            &format!("Imported all expected episodes: {}", m.message),
            Some(vec![attachment(
                Some(&m.message),
                &m.series.title,
                Some(&m.message),
                Some("good"),
            )]),
        )
    }

    pub fn build_rename(&self, m: &RenameMessage) -> SlackPayload {
        self.create_payload(
            "Renamed",
            Some(vec![attachment(None, &m.series.title, None, None)]),
        )
    }

    pub fn build_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> SlackPayload {
        self.create_payload(
            "Episode Deleted",
            Some(vec![attachment(
                None,
                &attachment_title(&m.series, &m.episodes),
                None,
                None,
            )]),
        )
    }

    pub fn build_series_add(&self, m: &SeriesAddMessage) -> SlackPayload {
        self.create_payload(
            "Series Added",
            Some(vec![attachment(None, &m.series.title, None, None)]),
        )
    }

    pub fn build_series_delete(&self, m: &SeriesDeleteMessage) -> SlackPayload {
        self.create_payload(
            "Series Deleted",
            Some(vec![attachment(
                None,
                &m.series.title,
                Some(&m.deleted_files_message),
                None,
            )]),
        )
    }

    pub fn build_health_issue(&self, check: &HealthCheck) -> SlackPayload {
        let color = if check.kind == HealthCheckResult::Warning {
            "warning"
        } else {
            "danger"
        };
        self.create_payload(
            "Health Issue",
            Some(vec![attachment(
                None,
                &check.source,
                Some(&check.message),
                Some(color),
            )]),
        )
    }

    pub fn build_health_restored(&self, check: &HealthCheck) -> SlackPayload {
        self.create_payload(
            "Health Issue Resolved",
            Some(vec![attachment(
                None,
                &check.source,
                Some(&format!(
                    "The following issue is now resolved: {}",
                    check.message
                )),
                Some("good"),
            )]),
        )
    }

    pub fn build_application_update(&self, m: &ApplicationUpdateMessage) -> SlackPayload {
        self.create_payload(
            "Application Updated",
            Some(vec![attachment(
                None,
                &self.machine_name,
                Some(&m.message),
                Some("good"),
            )]),
        )
    }

    pub fn build_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> SlackPayload {
        self.create_payload(
            "Manual Interaction Required",
            Some(vec![attachment(
                None,
                &self.machine_name,
                Some(&m.message),
                Some("warning"),
            )]),
        )
    }

    pub fn build_test(&self) -> SlackPayload {
        self.create_payload(
            &format!(
                "Test message from Sonarr posted at {}",
                dotnet::invariant_now()
            ),
            None,
        )
    }

    /// Upstream `SlackProxy.SendPayload`.
    async fn send(&self, payload: &SlackPayload) -> Result<(), NotifyError> {
        post_json(&self.client, &self.settings.web_hook_url, payload)
            .await
            .map(|_| ())
            .map_err(|e| {
                tracing::error!("Unable to post payload to Slack: {e}");
                e
            })
    }
}

#[async_trait]
impl Notification for Slack {
    fn name(&self) -> &str {
        "Slack"
    }

    fn link(&self) -> &str {
        "https://my.slack.com/services/new/incoming-webhook/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    fn test_failure_field(&self, _error: &NotifyError) -> &'static str {
        "Unable to post"
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send(&self.build_grab(message)).await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send(&self.build_download(message)).await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send(&self.build_import_complete(message)).await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.send(&self.build_rename(message)).await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send(&self.build_series_add(message)).await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send(&self.build_series_delete(message)).await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.build_episode_file_delete(message)).await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send(&self.build_health_issue(check)).await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send(&self.build_health_restored(previous_check)).await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.build_application_update(message)).await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send(&self.build_manual_interaction_required(message))
            .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.send(&self.build_test())
            .await
            .map_err(|e| NotifyError::Other(format!("Unable to send test message: {e}")))
    }
}
