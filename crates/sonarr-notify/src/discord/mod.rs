//! Discord notification (webhook with embeds), ported from upstream
//! `NzbDrone.Core/Notifications/Discord`.

use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::common;
use crate::messages::*;
use crate::common::dotnet::{self, format_season_numbers, round_trip_date};
use crate::common::{post_json, validate_url};
use crate::{Notification, NotifyError};

const ICON_URL: &str = "https://raw.githubusercontent.com/Sonarr/Sonarr/develop/Logo/256.png";

/// `DiscordColors`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscordColors {
    Danger = 15749200,
    Success = 2605644,
    Warning = 16753920,
    Standard = 16761392,
    Upgrade = 4089856,
}

/// `DiscordGrabFieldType` (stored as integers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscordGrabFieldType {
    Overview = 0,
    Rating = 1,
    Genres = 2,
    Quality = 3,
    Group = 4,
    Size = 5,
    Links = 6,
    Release = 7,
    Poster = 8,
    Fanart = 9,
    Indexer = 10,
    CustomFormats = 11,
    CustomFormatScore = 12,
}

impl DiscordGrabFieldType {
    pub fn from_i32(v: i32) -> Option<Self> {
        use DiscordGrabFieldType::*;
        [
            Overview,
            Rating,
            Genres,
            Quality,
            Group,
            Size,
            Links,
            Release,
            Poster,
            Fanart,
            Indexer,
            CustomFormats,
            CustomFormatScore,
        ]
        .into_iter()
        .find(|f| *f as i32 == v)
    }
}

/// `DiscordImportFieldType` (stored as integers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscordImportFieldType {
    Overview = 0,
    Rating = 1,
    Genres = 2,
    Quality = 3,
    Codecs = 4,
    Group = 5,
    Size = 6,
    Languages = 7,
    Subtitles = 8,
    Links = 9,
    Release = 10,
    Poster = 11,
    Fanart = 12,
    CustomFormats = 13,
    CustomFormatScore = 14,
}

impl DiscordImportFieldType {
    pub fn from_i32(v: i32) -> Option<Self> {
        use DiscordImportFieldType::*;
        [
            Overview,
            Rating,
            Genres,
            Quality,
            Codecs,
            Group,
            Size,
            Languages,
            Subtitles,
            Links,
            Release,
            Poster,
            Fanart,
            CustomFormats,
            CustomFormatScore,
        ]
        .into_iter()
        .find(|f| *f as i32 == v)
    }
}

/// `DiscordManualInteractionFieldType` (stored as integers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscordManualInteractionFieldType {
    Overview = 0,
    Rating = 1,
    Genres = 2,
    Quality = 3,
    Group = 4,
    Size = 5,
    Links = 6,
    DownloadTitle = 7,
    Poster = 8,
    Fanart = 9,
}

impl DiscordManualInteractionFieldType {
    pub fn from_i32(v: i32) -> Option<Self> {
        use DiscordManualInteractionFieldType::*;
        [
            Overview,
            Rating,
            Genres,
            Quality,
            Group,
            Size,
            Links,
            DownloadTitle,
            Poster,
            Fanart,
        ]
        .into_iter()
        .find(|f| *f as i32 == v)
    }
}

/// `DiscordSettings`, as stored in the `Notifications.Settings` column.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiscordSettings {
    pub web_hook_url: String,
    pub username: Option<String>,
    pub avatar: Option<String>,
    pub author: Option<String>,
    pub grab_fields: Vec<i32>,
    pub import_fields: Vec<i32>,
    pub manual_interaction_fields: Vec<i32>,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self {
            web_hook_url: String::new(),
            username: None,
            avatar: None,
            author: None,
            grab_fields: (0..=12).collect(),
            // Every import field except CustomFormats / CustomFormatScore.
            import_fields: (0..=12).collect(),
            manual_interaction_fields: (0..=9).collect(),
        }
    }
}

impl std::fmt::Debug for DiscordSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordSettings")
            .field("username", &self.username)
            .field("avatar", &self.avatar)
            .field("author", &self.author)
            .field("grab_fields", &self.grab_fields)
            .field("import_fields", &self.import_fields)
            .field("manual_interaction_fields", &self.manual_interaction_fields)
            .finish_non_exhaustive()
    }
}

impl DiscordSettings {
    /// Upstream `DiscordSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        validate_url(&self.web_hook_url, "WebHookUrl")
    }
}

/// `DiscordAuthor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordAuthor {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "icon_url", skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
}

/// `DiscordField`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordField {
    pub name: String,
    pub value: String,
    pub inline: bool,
}

/// `DiscordImage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordImage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// `Embed`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Embed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub color: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<DiscordAuthor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<DiscordImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<DiscordImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<DiscordField>>,
}

/// `DiscordPayload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(rename = "avatar_url", skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embeds: Option<Vec<Embed>>,
}

/// The Discord notification.
pub struct Discord {
    settings: DiscordSettings,
    instance_name: String,
    client: reqwest::Client,
}

fn blank(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|v| v.trim().is_empty())
}

fn not_blank_str(value: &str) -> bool {
    !value.trim().is_empty()
}

/// `$"{text.AsSpan(0, 300)}..."` when longer than 300 characters.
fn truncate_overview(overview: &str) -> String {
    let count = overview.encode_utf16().count();
    if count <= 300 {
        overview.to_string()
    } else {
        let units: Vec<u16> = overview.encode_utf16().take(300).collect();
        format!("{}...", String::from_utf16_lossy(&units))
    }
}

fn tvdb_url(series: &SeriesInfo) -> String {
    format!("http://thetvdb.com/?tab=series&id={}", series.tvdb_id)
}

fn image_url(series: &SeriesInfo, kind: ImageType) -> DiscordImage {
    DiscordImage {
        url: series
            .images
            .iter()
            .find(|i| i.cover_type == kind)
            .and_then(|i| i.remote_url.clone()),
    }
}

/// Upstream `BytesToString`.
pub fn bytes_to_string(byte_count: i64) -> String {
    const SUF: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    if byte_count == 0 {
        return format!("0 {}", SUF[0]);
    }
    let bytes = (byte_count as f64).abs();
    let place = (bytes.ln() / 1024f64.ln()).floor() as i32;
    let place = place.clamp(0, 6);
    let num = round_half_even(bytes / 1024f64.powi(place), 1);
    let signed = num * (byte_count.signum() as f64);
    format!("{} {}", dotnet::decimal_string(signed), SUF[place as usize])
}

/// `Math.Round(value, digits)` (banker's rounding).
fn round_half_even(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    let scaled = value * factor;
    let rounded = scaled.round();
    let result = if (scaled - scaled.trunc()).abs() == 0.5 && rounded % 2.0 != 0.0 {
        rounded - scaled.signum()
    } else {
        rounded
    };
    result / factor
}

/// Upstream `GetLinksString`.
fn links_string(series: &SeriesInfo) -> String {
    let mut links = vec![
        format!(
            "[The TVDB](https://thetvdb.com/?tab=series&id={})",
            series.tvdb_id
        ),
        format!(
            "[Trakt](https://trakt.tv/search/tvdb/{}?id_type=show)",
            series.tvdb_id
        ),
    ];
    if let Some(imdb) = series.imdb_id.as_deref().filter(|i| not_blank_str(i)) {
        links.push(format!("[IMDB](https://imdb.com/title/{imdb}/)"));
    }
    links.join(" / ")
}

/// Upstream `GetTitle` (backticks escaped, truncated to 256 characters).
pub fn embed_title(series: &SeriesInfo, episodes: &[EpisodeInfo]) -> String {
    let escape = |s: String| s.replace('`', "\\`");

    let Some(first) = episodes.first() else {
        return escape(series.title.clone());
    };

    if series.series_type == SeriesType::Daily {
        return escape(format!(
            "{} - {} - {}",
            series.title,
            first.air_date.as_deref().unwrap_or_default(),
            first.title
        ));
    }

    let seasons: Vec<i32> = episodes.iter().map(|e| e.season_number).collect();
    let mut distinct = seasons.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() > 1 {
        return escape(format!(
            "{} - {}",
            series.title,
            format_season_numbers(&seasons)
        ));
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
    let title = escape(format!(
        "{} - {}{} - {}",
        series.title, first.season_number, numbers, titles
    ));

    let units: Vec<u16> = title.encode_utf16().collect();
    if units.len() > 256 {
        let head = String::from_utf16_lossy(&units[..253]);
        format!("{}...", head.trim_end_matches('\\'))
    } else {
        title
    }
}

/// `series.Ratings.Value.ToString(CultureInfo.InvariantCulture)`.
fn rating(series: &SeriesInfo) -> String {
    dotnet::decimal_string(series.ratings.value)
}

fn push_field(fields: &mut Vec<DiscordField>, name: &str, value: Option<String>, inline: bool) {
    if let Some(value) = value {
        if not_blank_str(name) && not_blank_str(&value) {
            fields.push(DiscordField {
                name: name.to_string(),
                value,
                inline,
            });
        }
    }
}

impl Discord {
    pub fn new(
        settings: DiscordSettings,
        instance_name: impl Into<String>,
    ) -> Result<Self, NotifyError> {
        Ok(Self::with_client(
            settings,
            instance_name,
            common::http_client()?,
        ))
    }

    pub fn with_client(
        settings: DiscordSettings,
        instance_name: impl Into<String>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            settings,
            instance_name: instance_name.into(),
            client,
        }
    }

    pub fn settings(&self) -> &DiscordSettings {
        &self.settings
    }

    fn author(&self) -> DiscordAuthor {
        let name = if blank(&self.settings.author) {
            self.instance_name.clone()
        } else {
            self.settings.author.clone().unwrap_or_default()
        };
        DiscordAuthor {
            name: Some(name),
            icon_url: Some(ICON_URL.to_string()),
        }
    }

    fn now() -> Option<String> {
        Some(round_trip_date(&Utc::now()))
    }

    fn has_import_field(&self, field: DiscordImportFieldType) -> bool {
        self.settings.import_fields.contains(&(field as i32))
    }

    fn set_import_images(&self, embed: &mut Embed, series: &SeriesInfo) {
        if self.has_import_field(DiscordImportFieldType::Poster) {
            embed.thumbnail = Some(image_url(series, ImageType::Poster));
        }
        if self.has_import_field(DiscordImportFieldType::Fanart) {
            embed.image = Some(image_url(series, ImageType::Fanart));
        }
    }

    /// Upstream `CreatePayload`.
    pub fn create_payload(
        &self,
        message: Option<String>,
        embeds: Option<Vec<Embed>>,
    ) -> DiscordPayload {
        DiscordPayload {
            content: message,
            username: self.settings.username.clone(),
            avatar_url: self.settings.avatar.clone().filter(|a| not_blank_str(a)),
            embeds,
        }
    }

    pub fn build_grab(&self, message: &GrabMessage) -> DiscordPayload {
        let series = &message.series;
        let episodes = &message.episodes;
        let grab_fields = &self.settings.grab_fields;

        let mut embed = Embed {
            author: Some(self.author()),
            url: Some(tvdb_url(series)),
            description: Some("Episode Grabbed".to_string()),
            title: Some(embed_title(series, episodes)),
            color: DiscordColors::Standard as i32,
            timestamp: Self::now(),
            ..Embed::default()
        };

        if grab_fields.contains(&(DiscordGrabFieldType::Poster as i32)) {
            embed.thumbnail = Some(image_url(series, ImageType::Poster));
        }
        if grab_fields.contains(&(DiscordGrabFieldType::Fanart as i32)) {
            embed.image = Some(image_url(series, ImageType::Fanart));
        }

        let mut fields = Vec::new();
        for field in grab_fields {
            use DiscordGrabFieldType as F;
            match F::from_i32(*field) {
                Some(F::Overview) => {
                    let overview = episodes
                        .first()
                        .and_then(|e| e.overview.clone())
                        .unwrap_or_default();
                    push_field(
                        &mut fields,
                        "Overview",
                        Some(truncate_overview(&overview)),
                        false,
                    );
                }
                Some(F::Rating) => push_field(
                    &mut fields,
                    "Rating",
                    Some(rating(series)),
                    false,
                ),
                Some(F::Genres) => push_field(
                    &mut fields,
                    "Genres",
                    Some(
                        series
                            .genres
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    false,
                ),
                Some(F::Quality) => push_field(
                    &mut fields,
                    "Quality",
                    Some(message.quality.name.clone()),
                    true,
                ),
                Some(F::Group) => push_field(
                    &mut fields,
                    "Group",
                    message.release.release_group.clone(),
                    false,
                ),
                Some(F::Size) => push_field(
                    &mut fields,
                    "Size",
                    Some(bytes_to_string(message.release.size)),
                    true,
                ),
                Some(F::Release) => push_field(
                    &mut fields,
                    "Release",
                    Some(format!("```{}```", message.release.release_title)),
                    false,
                ),
                Some(F::Links) => {
                    push_field(&mut fields, "Links", Some(links_string(series)), false)
                }
                Some(F::CustomFormats) => push_field(
                    &mut fields,
                    "Custom Formats",
                    Some(
                        message
                            .release
                            .custom_formats
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>()
                            .join("|"),
                    ),
                    false,
                ),
                Some(F::CustomFormatScore) => push_field(
                    &mut fields,
                    "Custom Format Score",
                    Some(message.release.custom_format_score.to_string()),
                    false,
                ),
                Some(F::Indexer) => push_field(
                    &mut fields,
                    "Indexer",
                    Some(message.release.indexer.clone()),
                    false,
                ),
                Some(F::Poster) | Some(F::Fanart) | None => {}
            }
        }
        embed.fields = Some(fields);

        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_download(&self, message: &DownloadMessage) -> DiscordPayload {
        let series = &message.series;
        let episodes = &message.episodes;
        let file = &message.episode_file;
        let is_upgrade = message.is_upgrade();

        let mut embed = Embed {
            author: Some(self.author()),
            url: Some(tvdb_url(series)),
            description: Some(
                if is_upgrade {
                    "Episode Upgraded"
                } else {
                    "Episode Imported"
                }
                .to_string(),
            ),
            title: Some(embed_title(series, episodes)),
            color: if is_upgrade {
                DiscordColors::Upgrade as i32
            } else {
                DiscordColors::Success as i32
            },
            timestamp: Self::now(),
            ..Embed::default()
        };
        self.set_import_images(&mut embed, series);

        let media = file.media_info.clone().unwrap_or_default();
        let mut fields = Vec::new();
        for field in &self.settings.import_fields {
            use DiscordImportFieldType as F;
            match F::from_i32(*field) {
                Some(F::Overview) => {
                    let overview = episodes
                        .first()
                        .and_then(|e| e.overview.clone())
                        .unwrap_or_default();
                    push_field(
                        &mut fields,
                        "Overview",
                        Some(truncate_overview(&overview)),
                        false,
                    );
                }
                Some(F::Rating) => push_field(
                    &mut fields,
                    "Rating",
                    Some(rating(series)),
                    false,
                ),
                Some(F::Genres) => push_field(
                    &mut fields,
                    "Genres",
                    Some(
                        series
                            .genres
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    false,
                ),
                Some(F::Quality) => push_field(
                    &mut fields,
                    "Quality",
                    Some(file.quality.name.clone()),
                    true,
                ),
                Some(F::Codecs) => push_field(
                    &mut fields,
                    "Codecs",
                    Some(format!(
                        "{} / {} {}",
                        media.video_codec.clone().unwrap_or_default(),
                        media.audio_codec.clone().unwrap_or_default(),
                        dotnet::decimal_string(media.audio_channels)
                    )),
                    true,
                ),
                Some(F::Group) => {
                    push_field(&mut fields, "Group", file.release_group.clone(), false)
                }
                Some(F::Size) => {
                    push_field(&mut fields, "Size", Some(bytes_to_string(file.size)), true)
                }
                Some(F::Languages) => push_field(
                    &mut fields,
                    "Languages",
                    Some(media.audio_languages.join("/")),
                    false,
                ),
                Some(F::Subtitles) => push_field(
                    &mut fields,
                    "Subtitles",
                    Some(media.subtitles.join("/")),
                    false,
                ),
                Some(F::Release) => push_field(
                    &mut fields,
                    "Release",
                    Some(format!(
                        "```{}```",
                        file.scene_name.clone().unwrap_or_default()
                    )),
                    false,
                ),
                Some(F::Links) => {
                    push_field(&mut fields, "Links", Some(links_string(series)), false)
                }
                Some(F::CustomFormats) => push_field(
                    &mut fields,
                    "Custom Formats",
                    Some(
                        message
                            .custom_formats
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>()
                            .join("|"),
                    ),
                    false,
                ),
                Some(F::CustomFormatScore) => push_field(
                    &mut fields,
                    "Custom Format Score",
                    Some(message.custom_format_score.to_string()),
                    false,
                ),
                Some(F::Poster) | Some(F::Fanart) | None => {}
            }
        }
        embed.fields = Some(fields);

        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_import_complete(&self, message: &ImportCompleteMessage) -> DiscordPayload {
        let series = &message.series;
        let episodes = &message.episodes;

        let mut embed = Embed {
            author: Some(self.author()),
            url: Some(tvdb_url(series)),
            description: Some("Import Complete".to_string()),
            title: Some(embed_title(series, episodes)),
            color: DiscordColors::Success as i32,
            timestamp: Self::now(),
            ..Embed::default()
        };
        self.set_import_images(&mut embed, series);

        let mut fields = Vec::new();
        for field in &self.settings.import_fields {
            use DiscordImportFieldType as F;
            match F::from_i32(*field) {
                Some(F::Overview) => {
                    let overview = episodes
                        .first()
                        .and_then(|e| e.overview.clone())
                        .unwrap_or_default();
                    push_field(
                        &mut fields,
                        "Overview",
                        Some(truncate_overview(&overview)),
                        false,
                    );
                }
                Some(F::Genres) => push_field(
                    &mut fields,
                    "Genres",
                    Some(
                        series
                            .genres
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    false,
                ),
                Some(F::Quality) => push_field(
                    &mut fields,
                    "Quality",
                    message.release_quality.as_ref().map(|q| q.name.clone()),
                    true,
                ),
                Some(F::Group) => {
                    push_field(&mut fields, "Group", message.release_group.clone(), false)
                }
                Some(F::Size) => {
                    let size = message
                        .release
                        .as_ref()
                        .and_then(|r| r.size)
                        .unwrap_or_else(|| message.episode_files.iter().map(|f| f.size).sum());
                    push_field(&mut fields, "Size", Some(bytes_to_string(size)), true);
                }
                Some(F::Release) => {
                    let title = message
                        .release
                        .as_ref()
                        .map(|r| r.release_title.clone())
                        .or_else(|| message.source_title.clone())
                        .unwrap_or_default();
                    push_field(
                        &mut fields,
                        "Release",
                        Some(format!("```{title}```")),
                        false,
                    );
                }
                Some(F::Links) => {
                    push_field(&mut fields, "Links", Some(links_string(series)), false)
                }
                _ => {}
            }
        }
        embed.fields = Some(fields);

        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_rename(&self, message: &RenameMessage) -> DiscordPayload {
        let embed = Embed {
            title: Some(message.series.title.clone()),
            ..Embed::default()
        };
        self.create_payload(Some("Renamed".to_string()), Some(vec![embed]))
    }

    pub fn build_episode_file_delete(&self, message: &EpisodeDeleteMessage) -> DiscordPayload {
        let series = &message.series;
        let embed = Embed {
            author: Some(self.author()),
            url: Some(tvdb_url(series)),
            title: Some(embed_title(series, &message.episodes)),
            description: Some("Episode Deleted".to_string()),
            color: DiscordColors::Danger as i32,
            fields: Some(vec![
                DiscordField {
                    name: "Reason".to_string(),
                    value: delete_reason_name(message.reason).to_string(),
                    inline: false,
                },
                DiscordField {
                    name: "File name".to_string(),
                    value: format!("```{}```", message.episode_file.path),
                    inline: false,
                },
            ]),
            timestamp: Self::now(),
            ..Embed::default()
        };
        self.create_payload(None, Some(vec![embed]))
    }

    fn series_embed(
        &self,
        series: &SeriesInfo,
        description: String,
        color: DiscordColors,
    ) -> Embed {
        let mut embed = Embed {
            author: Some(self.author()),
            url: Some(tvdb_url(series)),
            title: Some(series.title.clone()),
            description: Some(description),
            color: color as i32,
            fields: Some(vec![DiscordField {
                name: "Links".to_string(),
                value: links_string(series),
                inline: false,
            }]),
            ..Embed::default()
        };
        self.set_import_images(&mut embed, series);
        embed
    }

    pub fn build_series_add(&self, message: &SeriesAddMessage) -> DiscordPayload {
        let embed = self.series_embed(
            &message.series,
            "Series Added".to_string(),
            DiscordColors::Success,
        );
        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_series_delete(&self, message: &SeriesDeleteMessage) -> DiscordPayload {
        let embed = self.series_embed(
            &message.series,
            message.deleted_files_message.clone(),
            DiscordColors::Danger,
        );
        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_health_issue(&self, check: &HealthCheck) -> DiscordPayload {
        let embed = Embed {
            author: Some(self.author()),
            title: Some(check.source.clone()),
            description: Some(check.message.clone()),
            timestamp: Self::now(),
            color: if check.kind == HealthCheckResult::Warning {
                DiscordColors::Warning as i32
            } else {
                DiscordColors::Danger as i32
            },
            ..Embed::default()
        };
        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_health_restored(&self, previous_check: &HealthCheck) -> DiscordPayload {
        let embed = Embed {
            author: Some(self.author()),
            title: Some(format!("Health Issue Resolved: {}", previous_check.source)),
            description: Some(format!(
                "The following issue is now resolved: {}",
                previous_check.message
            )),
            timestamp: Self::now(),
            color: DiscordColors::Success as i32,
            ..Embed::default()
        };
        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_application_update(&self, message: &ApplicationUpdateMessage) -> DiscordPayload {
        let embed = Embed {
            author: Some(self.author()),
            title: Some("Application Updated".to_string()),
            timestamp: Self::now(),
            color: DiscordColors::Standard as i32,
            fields: Some(vec![
                DiscordField {
                    name: "Previous Version".to_string(),
                    value: message.previous_version.clone(),
                    inline: false,
                },
                DiscordField {
                    name: "New Version".to_string(),
                    value: message.new_version.clone(),
                    inline: false,
                },
            ]),
            ..Embed::default()
        };
        self.create_payload(None, Some(vec![embed]))
    }

    pub fn build_manual_interaction_required(
        &self,
        message: &ManualInteractionRequiredMessage,
    ) -> DiscordPayload {
        let series = message.series.as_ref();
        let episodes = &message.episodes;
        let mi_fields = &self.settings.manual_interaction_fields;

        let mut embed = Embed {
            author: Some(self.author()),
            url: series.filter(|s| s.tvdb_id > 0).map(tvdb_url),
            description: Some("Manual interaction needed".to_string()),
            title: series.map(|s| embed_title(s, episodes)),
            color: DiscordColors::Standard as i32,
            timestamp: Self::now(),
            ..Embed::default()
        };

        let image = |kind| DiscordImage {
            url: series.and_then(|s| image_url(s, kind).url),
        };
        if mi_fields.contains(&(DiscordManualInteractionFieldType::Poster as i32)) {
            embed.thumbnail = Some(image(ImageType::Poster));
        }
        if mi_fields.contains(&(DiscordManualInteractionFieldType::Fanart as i32)) {
            embed.image = Some(image(ImageType::Fanart));
        }

        let mut fields = Vec::new();
        for field in mi_fields {
            use DiscordManualInteractionFieldType as F;
            match F::from_i32(*field) {
                Some(F::Overview) => {
                    let overview = episodes
                        .first()
                        .and_then(|e| e.overview.clone())
                        .unwrap_or_default();
                    push_field(
                        &mut fields,
                        "Overview",
                        Some(truncate_overview(&overview)),
                        false,
                    );
                }
                Some(F::Rating) => push_field(&mut fields, "Rating", series.map(rating), false),
                Some(F::Genres) => push_field(
                    &mut fields,
                    "Genres",
                    series.map(|s| {
                        s.genres
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    }),
                    false,
                ),
                Some(F::Quality) => push_field(
                    &mut fields,
                    "Quality",
                    message.quality.as_ref().map(|q| q.name.clone()),
                    true,
                ),
                Some(F::Group) => push_field(
                    &mut fields,
                    "Group",
                    message.release_group.clone(),
                    false,
                ),
                Some(F::Size) => push_field(
                    &mut fields,
                    "Size",
                    Some(bytes_to_string(message.download_size)),
                    true,
                ),
                Some(F::DownloadTitle) => push_field(
                    &mut fields,
                    "Download",
                    Some(format!("```{}```", message.download_title)),
                    false,
                ),
                Some(F::Links) => push_field(&mut fields, "Links", series.map(links_string), false),
                _ => {}
            }
        }
        embed.fields = Some(fields);

        self.create_payload(None, Some(vec![embed]))
    }

    /// The test payload (`TestMessage`).
    pub fn build_test(&self) -> DiscordPayload {
        let message = format!(
            "Test message from Sonarr posted at {}",
            dotnet::invariant_now()
        );
        self.create_payload(Some(message), None)
    }

    /// Upstream `DiscordProxy.SendPayload`.
    async fn send(&self, payload: &DiscordPayload) -> Result<(), NotifyError> {
        post_json(&self.client, &self.settings.web_hook_url, payload)
            .await
            .map(|_| ())
            .map_err(|e| {
                tracing::error!("Unable to post payload to Discord: {e}");
                e
            })
    }
}

/// `DeleteMediaFileReason.ToString()`.
pub(crate) fn delete_reason_name(reason: DeleteMediaFileReason) -> &'static str {
    match reason {
        DeleteMediaFileReason::MissingFromDisk => "MissingFromDisk",
        DeleteMediaFileReason::Manual => "Manual",
        DeleteMediaFileReason::Upgrade => "Upgrade",
        DeleteMediaFileReason::NoLinkedEpisodes => "NoLinkedEpisodes",
        DeleteMediaFileReason::ManualOverride => "ManualOverride",
    }
}

#[async_trait]
impl Notification for Discord {
    fn name(&self) -> &str {
        "Discord"
    }

    fn link(&self) -> &str {
        "https://support.discordapp.com/hc/en-us/articles/228383668-Intro-to-Webhooks"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        self.settings.validate()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_formatting() {
        assert_eq!(bytes_to_string(0), "0 B");
        assert_eq!(bytes_to_string(1023), "1023 B");
        assert_eq!(bytes_to_string(1024), "1 KB");
        assert_eq!(bytes_to_string(1_288_490_189), "1.2 GB");
        assert_eq!(bytes_to_string(1_610_612_736), "1.5 GB");
    }

    #[test]
    fn title_truncation() {
        let series = SeriesInfo {
            title: "Show`s".into(),
            ..Default::default()
        };
        let ep = EpisodeInfo {
            season_number: 1,
            episode_number: 2,
            title: "x".repeat(300),
            ..Default::default()
        };
        let title = embed_title(&series, &[ep]);
        assert!(title.starts_with("Show\\`s - 1x02 - "));
        assert_eq!(title.encode_utf16().count(), 256);
        assert!(title.ends_with("..."));
    }
}
