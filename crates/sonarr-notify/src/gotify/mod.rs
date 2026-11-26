//! Gotify notification, ported from upstream
//! `NzbDrone.Core/Notifications/Gotify`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::plex::util::{
    error_message, health_restored_message, is_blank, is_valid_url, null_default, send, status_of,
    titles, Validation,
};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImageType, ImportCompleteMessage, ManualInteractionRequiredMessage, Notification,
    NotificationEvent, NotifyError, SeriesAddMessage, SeriesDeleteMessage, SeriesInfo,
};

const SONARR_IMAGE_URL: &str =
    "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/128.png";

/// Gotify priority (upstream `GotifyPriority`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GotifyPriority {
    Min = 0,
    Low = 2,
    Normal = 5,
    High = 8,
}

/// Metadata link kinds (upstream `MetadataLinkType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataLinkType {
    Imdb = 0,
    Tvdb = 1,
    Tvmaze = 2,
    Trakt = 3,
}

impl MetadataLinkType {
    pub fn from_i32(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Imdb,
            1 => Self::Tvdb,
            2 => Self::Tvmaze,
            3 => Self::Trakt,
            _ => return None,
        })
    }
}

/// Settings of a Gotify connection (upstream `GotifySettings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GotifySettings {
    #[serde(deserialize_with = "null_default")]
    pub server: String,
    #[serde(deserialize_with = "null_default")]
    pub app_token: String,
    /// A [`GotifyPriority`] value.
    pub priority: i32,
    pub include_series_poster: bool,
    /// [`MetadataLinkType`] values.
    #[serde(deserialize_with = "null_default")]
    pub metadata_links: Vec<i32>,
    pub preferred_metadata_link: i32,
}

impl Default for GotifySettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            app_token: String::new(),
            priority: GotifyPriority::Normal as i32,
            include_series_poster: false,
            metadata_links: Vec::new(),
            preferred_metadata_link: MetadataLinkType::Tvdb as i32,
        }
    }
}

impl GotifySettings {
    /// Upstream `GotifySettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(
            is_valid_url(&self.server),
            "Server",
            &format!("Invalid Url: '{}'", self.server),
        );
        v.check(!is_blank(&self.app_token), "AppToken", "must not be empty");
        for link in &self.metadata_links {
            v.check(
                MetadataLinkType::from_i32(*link).is_some(),
                "MetadataLinks",
                &format!("MetadataLink is not valid: {link}"),
            );
        }
        if !self.metadata_links.is_empty() {
            v.check(
                self.metadata_links.contains(&self.preferred_metadata_link),
                "PreferredMetadataLink",
                "Must be a selected link",
            );
        }
        v.finish()
    }
}

/// The Gotify message payload (upstream `GotifyMessage`), serialised as
/// upstream does (camelCase, nulls omitted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GotifyMessage {
    pub title: String,
    pub message: String,
    pub priority: i32,
    pub extras: GotifyExtras,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct GotifyExtras {
    #[serde(rename = "client::display", skip_serializing_if = "Option::is_none")]
    pub client_display: Option<GotifyClientDisplay>,
    #[serde(
        rename = "client::notification",
        skip_serializing_if = "Option::is_none"
    )]
    pub client_notification: Option<GotifyClientNotification>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GotifyClientDisplay {
    pub content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GotifyClientNotification {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub big_image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click: Option<GotifyClientNotificationClick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GotifyClientNotificationClick {
    pub url: String,
}

impl GotifyMessage {
    fn new(title: &str, priority: i32) -> Self {
        Self {
            title: title.to_string(),
            message: String::new(),
            priority,
            extras: GotifyExtras::default(),
        }
    }

    fn set_content_type(&mut self, is_markdown: bool) {
        let content_type = if is_markdown {
            "text/markdown"
        } else {
            "text/plain"
        };
        self.extras.client_display = Some(GotifyClientDisplay {
            content_type: content_type.into(),
        });
    }

    fn set_image(&mut self, url: &str) {
        self.extras
            .client_notification
            .get_or_insert_with(Default::default)
            .big_image_url = Some(url.to_string());
    }

    fn set_click_url(&mut self, url: &str) {
        self.extras
            .client_notification
            .get_or_insert_with(Default::default)
            .click = Some(GotifyClientNotificationClick {
            url: url.to_string(),
        });
    }
}

/// `StringBuilder.AppendLine`.
fn append_line(sb: &mut String, line: &str) {
    sb.push_str(line);
    sb.push('\n');
}

/// Gotify notification.
#[derive(Debug, Clone)]
pub struct Gotify {
    settings: GotifySettings,
    client: reqwest::Client,
}

impl Gotify {
    pub fn new(settings: GotifySettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: GotifySettings, client: reqwest::Client) -> Self {
        Self { settings, client }
    }

    pub fn settings(&self) -> &GotifySettings {
        &self.settings
    }

    /// Builds the payload for an event (upstream `SendNotification`).
    pub fn build_message(
        &self,
        title: &str,
        message: &str,
        series: Option<&SeriesInfo>,
    ) -> GotifyMessage {
        let s = &self.settings;
        let mut is_markdown = false;
        let mut sb = String::new();
        append_line(&mut sb, message);

        let mut payload = GotifyMessage::new(title, s.priority);

        if let Some(series) = series {
            if s.include_series_poster {
                let poster = series
                    .images
                    .iter()
                    .find(|i| i.cover_type == ImageType::Poster)
                    .and_then(|i| i.remote_url.as_deref());
                if let Some(poster) = poster {
                    is_markdown = true;
                    append_line(&mut sb, &format!("\r![]({poster})"));
                    payload.set_image(poster);
                }
            }

            if !s.metadata_links.is_empty() {
                is_markdown = true;
                append_line(&mut sb, "");

                for link in &s.metadata_links {
                    let (text, url) = metadata_link(*link, series);
                    append_line(&mut sb, &format!("[{text}]({url})"));
                    if *link == s.preferred_metadata_link {
                        payload.set_click_url(&url);
                    }
                }
            }
        }

        payload.message = sb;
        payload.set_content_type(is_markdown);
        payload
    }

    /// The payload sent by [`Notification::test`].
    pub fn build_test_message(&self) -> GotifyMessage {
        let s = &self.settings;
        let mut is_markdown = false;
        let mut sb = String::new();
        append_line(&mut sb, "This is a test message from Sonarr");

        let mut payload = GotifyMessage::new("Test Notification", s.priority);

        if s.include_series_poster {
            is_markdown = true;
            append_line(&mut sb, &format!("\r![]({SONARR_IMAGE_URL})"));
            payload.set_image(SONARR_IMAGE_URL);
        }

        if !s.metadata_links.is_empty() {
            is_markdown = true;
            append_line(&mut sb, "");
            append_line(&mut sb, "[Sonarr.tv](https://sonarr.tv)");
            payload.set_click_url("https://sonarr.tv");
        }

        payload.message = sb;
        payload.set_content_type(is_markdown);
        payload
    }

    /// Upstream `GotifyProxy.SendNotification`.
    pub async fn send_message(&self, payload: &GotifyMessage) -> Result<(), NotifyError> {
        let url = format!("{}/message", self.settings.server.trim_end_matches('/'));
        let url = url::Url::parse(&url)
            .map_err(|e| NotifyError::InvalidConfig(format!("Server: Invalid Url: {e}")))?;
        let request = self
            .client
            .post(url)
            .query(&[("token", &self.settings.app_token)])
            .json(payload);
        match send(request).await {
            Ok(_) => Ok(()),
            Err(e) => match status_of(&e) {
                Some(401) => Err(NotifyError::Auth(
                    "Unauthorized - AuthToken is invalid".into(),
                )),
                Some(status) => Err(NotifyError::HttpStatus {
                    status,
                    message: format!("Unable to connect to Gotify. Status Code: {status}"),
                }),
                None => Err(e),
            },
        }
    }

    async fn send_notification(
        &self,
        title: &str,
        message: &str,
        series: Option<&SeriesInfo>,
    ) -> Result<(), NotifyError> {
        let payload = self.build_message(title, message, series);
        self.send_message(&payload).await
    }
}

/// Link text and URL for a metadata link type (unknown types and missing
/// ids give empty strings, as upstream).
fn metadata_link(link: i32, series: &SeriesInfo) -> (String, String) {
    match MetadataLinkType::from_i32(link) {
        Some(MetadataLinkType::Imdb) => match series.imdb_id.as_deref() {
            Some(imdb) if !is_blank(imdb) => {
                ("IMDb".into(), format!("https://www.imdb.com/title/{imdb}"))
            }
            _ => (String::new(), String::new()),
        },
        Some(MetadataLinkType::Tvdb) if series.tvdb_id > 0 => (
            "TVDb".into(),
            format!("http://www.thetvdb.com/?tab=series&id={}", series.tvdb_id),
        ),
        Some(MetadataLinkType::Trakt) if series.tvdb_id > 0 => (
            "Trakt".into(),
            format!(
                "http://trakt.tv/search/tvdb/{}?id_type=show",
                series.tvdb_id
            ),
        ),
        Some(MetadataLinkType::Tvmaze) if series.tv_maze_id > 0 => (
            "TVMaze".into(),
            format!("http://www.tvmaze.com/shows/{}/_", series.tv_maze_id),
        ),
        _ => (String::new(), String::new()),
    }
}

#[async_trait]
impl Notification for Gotify {
    fn name(&self) -> &str {
        "Gotify"
    }

    fn link(&self) -> &str {
        "https://gotify.net/"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::EPISODE_GRABBED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::EPISODE_DOWNLOADED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::IMPORT_COMPLETE,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(
            titles::EPISODE_DELETED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::SERIES_ADDED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(
            titles::SERIES_DELETED,
            &message.message,
            Some(&message.series),
        )
        .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(titles::HEALTH_ISSUE, &check.message, None)
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(
            titles::HEALTH_RESTORED,
            &health_restored_message(&previous_check.message),
            None,
        )
        .await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(titles::APPLICATION_UPDATE, &message.message, None)
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(
            titles::MANUAL_INTERACTION_REQUIRED,
            &message.message,
            message.series.as_ref(),
        )
        .await
    }

    /// Upstream `Gotify.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        self.settings.validate()?;
        let payload = self.build_test_message();
        self.send_message(&payload).await.map_err(|e| {
            let message = error_message(&e, "POST");
            tracing::error!("Unable to send test message: {}", message);
            NotifyError::Other(format!("Unable to send test message: {message}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageInfo;

    #[test]
    fn plain_message() {
        let g = Gotify::with_client(GotifySettings::default(), reqwest::Client::new());
        let m = g.build_message("T", "hello", None);
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            serde_json::json!({
                "title": "T", "message": "hello\n", "priority": 5,
                "extras": {"client::display": {"contentType": "text/plain"}}
            })
        );
    }

    #[test]
    fn markdown_with_poster_and_links() {
        let g = Gotify::with_client(
            GotifySettings {
                include_series_poster: true,
                metadata_links: vec![0, 1],
                preferred_metadata_link: 1,
                ..Default::default()
            },
            reqwest::Client::new(),
        );
        let series = SeriesInfo {
            tvdb_id: 42,
            imdb_id: Some("tt1".into()),
            images: vec![ImageInfo {
                cover_type: ImageType::Poster,
                url: None,
                remote_url: Some("https://img/p.jpg".into()),
            }],
            ..Default::default()
        };
        let m = g.build_message("T", "hello", Some(&series));
        assert_eq!(
            m.message,
            "hello\n\r![](https://img/p.jpg)\n\n[IMDb](https://www.imdb.com/title/tt1)\n[TVDb](http://www.thetvdb.com/?tab=series&id=42)\n"
        );
        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(
            json["extras"],
            serde_json::json!({
                "client::display": {"contentType": "text/markdown"},
                "client::notification": {
                    "bigImageUrl": "https://img/p.jpg",
                    "click": {"url": "http://www.thetvdb.com/?tab=series&id=42"}
                }
            })
        );
    }

    #[test]
    fn validation() {
        let mut s = GotifySettings {
            server: "https://gotify.example".into(),
            app_token: "t".into(),
            ..Default::default()
        };
        assert!(s.validate().is_ok());
        s.metadata_links = vec![0];
        assert!(s.validate().is_err());
        s.metadata_links = vec![1, 9];
        assert!(s.validate().is_err());
    }
}
