//! Provider registry: building a notification from its stored
//! `Notifications` row (upstream `NotificationFactory`), and the static
//! schema data the API serves for `/api/v3/notification/schema` (upstream
//! `SchemaBuilder` over `[FieldDefinition]` attributes).
//!
//! Field labels, help texts and option names are upstream's English
//! localisation (`Localization/Core/en.json`), resolved the way
//! `SchemaBuilder` resolves them (including `[FieldToken]` substitutions).
//! The per-provider tables in `schema_data.rs` are generated from the
//! upstream sources.
//!
//! Everything here is plain data: the API crate maps it to its own
//! resource types.

mod schema_data;

use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::webhook::WebhookPayloadBuilder;
use crate::*;

/// Upstream `FieldType` (`Annotations/FieldDefinitionAttribute.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    Textbox,
    Number,
    Password,
    Checkbox,
    Select,
    Path,
    FilePath,
    Tag,
    Action,
    Url,
    Captcha,
    OAuth,
    Device,
    TagSelect,
    RootFolder,
    QualityProfile,
    SeriesTag,
    KeyValueList,
}

impl FieldType {
    /// The wire name (`Type.ToString().FirstCharToLower()`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Textbox => "textbox",
            Self::Number => "number",
            Self::Password => "password",
            Self::Checkbox => "checkbox",
            Self::Select => "select",
            Self::Path => "path",
            Self::FilePath => "filePath",
            Self::Tag => "tag",
            Self::Action => "action",
            Self::Url => "url",
            Self::Captcha => "captcha",
            Self::OAuth => "oAuth",
            Self::Device => "device",
            Self::TagSelect => "tagSelect",
            Self::RootFolder => "rootFolder",
            Self::QualityProfile => "qualityProfile",
            Self::SeriesTag => "seriesTag",
            Self::KeyValueList => "keyValueList",
        }
    }
}

/// Upstream `PrivacyLevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PrivacyLevel {
    #[default]
    Normal,
    Password,
    ApiKey,
    UserName,
}

impl PrivacyLevel {
    /// The wire name (camelCase).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Password => "password",
            Self::ApiKey => "apiKey",
            Self::UserName => "userName",
        }
    }

    /// Whether the API masks the value (`ApiKey` / `Password`; upstream
    /// sends `********`).
    pub fn is_secret(self) -> bool {
        matches!(self, Self::Password | Self::ApiKey)
    }
}

/// A select option (upstream `SelectOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    pub value: i32,
    pub name: String,
    pub order: i32,
    pub hint: Option<String>,
}

/// One settings field as upstream's `SchemaBuilder` describes it
/// (upstream `Field`).
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSchema {
    pub order: i32,
    /// camelCase settings property name.
    pub name: String,
    pub label: Option<String>,
    pub unit: Option<String>,
    pub help_text: Option<String>,
    pub help_text_warning: Option<String>,
    pub help_link: Option<String>,
    /// The value from the default settings.
    pub value: serde_json::Value,
    pub field_type: FieldType,
    pub advanced: bool,
    pub select_options: Vec<SelectOption>,
    pub select_options_provider_action: Option<String>,
    pub section: Option<String>,
    /// `"hidden"` / `"hiddenIfNotSet"`, `None` when visible.
    pub hidden: Option<String>,
    pub privacy: PrivacyLevel,
    pub placeholder: Option<String>,
    pub is_float: bool,
}

/// A provider message shown with the connection (upstream
/// `ProviderMessage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMessage {
    pub message: &'static str,
    /// `"info"`, `"warning"` or `"error"`.
    pub message_type: &'static str,
}

/// Static description of an implementation, for the schema endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplementationInfo {
    /// Stored `Notifications.Implementation` value (upstream class name).
    pub implementation: &'static str,
    /// Display name (upstream `Name`, `implementationName` on the wire).
    pub name: &'static str,
    /// Settings class name (`ConfigContract`).
    pub config_contract: &'static str,
    /// Upstream `Link`.
    pub link: Option<&'static str>,
    /// `https://wiki.servarr.com/sonarr/supported#<implementation>`.
    pub info_link: String,
    pub message: Option<ProviderMessage>,
    pub supports_on_grab: bool,
    pub supports_on_download: bool,
    pub supports_on_upgrade: bool,
    pub supports_on_import_complete: bool,
    pub supports_on_rename: bool,
    pub supports_on_series_add: bool,
    pub supports_on_series_delete: bool,
    pub supports_on_episode_file_delete: bool,
    pub supports_on_episode_file_delete_for_upgrade: bool,
    pub supports_on_health_issue: bool,
    pub supports_on_health_restored: bool,
    pub supports_on_application_update: bool,
    pub supports_on_manual_interaction_required: bool,
}

impl ImplementationInfo {
    /// Whether the implementation handles `event`.
    pub fn supports(&self, event: NotificationEvent) -> bool {
        use NotificationEvent as E;
        match event {
            E::Grab => self.supports_on_grab,
            E::Download => self.supports_on_download,
            E::Upgrade => self.supports_on_upgrade,
            E::ImportComplete => self.supports_on_import_complete,
            E::Rename => self.supports_on_rename,
            E::SeriesAdd => self.supports_on_series_add,
            E::SeriesDelete => self.supports_on_series_delete,
            E::EpisodeFileDelete => self.supports_on_episode_file_delete,
            E::EpisodeFileDeleteForUpgrade => self.supports_on_episode_file_delete_for_upgrade,
            E::HealthIssue => self.supports_on_health_issue,
            E::HealthRestored => self.supports_on_health_restored,
            E::ApplicationUpdate => self.supports_on_application_update,
            E::ManualInteractionRequired => self.supports_on_manual_interaction_required,
        }
    }
}

/// A stored connection (upstream `NotificationDefinition` /
/// `ProviderDefinition`, the `Notifications` table without `Settings`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotificationDefinition {
    pub id: i32,
    pub name: String,
    /// `Implementation` column, e.g. `"Discord"`.
    pub implementation: String,
    /// `ConfigContract` column, e.g. `"DiscordSettings"`.
    pub config_contract: String,
    pub tags: HashSet<i32>,
    pub on_grab: bool,
    pub on_download: bool,
    pub on_upgrade: bool,
    pub on_import_complete: bool,
    pub on_rename: bool,
    pub on_series_add: bool,
    pub on_series_delete: bool,
    pub on_episode_file_delete: bool,
    pub on_episode_file_delete_for_upgrade: bool,
    pub on_health_issue: bool,
    pub include_health_warnings: bool,
    pub on_health_restored: bool,
    pub on_application_update: bool,
    pub on_manual_interaction_required: bool,
}

impl NotificationDefinition {
    /// Upstream `Enable`: any event switched on.
    pub fn enable(&self) -> bool {
        self.on_grab
            || self.on_download
            || self.on_import_complete
            || self.on_rename
            || self.on_series_add
            || self.on_series_delete
            || self.on_episode_file_delete
            || self.on_health_issue
            || self.on_health_restored
            || self.on_application_update
            || self.on_manual_interaction_required
    }

    /// Whether the connection is switched on for `event` (the stored
    /// `On*` flag; upgrades need `OnDownload` and `OnUpgrade`, deletes for
    /// upgrade need `OnEpisodeFileDelete` and `OnEpisodeFileDeleteForUpgrade`,
    /// as upstream's `NotificationFactory.*Enabled`). Tag and
    /// health-warning filtering stay with the caller.
    pub fn is_enabled_for(&self, event: NotificationEvent) -> bool {
        use NotificationEvent as E;
        match event {
            E::Grab => self.on_grab,
            E::Download => self.on_download,
            E::Upgrade => self.on_download && self.on_upgrade,
            E::ImportComplete => self.on_import_complete,
            E::Rename => self.on_rename,
            E::SeriesAdd => self.on_series_add,
            E::SeriesDelete => self.on_series_delete,
            E::EpisodeFileDelete => self.on_episode_file_delete,
            E::EpisodeFileDeleteForUpgrade => {
                self.on_episode_file_delete && self.on_episode_file_delete_for_upgrade
            }
            E::HealthIssue => self.on_health_issue,
            E::HealthRestored => self.on_health_restored,
            E::ApplicationUpdate => self.on_application_update,
            E::ManualInteractionRequired => self.on_manual_interaction_required,
        }
    }
}

/// Host values providers need (upstream `IConfigFileProvider` /
/// `IConfigService`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppContext {
    /// `InstanceName` from `config.xml` (default `"Sonarr"`).
    pub instance_name: String,
    /// `ApplicationUrl` general setting (empty when unset).
    pub application_url: String,
    /// `PlexClientIdentifier` config value (`X-Plex-Client-Identifier`).
    pub plex_client_identifier: String,
}

impl Default for AppContext {
    fn default() -> Self {
        Self {
            instance_name: "Sonarr".to_string(),
            application_url: String::new(),
            plex_client_identifier: String::new(),
        }
    }
}

// Generated tables (see `schema_data.rs`).

pub(crate) struct OptionDef {
    value: i32,
    name: &'static str,
    order: i32,
    hint: Option<&'static str>,
}

pub(crate) struct FieldDef {
    order: i32,
    name: &'static str,
    label: Option<&'static str>,
    unit: Option<&'static str>,
    help_text: Option<&'static str>,
    help_text_warning: Option<&'static str>,
    help_link: Option<&'static str>,
    field_type: FieldType,
    advanced: bool,
    privacy: PrivacyLevel,
    section: Option<&'static str>,
    placeholder: Option<&'static str>,
    hidden: Option<&'static str>,
    is_float: bool,
    select_options: &'static [OptionDef],
    select_options_provider_action: Option<&'static str>,
}

pub(crate) struct ImplementationDef {
    implementation: &'static str,
    name: &'static str,
    config_contract: &'static str,
    link: Option<&'static str>,
    message: Option<(&'static str, &'static str)>,
    /// Events the upstream class overrides (`HasConcreteImplementation`).
    events: &'static [NotificationEvent],
    fields: &'static [FieldDef],
}

/// The implementations this crate can build (alphabetical by
/// implementation name).
const DEFS: &[&ImplementationDef] = &[
    &schema_data::APPRISE,
    &schema_data::CUSTOM_SCRIPT,
    &schema_data::DISCORD,
    &schema_data::EMAIL,
    &schema_data::GOTIFY,
    &schema_data::JOIN,
    &schema_data::MAIL_GUN,
    &schema_data::MEDIA_BROWSER,
    &schema_data::NOTIFIARR,
    &schema_data::NTFY,
    &schema_data::PLEX_SERVER,
    &schema_data::PROWL,
    &schema_data::PUSH_BULLET,
    &schema_data::PUSHCUT,
    &schema_data::PUSHOVER,
    &schema_data::SEND_GRID,
    &schema_data::SIGNAL,
    &schema_data::SIMPLEPUSH,
    &schema_data::SLACK,
    &schema_data::SYNOLOGY_INDEXER,
    &schema_data::TELEGRAM,
    &schema_data::TRAKT,
    &schema_data::TWITTER,
    &schema_data::WEBHOOK,
    &schema_data::XBMC,
];

fn find_def(implementation: &str) -> Option<&'static ImplementationDef> {
    DEFS.iter()
        .copied()
        .find(|d| d.implementation.eq_ignore_ascii_case(implementation))
}

fn info(def: &ImplementationDef) -> ImplementationInfo {
    let has = |e: NotificationEvent| def.events.contains(&e);
    use NotificationEvent as E;
    ImplementationInfo {
        implementation: def.implementation,
        name: def.name,
        config_contract: def.config_contract,
        link: def.link,
        info_link: format!(
            "https://wiki.servarr.com/sonarr/supported#{}",
            def.implementation.to_lowercase()
        ),
        message: def.message.map(|(message, message_type)| ProviderMessage {
            message,
            message_type,
        }),
        supports_on_grab: has(E::Grab),
        supports_on_download: has(E::Download),
        supports_on_upgrade: has(E::Download),
        supports_on_import_complete: has(E::ImportComplete),
        supports_on_rename: has(E::Rename),
        supports_on_series_add: has(E::SeriesAdd),
        supports_on_series_delete: has(E::SeriesDelete),
        supports_on_episode_file_delete: has(E::EpisodeFileDelete),
        supports_on_episode_file_delete_for_upgrade: has(E::EpisodeFileDelete),
        supports_on_health_issue: has(E::HealthIssue),
        supports_on_health_restored: has(E::HealthRestored),
        supports_on_application_update: has(E::ApplicationUpdate),
        supports_on_manual_interaction_required: has(E::ManualInteractionRequired),
    }
}

static IMPLEMENTATIONS: LazyLock<Vec<ImplementationInfo>> =
    LazyLock::new(|| DEFS.iter().map(|d| info(d)).collect());

/// Every implementation [`create_notification`] can build.
pub fn implementations() -> &'static [ImplementationInfo] {
    IMPLEMENTATIONS.as_slice()
}

/// The implementation stored as `implementation` (case-insensitive).
pub fn implementation(implementation: &str) -> Option<&'static ImplementationInfo> {
    implementations()
        .iter()
        .find(|i| i.implementation.eq_ignore_ascii_case(implementation))
}

fn to_json<T: Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
}

/// Default settings JSON of `implementation` (upstream `new TSettings()`
/// serialised camelCase), or `None` for an unknown implementation.
pub fn default_settings(implementation: &str) -> Option<serde_json::Value> {
    let def = find_def(implementation)?;
    Some(match def.implementation {
        "Apprise" => to_json(&apprise::AppriseSettings::default()),
        "CustomScript" => to_json(&custom_script::CustomScriptSettings::default()),
        "Discord" => to_json(&discord::DiscordSettings::default()),
        "Email" => to_json(&email::EmailSettings::default()),
        "Gotify" => to_json(&gotify::GotifySettings::default()),
        "Join" => to_json(&join::JoinSettings::default()),
        "MailGun" => to_json(&mailgun::MailgunSettings::default()),
        "MediaBrowser" => to_json(&emby::MediaBrowserSettings::default()),
        "Notifiarr" => to_json(&notifiarr::NotifiarrSettings::default()),
        "Ntfy" => to_json(&ntfy::NtfySettings::default()),
        "PlexServer" => to_json(&plex::PlexServerSettings::default()),
        "Prowl" => to_json(&prowl::ProwlSettings::default()),
        "PushBullet" => to_json(&pushbullet::PushBulletSettings::default()),
        "Pushcut" => to_json(&pushcut::PushcutSettings::default()),
        "Pushover" => to_json(&pushover::PushoverSettings::default()),
        "SendGrid" => to_json(&sendgrid::SendGridSettings::default()),
        "Signal" => to_json(&signal::SignalSettings::default()),
        "Simplepush" => to_json(&simplepush::SimplepushSettings::default()),
        "Slack" => to_json(&slack::SlackSettings::default()),
        "SynologyIndexer" => to_json(&synology::SynologyIndexerSettings::default()),
        "Telegram" => to_json(&telegram::TelegramSettings::default()),
        "Trakt" => to_json(&trakt::TraktSettings::default()),
        "Twitter" => to_json(&twitter::TwitterSettings::default()),
        "Webhook" => to_json(&webhook::WebhookSettings::default()),
        "Xbmc" => to_json(&kodi::XbmcSettings::default()),
        _ => return None,
    })
}

/// The settings fields of `implementation` as upstream's `SchemaBuilder`
/// produces them (ordered by `order`, values from the default settings).
/// Empty for an unknown implementation.
pub fn settings_schema(implementation: &str) -> Vec<FieldSchema> {
    let Some(def) = find_def(implementation) else {
        return Vec::new();
    };
    let defaults = default_settings(implementation).unwrap_or(serde_json::Value::Null);
    let mut fields: Vec<FieldSchema> = def
        .fields
        .iter()
        .map(|f| FieldSchema {
            order: f.order,
            name: f.name.to_string(),
            label: f.label.map(str::to_string),
            unit: f.unit.map(str::to_string),
            help_text: f.help_text.map(str::to_string),
            help_text_warning: f.help_text_warning.map(str::to_string),
            help_link: f.help_link.map(str::to_string),
            value: defaults
                .get(f.name)
                .cloned()
                .unwrap_or(serde_json::Value::Null),
            field_type: f.field_type,
            advanced: f.advanced,
            select_options: f
                .select_options
                .iter()
                .map(|o| SelectOption {
                    value: o.value,
                    name: o.name.to_string(),
                    order: o.order,
                    hint: o.hint.map(str::to_string),
                })
                .collect(),
            select_options_provider_action: f.select_options_provider_action.map(str::to_string),
            section: f.section.map(str::to_string),
            hidden: f.hidden.map(str::to_string),
            privacy: f.privacy,
            placeholder: f.placeholder.map(str::to_string),
            is_float: f.is_float,
        })
        .collect();
    fields.sort_by_key(|f| f.order);
    fields
}

fn settings<T: DeserializeOwned + Default>(json: &serde_json::Value) -> Result<T, NotifyError> {
    if json.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(json.clone()).map_err(|e| NotifyError::Settings(e.to_string()))
}

/// Builds the notification stored as `implementation` with
/// `settings_json` (the `Notifications.Settings` column). The returned
/// notification also exposes `definition` through
/// [`Notification::definition`].
pub fn create_notification(
    implementation: &str,
    definition: NotificationDefinition,
    settings_json: &serde_json::Value,
    client: reqwest::Client,
    ctx: AppContext,
) -> Result<Box<dyn Notification>, NotifyError> {
    let def = find_def(implementation)
        .ok_or_else(|| NotifyError::UnknownImplementation(implementation.to_string()))?;
    let s = settings_json;
    let inner: Box<dyn Notification> = match def.implementation {
        "Apprise" => Box::new(apprise::Apprise::with_client(settings(s)?, client)),
        "CustomScript" => Box::new(custom_script::CustomScript::new(
            settings(s)?,
            ctx.instance_name,
            ctx.application_url,
        )),
        "Discord" => Box::new(discord::Discord::with_client(
            settings(s)?,
            ctx.instance_name,
            client,
        )),
        "Email" => Box::new(email::Email::new(settings(s)?)),
        "Gotify" => Box::new(gotify::Gotify::with_client(settings(s)?, client)),
        "Join" => Box::new(join::Join::with_client(settings(s)?, client)),
        "MailGun" => Box::new(mailgun::Mailgun::with_client(settings(s)?, client)),
        "MediaBrowser" => Box::new(emby::MediaBrowser::with_client(settings(s)?, client)),
        "Notifiarr" => Box::new(notifiarr::Notifiarr::with_client(
            settings(s)?,
            WebhookPayloadBuilder::new(ctx.instance_name, ctx.application_url),
            client,
        )),
        "Ntfy" => Box::new(ntfy::Ntfy::with_client(settings(s)?, client)),
        "PlexServer" => Box::new(plex::PlexServer::with_client(
            settings(s)?,
            ctx.plex_client_identifier,
            client,
        )),
        "Prowl" => Box::new(prowl::Prowl::with_client(settings(s)?, client)),
        "PushBullet" => Box::new(pushbullet::PushBullet::with_client(settings(s)?, client)),
        "Pushcut" => Box::new(pushcut::Pushcut::with_client(settings(s)?, client)),
        "Pushover" => Box::new(pushover::Pushover::with_client(settings(s)?, client)),
        "SendGrid" => Box::new(sendgrid::SendGrid::with_client(settings(s)?, client)),
        "Signal" => Box::new(signal::Signal::with_client(settings(s)?, client)),
        "Simplepush" => Box::new(simplepush::Simplepush::with_client(settings(s)?, client)),
        "Slack" => Box::new(slack::Slack::with_client(settings(s)?, client)),
        "SynologyIndexer" => Box::new(synology::SynologyIndexer::new(settings(s)?)),
        "Telegram" => Box::new(telegram::Telegram::with_client(
            settings(s)?,
            ctx.instance_name,
            client,
        )),
        "Trakt" => Box::new(trakt::Trakt::with_client(settings(s)?, client)),
        "Twitter" => Box::new(twitter::Twitter::with_client(settings(s)?, client)),
        "Webhook" => Box::new(webhook::Webhook::with_client(
            settings(s)?,
            ctx.instance_name,
            ctx.application_url,
            client,
        )),
        "Xbmc" => Box::new(kodi::Xbmc::with_client(settings(s)?, client)),
        other => return Err(NotifyError::UnknownImplementation(other.to_string())),
    };
    Ok(Box::new(Defined {
        definition: Arc::new(definition),
        inner,
    }))
}

/// A provider paired with its stored definition.
struct Defined {
    definition: Arc<NotificationDefinition>,
    inner: Box<dyn Notification>,
}

#[async_trait]
impl Notification for Defined {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn link(&self) -> &str {
        self.inner.link()
    }

    fn definition(&self) -> Option<&NotificationDefinition> {
        Some(&self.definition)
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        self.inner.supports(event)
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.inner.validate_settings()
    }

    fn test_failure_field(&self, error: &NotifyError) -> &'static str {
        self.inner.test_failure_field(error)
    }

    fn updated_settings(&self) -> Option<serde_json::Value> {
        self.inner.updated_settings()
    }

    async fn process_queue(&self) -> Result<(), NotifyError> {
        self.inner.process_queue().await
    }

    async fn request_action(
        &self,
        action: &str,
        query: &std::collections::HashMap<String, String>,
    ) -> Result<Option<serde_json::Value>, NotifyError> {
        self.inner.request_action(action, query).await
    }

    async fn on_grab(&self, message: &GrabMessage) -> Result<(), NotifyError> {
        self.inner.on_grab(message).await
    }

    async fn on_download(&self, message: &DownloadMessage) -> Result<(), NotifyError> {
        self.inner.on_download(message).await
    }

    async fn on_import_complete(&self, message: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.inner.on_import_complete(message).await
    }

    async fn on_rename(&self, message: &RenameMessage) -> Result<(), NotifyError> {
        self.inner.on_rename(message).await
    }

    async fn on_series_add(&self, message: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.inner.on_series_add(message).await
    }

    async fn on_series_delete(&self, message: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.inner.on_series_delete(message).await
    }

    async fn on_episode_file_delete(
        &self,
        message: &EpisodeDeleteMessage,
    ) -> Result<(), NotifyError> {
        self.inner.on_episode_file_delete(message).await
    }

    async fn on_health_issue(&self, check: &HealthCheck) -> Result<(), NotifyError> {
        self.inner.on_health_issue(check).await
    }

    async fn on_health_restored(&self, previous_check: &HealthCheck) -> Result<(), NotifyError> {
        self.inner.on_health_restored(previous_check).await
    }

    async fn on_application_update(
        &self,
        message: &ApplicationUpdateMessage,
    ) -> Result<(), NotifyError> {
        self.inner.on_application_update(message).await
    }

    async fn on_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> Result<(), NotifyError> {
        self.inner.on_manual_interaction_required(message).await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.inner.test().await
    }
}

#[cfg(test)]
mod tests;
