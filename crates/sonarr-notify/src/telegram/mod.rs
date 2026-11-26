//! Telegram notification (Bot API `sendMessage`), ported from upstream
//! `NzbDrone.Core/Notifications/Telegram`.

use async_trait::async_trait;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};

use crate::common;
use crate::messages::*;
use crate::webhook::dotnet::html_encode;
use crate::{Notification, NotificationEvent, NotifyError};

const API_URL: &str = "https://api.telegram.org";

const EPISODE_GRABBED_TITLE: &str = "Episode Grabbed";
const EPISODE_DOWNLOADED_TITLE: &str = "Episode Downloaded";
const EPISODE_DELETED_TITLE: &str = "Episode Deleted";
const SERIES_ADDED_TITLE: &str = "Series Added";
const SERIES_DELETED_TITLE: &str = "Series Deleted";
const HEALTH_ISSUE_TITLE: &str = "Health Check Failure";
const HEALTH_RESTORED_TITLE: &str = "Health Check Restored";
const APPLICATION_UPDATE_TITLE: &str = "Application Updated";
const MANUAL_INTERACTION_REQUIRED_TITLE: &str = "Manual Interaction";

/// Upstream `MetadataLinkType` (stored as integers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataLinkType {
    Imdb = 0,
    Tvdb = 1,
    Tvmaze = 2,
    Trakt = 3,
}

impl MetadataLinkType {
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Imdb),
            1 => Some(Self::Tvdb),
            2 => Some(Self::Tvmaze),
            3 => Some(Self::Trakt),
            _ => None,
        }
    }
}

/// Upstream `MetadataLinkPreviewType`: `-1` (None) or a
/// [`MetadataLinkType`] value other than TVDb.
pub const LINK_PREVIEW_NONE: i32 = -1;

/// A link appended to the message (upstream `NotificationMetadataLink`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataLink {
    pub kind: Option<MetadataLinkType>,
    pub label: String,
    pub link: String,
}

/// Upstream `NotificationMetadataLinkGenerator.GenerateLinks`.
pub fn generate_links(series: Option<&SeriesInfo>, metadata_links: &[i32]) -> Vec<MetadataLink> {
    let mut links = Vec::new();
    let Some(series) = series else {
        return links;
    };
    for link in metadata_links {
        match MetadataLinkType::from_i32(*link) {
            Some(MetadataLinkType::Imdb) => {
                if let Some(imdb) = series.imdb_id.as_deref().filter(|i| !i.trim().is_empty()) {
                    links.push(MetadataLink {
                        kind: Some(MetadataLinkType::Imdb),
                        label: "IMDb".into(),
                        link: format!("https://www.imdb.com/title/{imdb}"),
                    });
                }
            }
            Some(MetadataLinkType::Tvdb) if series.tvdb_id > 0 => links.push(MetadataLink {
                kind: Some(MetadataLinkType::Tvdb),
                label: "TVDb".into(),
                link: format!("http://www.thetvdb.com/?tab=series&id={}", series.tvdb_id),
            }),
            Some(MetadataLinkType::Trakt) if series.tvdb_id > 0 => links.push(MetadataLink {
                kind: Some(MetadataLinkType::Trakt),
                label: "Trakt".into(),
                link: format!(
                    "http://trakt.tv/search/tvdb/{}?id_type=show",
                    series.tvdb_id
                ),
            }),
            Some(MetadataLinkType::Tvmaze) if series.tv_maze_id > 0 => links.push(MetadataLink {
                kind: Some(MetadataLinkType::Tvmaze),
                label: "TVMaze".into(),
                link: format!("http://www.tvmaze.com/shows/{}/_", series.tv_maze_id),
            }),
            _ => {}
        }
    }
    links
}

/// `TelegramSettings`, as stored in the `Notifications.Settings` column.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TelegramSettings {
    pub bot_token: String,
    pub chat_id: String,
    pub topic_id: Option<i32>,
    pub send_silently: bool,
    pub include_app_name_in_title: bool,
    pub include_instance_name_in_title: bool,
    pub metadata_links: Vec<i32>,
    pub link_preview: i32,
}

impl Default for TelegramSettings {
    fn default() -> Self {
        Self {
            bot_token: String::new(),
            chat_id: String::new(),
            topic_id: None,
            send_silently: false,
            include_app_name_in_title: false,
            include_instance_name_in_title: false,
            metadata_links: Vec::new(),
            link_preview: LINK_PREVIEW_NONE,
        }
    }
}

impl std::fmt::Debug for TelegramSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramSettings")
            .field("chat_id", &self.chat_id)
            .field("topic_id", &self.topic_id)
            .field("send_silently", &self.send_silently)
            .field("include_app_name_in_title", &self.include_app_name_in_title)
            .field(
                "include_instance_name_in_title",
                &self.include_instance_name_in_title,
            )
            .field("metadata_links", &self.metadata_links)
            .field("link_preview", &self.link_preview)
            .finish_non_exhaustive()
    }
}

impl TelegramSettings {
    /// Upstream `TelegramSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let invalid = |m: String| Err(NotifyError::InvalidConfig(m));
        if self.bot_token.trim().is_empty() {
            return invalid("BotToken: must not be empty".into());
        }
        if self.chat_id.trim().is_empty() {
            return invalid("ChatId: must not be empty".into());
        }
        if self.topic_id.is_some_and(|t| t <= 1) {
            return invalid("TopicId: Topic ID must be greater than 1 or empty".into());
        }
        for link in &self.metadata_links {
            if MetadataLinkType::from_i32(*link).is_none() {
                return invalid(format!("MetadataLinks: MetadataLink is not valid: {link}"));
            }
        }
        if !matches!(self.link_preview, -1 | 0 | 2 | 3) {
            return invalid(format!(
                "LinkPreview: Selected value is not valid: {}",
                self.link_preview
            ));
        }
        if self.link_preview != LINK_PREVIEW_NONE
            && !self.metadata_links.contains(&self.link_preview)
        {
            return invalid(
                "LinkPreview: Link Preview must be one of the selected Metadata Links".into(),
            );
        }
        Ok(())
    }
}

/// `TelegramLinkPreviewOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TelegramLinkPreviewOptions {
    pub is_disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// `TelegramPayload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TelegramPayload {
    pub chat_id: String,
    pub parse_mode: String,
    pub text: String,
    pub disable_notification: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i32>,
    pub link_preview_options: TelegramLinkPreviewOptions,
}

/// `TelegramError`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TelegramError {
    #[allow(dead_code)]
    ok: bool,
    #[allow(dead_code)]
    error_code: i32,
    description: String,
}

/// The Telegram notification.
pub struct Telegram {
    settings: TelegramSettings,
    instance_name: String,
    base_url: String,
    client: reqwest::Client,
}

/// Builds the HTML message text (`TelegramProxy.SendNotification`).
pub fn format_message(title: &str, message: &str, links: &[MetadataLink]) -> String {
    let mut text = format!("<b>{}</b>\n", html_encode(title));
    text.push_str(&html_encode(message));
    text.push('\n');
    for link in links {
        text.push_str(&format!(
            "<a href=\"{}\">{}</a>\n",
            link.link,
            html_encode(&link.label)
        ));
    }
    text
}

impl Telegram {
    pub fn new(
        settings: TelegramSettings,
        instance_name: impl Into<String>,
    ) -> Result<Self, NotifyError> {
        Ok(Self::with_client(
            settings,
            instance_name,
            common::http_client()?,
        ))
    }

    pub fn with_client(
        settings: TelegramSettings,
        instance_name: impl Into<String>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            instance_name: instance_name.into(),
            base_url: API_URL.to_string(),
            client,
        }
    }

    /// Overrides the Bot API base URL (tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn settings(&self) -> &TelegramSettings {
        &self.settings
    }

    /// The message title, with the optional app and instance names.
    pub fn title(&self, title: &str) -> String {
        let title = if self.settings.include_app_name_in_title {
            format!("Sonarr - {title}")
        } else {
            title.to_string()
        };
        if self.settings.include_instance_name_in_title {
            format!("{title} - {}", self.instance_name)
        } else {
            title
        }
    }

    fn links(&self, series: Option<&SeriesInfo>) -> Vec<MetadataLink> {
        generate_links(series, &self.settings.metadata_links)
    }

    /// Builds the `sendMessage` body.
    pub fn build_payload(
        &self,
        title: &str,
        message: &str,
        links: &[MetadataLink],
    ) -> TelegramPayload {
        let s = &self.settings;
        TelegramPayload {
            chat_id: s.chat_id.clone(),
            parse_mode: "HTML".to_string(),
            text: format_message(title, message, links),
            disable_notification: s.send_silently,
            message_thread_id: s.topic_id,
            link_preview_options: TelegramLinkPreviewOptions {
                is_disabled: s.link_preview == LINK_PREVIEW_NONE,
                url: links
                    .iter()
                    .find(|l| l.kind.is_some_and(|k| k as i32 == s.link_preview))
                    .map(|l| l.link.clone()),
            },
        }
    }

    async fn send_notification(
        &self,
        title: &str,
        message: &str,
        links: &[MetadataLink],
    ) -> Result<(), NotifyError> {
        let payload = self.build_payload(title, message, links);
        let body = serde_json::to_vec(&payload).map_err(|e| NotifyError::Other(e.to_string()))?;
        let url = format!(
            "{}/bot{}/sendmessage",
            self.base_url, self.settings.bot_token
        );

        let response = self
            .client
            .post(&url)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            // The URL contains the bot token: never include it.
            .map_err(|e| NotifyError::Http(e.without_url()))?;

        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let content = response.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::BAD_REQUEST {
            let error: TelegramError = serde_json::from_str(&content).unwrap_or_default();
            let description = error.description.to_lowercase();
            let property = if description.contains("chat not found")
                || description.contains("group chat was upgraded to a supergroup chat")
            {
                "ChatId"
            } else if description.contains("message thread not found") {
                "TopicId"
            } else {
                "BotToken"
            };
            return Err(NotifyError::InvalidConfig(format!(
                "{property}: Unable to connect: {}",
                error.description
            )));
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::NOT_FOUND {
            return Err(NotifyError::Auth(format!(
                "BotToken: Unable to connect: {content}"
            )));
        }
        Err(NotifyError::HttpStatus {
            status: status.as_u16(),
            message: content,
        })
    }

    async fn send_for(
        &self,
        title: &str,
        message: &str,
        series: Option<&SeriesInfo>,
    ) -> Result<(), NotifyError> {
        let links = self.links(series);
        self.send_notification(&self.title(title), message, &links)
            .await
    }
}

#[async_trait]
impl Notification for Telegram {
    fn name(&self) -> &str {
        "Telegram"
    }

    fn link(&self) -> &str {
        "https://telegram.org/"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        // Upstream Telegram does not implement OnRename.
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.send_for(EPISODE_GRABBED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_for(EPISODE_DOWNLOADED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_for(EPISODE_DOWNLOADED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.send_for(EPISODE_DELETED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_for(SERIES_ADDED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_for(SERIES_DELETED_TITLE, &m.message, Some(&m.series))
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_for(HEALTH_ISSUE_TITLE, &check.message, None)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_for(
            HEALTH_RESTORED_TITLE,
            &format!(
                "The following issue is now resolved: {}",
                previous_check.message
            ),
            None,
        )
        .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.send_for(APPLICATION_UPDATE_TITLE, &m.message, None)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_for(
            MANUAL_INTERACTION_REQUIRED_TITLE,
            &m.message,
            m.series.as_ref(),
        )
        .await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        let links = vec![MetadataLink {
            kind: None,
            label: "Sonarr.tv".into(),
            link: "https://sonarr.tv".into(),
        }];
        let title = self.title("Test Notification");
        self.send_notification(&title, "This is a test message from Sonarr", &links)
            .await
            .map_err(|e| {
                tracing::error!("Unable to send Telegram test message: {e}");
                e
            })
    }
}
