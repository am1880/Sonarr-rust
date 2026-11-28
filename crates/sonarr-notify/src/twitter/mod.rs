//! Twitter / X notification, ported from upstream
//! `NzbDrone.Core/Notifications/Twitter` (OAuth 1.0a user context, v1.1
//! `statuses/update` and `direct_messages/new`).
//!
//! The interactive sign-in is the provider's `RequestAction`:
//! `startOAuth` (request token, returns the authorize URL) and
//! `getOAuthToken` (exchanges the verifier for the access token pair).

pub mod oauth;

use std::collections::HashMap;

use async_trait::async_trait;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::common::simple::unable_to_send_test_message;
use crate::common::{error_message, null_default, send, Validation, ValidationFailure};
use crate::{
    ApplicationUpdateMessage, DownloadMessage, EpisodeDeleteMessage, GrabMessage, HealthCheck,
    ImportCompleteMessage, ManualInteractionRequiredMessage, Notification, NotificationEvent,
    NotifyError, SeriesAddMessage, SeriesDeleteMessage,
};
use oauth::{escape_data_string, OAuthRequest};

const API_BASE: &str = "https://api.twitter.com";

/// Settings of a Twitter connection (upstream `TwitterSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TwitterSettings {
    #[serde(deserialize_with = "null_default")]
    pub consumer_key: String,
    #[serde(deserialize_with = "null_default")]
    pub consumer_secret: String,
    #[serde(deserialize_with = "null_default")]
    pub access_token: String,
    #[serde(deserialize_with = "null_default")]
    pub access_token_secret: String,
    #[serde(deserialize_with = "null_default")]
    pub mention: String,
    pub direct_message: bool,
    #[serde(deserialize_with = "null_default")]
    pub authorize_notification: String,
}

impl Default for TwitterSettings {
    fn default() -> Self {
        Self {
            consumer_key: String::new(),
            consumer_secret: String::new(),
            access_token: String::new(),
            access_token_secret: String::new(),
            mention: String::new(),
            direct_message: true,
            authorize_notification: "startOAuth".to_string(),
        }
    }
}

impl std::fmt::Debug for TwitterSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TwitterSettings")
            .field("consumer_key", &"<redacted>")
            .field("consumer_secret", &"<redacted>")
            .field("access_token", &"<redacted>")
            .field("access_token_secret", &"<redacted>")
            .field("mention", &self.mention)
            .field("direct_message", &self.direct_message)
            .finish_non_exhaustive()
    }
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

impl TwitterSettings {
    /// Upstream `TwitterSettingsValidator` (errors first, then the
    /// direct-message warning, as `NzbDroneValidationResult.Failures`).
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut errors = self.validation(&[]);
        let warnings = self.warnings();
        if errors.is_empty() && warnings.is_empty() {
            return Ok(());
        }
        errors.extend(warnings);
        Err(NotifyError::Validation(errors))
    }

    /// The error rules, limited to `only` properties when not empty
    /// (upstream `Validate().Filter(...)`).
    fn validation(&self, only: &[&str]) -> Vec<ValidationFailure> {
        let mut v = Validation::default();
        v.not_empty(&self.consumer_key, "ConsumerKey");
        v.not_empty(&self.consumer_secret, "ConsumerSecret");
        v.not_empty(&self.access_token, "AccessToken");
        v.not_empty(&self.access_token_secret, "AccessTokenSecret");
        if self.direct_message {
            v.not_empty(&self.mention, "Mention");
        }
        if blank(&self.access_token) || blank(&self.access_token_secret) {
            v.check(
                blank(&self.authorize_notification),
                "AuthorizeNotification",
                "Authenticate app.",
            );
        }
        let failures = match v.finish() {
            Ok(()) => Vec::new(),
            Err(e) => e.into_validation_failures(),
        };
        failures
            .into_iter()
            .filter(|f| only.is_empty() || only.contains(&f.property_name.as_str()))
            .collect()
    }

    fn warnings(&self) -> Vec<ValidationFailure> {
        let mut v = Validation::default();
        v.warn(
            self.direct_message,
            "DirectMessage",
            "Using Direct Messaging is recommended, or use a private account.",
        );
        match v.finish() {
            Ok(()) => Vec::new(),
            Err(e) => e.into_validation_failures(),
        }
    }
}

/// Twitter notification.
#[derive(Debug, Clone)]
pub struct Twitter {
    settings: TwitterSettings,
    client: reqwest::Client,
    api_base: String,
}

impl Twitter {
    pub fn new(settings: TwitterSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: TwitterSettings, client: reqwest::Client) -> Self {
        Self {
            settings,
            client,
            api_base: API_BASE.to_string(),
        }
    }

    /// Overrides `https://api.twitter.com` (tests). The authorize URL
    /// handed to the browser keeps the real host.
    pub fn with_api_base(mut self, url: impl Into<String>) -> Self {
        self.api_base = url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn settings(&self) -> &TwitterSettings {
        &self.settings
    }

    /// Sends a signed request (upstream `TwitterProxy.GetRequest` +
    /// `ExecuteRequest`). `params` are the already RFC 3986 encoded body
    /// parameters, also part of the signature.
    async fn execute(
        &self,
        mut request: OAuthRequest,
        path: &str,
        params: &[(String, String)],
    ) -> Result<String, NotifyError> {
        request.request_url = format!("{}{path}", self.api_base);
        let auth = request
            .authorization_header(params)
            .map_err(|e| NotifyError::InvalidConfig(e.0))?;
        let builder = if request.method == "POST" {
            let body = params
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");
            self.client
                .post(&request.request_url)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(body)
        } else {
            self.client.get(&request.request_url)
        };
        send(builder.header(AUTHORIZATION, auth)).await
    }

    /// Upstream `TwitterProxy.GetOAuthRedirect`.
    pub async fn oauth_redirect(&self, callback_url: &str) -> Result<String, NotifyError> {
        let s = &self.settings;
        let request =
            OAuthRequest::for_request_token(&s.consumer_key, &s.consumer_secret, callback_url);
        let body = self.execute(request, "/oauth/request_token", &[]).await?;
        let token = parse_query(&body).remove("oauth_token").unwrap_or_default();
        Ok(format!(
            "https://api.twitter.com/oauth/authorize?oauth_token={token}"
        ))
    }

    /// Upstream `TwitterService.GetOAuthToken`: `(access token, secret)`.
    pub async fn oauth_token(
        &self,
        oauth_token: &str,
        oauth_verifier: &str,
    ) -> Result<(String, String), NotifyError> {
        let s = &self.settings;
        let request = OAuthRequest::for_access_token(
            &s.consumer_key,
            &s.consumer_secret,
            oauth_token,
            "",
            oauth_verifier,
        );
        let body = self.execute(request, "/oauth/access_token", &[]).await?;
        let mut q = parse_query(&body);
        Ok((
            q.remove("oauth_token").unwrap_or_default(),
            q.remove("oauth_token_secret").unwrap_or_default(),
        ))
    }

    fn protected(&self) -> OAuthRequest {
        let s = &self.settings;
        OAuthRequest::for_protected_resource(
            "POST",
            &s.consumer_key,
            &s.consumer_secret,
            &s.access_token,
            &s.access_token_secret,
        )
    }

    /// Upstream `TwitterService.SendNotification`.
    pub async fn send_notification(&self, message: &str) -> Result<(), NotifyError> {
        let s = &self.settings;
        if s.direct_message {
            let params = vec![
                ("text".to_string(), escape_data_string(message)),
                ("screenname".to_string(), escape_data_string(&s.mention)),
            ];
            self.execute(self.protected(), "/1.1/direct_messages/new.json", &params)
                .await?;
        } else {
            let mut message = message.to_string();
            if !blank(&s.mention) {
                message.push_str(&format!(" @{}", s.mention));
            }
            let params = vec![("status".to_string(), escape_data_string(&message))];
            self.execute(self.protected(), "/1.1/statuses/update.json", &params)
                .await?;
        }
        Ok(())
    }
}

/// .NET `HttpUtility.ParseQueryString` (first value per key).
fn parse_query(body: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(body.trim().as_bytes()) {
        out.entry(k.into_owned()).or_insert_with(|| v.into_owned());
    }
    out
}

fn query_value<'a>(query: &'a HashMap<String, String>, key: &str) -> &'a str {
    query.get(key).map(String::as_str).unwrap_or_default()
}

#[async_trait]
impl Notification for Twitter {
    fn name(&self) -> &str {
        "Twitter"
    }

    fn link(&self) -> &str {
        "https://twitter.com/"
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        !matches!(event, NotificationEvent::Rename)
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
    }

    async fn on_grab(&self, m: &GrabMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Grabbed: {}", m.message))
            .await
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Imported: {}", m.message))
            .await
    }

    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Imported: {}", m.message))
            .await
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Episode Deleted: {}", m.message))
            .await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Series Added: {}", m.message))
            .await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Series Deleted: {}", m.message))
            .await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(&format!("Health Issue: {}", check.message))
            .await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.send_notification(&format!(
            "Health Issue Resolved: {}",
            previous_check.message
        ))
        .await
    }

    async fn on_application_update(&self, m: &ApplicationUpdateMessage) -> Result<(), NotifyError> {
        self.send_notification(&format!("Application Updated: {}", m.message))
            .await
    }

    async fn on_manual_interaction_required(
        &self,
        m: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.send_notification(&format!("Manual Interaction Required: {}", m.message))
            .await
    }

    /// Upstream `Twitter.RequestAction`.
    async fn request_action(
        &self,
        action: &str,
        query: &HashMap<String, String>,
    ) -> Result<Option<Value>, NotifyError> {
        let key_failures = || {
            let failures = self.settings.validation(&["ConsumerKey", "ConsumerSecret"]);
            if failures.is_empty() {
                Ok(())
            } else {
                Err(NotifyError::Validation(failures))
            }
        };
        // API paths reach us lower-cased (upstream's routing keeps the case
        // and compares ordinally; the UI sends `startOAuth`).
        match action.to_ascii_lowercase().as_str() {
            "startoauth" => {
                key_failures()?;
                let callback = query_value(query, "callbackUrl");
                if blank(callback) {
                    return Err(NotifyError::InvalidConfig(
                        "QueryParam callbackUrl invalid.".into(),
                    ));
                }
                let url = self.oauth_redirect(callback).await?;
                Ok(Some(json!({ "oauthUrl": url })))
            }
            "getoauthtoken" => {
                key_failures()?;
                let token = query_value(query, "oauth_token");
                if blank(token) {
                    return Err(NotifyError::InvalidConfig(
                        "QueryParam oauth_token invalid.".into(),
                    ));
                }
                let verifier = query_value(query, "oauth_verifier");
                if blank(verifier) {
                    return Err(NotifyError::InvalidConfig(
                        "QueryParam oauth_verifier invalid.".into(),
                    ));
                }
                let (access_token, access_token_secret) = self.oauth_token(token, verifier).await?;
                Ok(Some(json!({
                    "accessToken": access_token,
                    "accessTokenSecret": access_token_secret,
                })))
            }
            _ => Ok(None),
        }
    }

    /// Upstream `TwitterService.Test`.
    async fn test(&self) -> Result<(), NotifyError> {
        let body = format!(
            "Sonarr: Test Message @ {}",
            crate::common::dotnet::invariant_now()
        );
        self.send_notification(&body).await.map_err(|e| {
            tracing::error!("Unable to send test message");
            NotifyError::Validation(vec![ValidationFailure::new(
                "Host",
                unable_to_send_test_message(&error_message(&e, "POST")),
            )])
        })
    }
}
