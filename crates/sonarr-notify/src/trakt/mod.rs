//! Trakt notification (keeps the Trakt collection in sync), ported from
//! upstream `NzbDrone.Core/Notifications/Trakt`.
//!
//! Works with the tokens stored in the settings (obtained by upstream's
//! OAuth sign-in through `auth.servarr.com`) and renews them like
//! upstream when they are about to expire; renewed settings are offered
//! through [`Notification::updated_settings`] for the caller to persist.
//! The interactive sign-in (`RequestAction` `startOAuth` /
//! `getOAuthToken`) belongs to the API layer; [`oauth_url`] builds the
//! authorisation URL it redirects to.

use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::common::simple::unable_to_send_test_message;
use crate::common::{
    error_message, is_blank, null_default, send, status_of, Validation, ValidationFailure,
};
use crate::{
    DownloadMessage, EpisodeDeleteMessage, EpisodeFileInfo, EpisodeInfo, ImportCompleteMessage,
    Notification, NotificationEvent, NotifyError, SeriesAddMessage, SeriesDeleteMessage,
    SeriesInfo,
};

const API_URL: &str = "https://api.trakt.tv";
const OAUTH_URL: &str = "https://trakt.tv/oauth/authorize";
const REDIRECT_URI: &str = "https://auth.servarr.com/v1/trakt_sonarr/auth";
const RENEW_URI: &str = "https://auth.servarr.com/v1/trakt_sonarr/renew";
/// Sonarr's public Trakt application id (upstream `ClientId`).
const CLIENT_ID: &str = "d44ba57cab40c31eb3f797dcfccd203500796539125b333883ec1d94aa62ed4c";

/// Upstream `TraktInterlacedTypes`.
const INTERLACED_TYPES: &[&str] = &["Interlaced", "MBAFF", "PAFF"];

fn deserialize_expires<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    let Some(raw) = Option::<String>::deserialize(d)? else {
        return Ok(None);
    };
    let parsed = DateTime::parse_from_rfc3339(&raw)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(&raw, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|n| n.and_utc())
        });
    // `DateTime.MinValue` means "not set".
    Ok(parsed.filter(|dt| dt.year() > 1))
}

fn serialize_expires<S: Serializer>(v: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(dt) => s.serialize_str(&crate::common::dotnet::newtonsoft_date(dt)),
        None => s.serialize_str("0001-01-01T00:00:00Z"),
    }
}

/// Settings of a Trakt connection (upstream `TraktSettings`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraktSettings {
    #[serde(deserialize_with = "null_default")]
    pub access_token: String,
    #[serde(deserialize_with = "null_default")]
    pub refresh_token: String,
    /// Access token expiry (`DateTime.MinValue` / `None` when unset).
    #[serde(
        deserialize_with = "deserialize_expires",
        serialize_with = "serialize_expires"
    )]
    pub expires: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "null_default")]
    pub auth_user: String,
    #[serde(deserialize_with = "null_default")]
    pub sign_in: String,
}

impl Default for TraktSettings {
    fn default() -> Self {
        Self {
            access_token: String::new(),
            refresh_token: String::new(),
            expires: None,
            auth_user: String::new(),
            sign_in: "startOAuth".to_string(),
        }
    }
}

impl std::fmt::Debug for TraktSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TraktSettings")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires", &self.expires)
            .field("auth_user", &self.auth_user)
            .finish_non_exhaustive()
    }
}

impl TraktSettings {
    /// Upstream `TraktSettingsValidator`.
    pub fn validate(&self) -> Result<(), NotifyError> {
        let mut v = Validation::default();
        v.check(
            !is_blank(&self.access_token),
            "AccessToken",
            "must not be empty",
        );
        v.check(
            !is_blank(&self.refresh_token),
            "RefreshToken",
            "must not be empty",
        );
        v.check(self.expires.is_some(), "Expires", "must not be empty");
        v.finish()
    }
}

/// Upstream `TraktProxy.GetOAuthRequest`: where the UI sends the user to
/// sign in; `callback_url` comes back as `state`.
pub fn oauth_url(callback_url: &str) -> String {
    let mut url = url::Url::parse(OAUTH_URL).unwrap_or_else(|_| unreachable!("constant URL"));
    url.query_pairs_mut()
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("state", callback_url);
    url.to_string()
}

// Wire resources (upstream `Trakt/Resource/*`), serialised like
// `ToJson()`: camelCase / explicit names, nulls omitted.

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TraktEpisode {
    number: i32,
    collected_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hdr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_channels: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TraktSeason {
    number: i32,
    episodes: Vec<TraktEpisode>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TraktShowIds {
    trakt: i32,
    imdb: String,
    tvdb: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TraktShow {
    title: String,
    year: i32,
    ids: TraktShowIds,
    #[serde(skip_serializing_if = "Option::is_none")]
    seasons: Option<Vec<TraktSeason>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct TraktShows {
    shows: Vec<TraktShow>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AuthRefresh {
    access_token: Option<String>,
    expires_in: i64,
    refresh_token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserSettings {
    user: Option<User>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct User {
    ids: Option<UserIds>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct UserIds {
    slug: Option<String>,
}

/// `DateTime.MinValue` as Newtonsoft writes an unspecified-kind value.
const MIN_DATE: &str = "0001-01-01T00:00:00";

fn show(series: &SeriesInfo, seasons: Option<Vec<TraktSeason>>) -> TraktShow {
    TraktShow {
        title: series.title.clone(),
        year: series.year,
        ids: TraktShowIds {
            trakt: 0,
            imdb: series.imdb_id.clone().unwrap_or_default(),
            tvdb: series.tvdb_id,
        },
        seasons,
    }
}

/// Upstream `MapMediaType`.
fn map_media_type(source: Option<&str>) -> String {
    let source = source.unwrap_or_default().to_ascii_lowercase();
    match source.as_str() {
        "web" | "webrip" => "digital",
        "blurayraw" | "bluray" => "bluray",
        "television" | "televisionraw" => "vhs",
        "dvd" => "dvd",
        _ => "",
    }
    .to_string()
}

/// Upstream `MapResolution`.
fn map_resolution(resolution: i32, scan_type: Option<&str>) -> String {
    let scan = match scan_type {
        Some(t) if INTERLACED_TYPES.iter().any(|i| i.eq_ignore_ascii_case(t)) => "i",
        _ => "p",
    };
    match resolution {
        2160 => "uhd_4k".to_string(),
        1080 => format!("hd_1080{scan}"),
        720 => "hd_720p".to_string(),
        576 => format!("sd_576{scan}"),
        480 => format!("sd_480{scan}"),
        _ => String::new(),
    }
}

/// Upstream `MapHdr`.
fn map_hdr(format: Option<&str>) -> Option<String> {
    let hdr = match format? {
        "DolbyVision" | "DolbyVisionSdr" => "dolby_vision",
        "Hdr10" | "DolbyVisionHdr10" => "hdr10",
        "Hdr10Plus" | "DolbyVisionHdr10Plus" => "hdr10_plus",
        "Hlg10" | "DolbyVisionHlg" => "hlg",
        _ => return None,
    };
    Some(hdr.to_string())
}

/// Upstream `MapAudio` (from the formatted audio codec).
fn map_audio(codec: &str) -> String {
    match codec {
        "AC3" => "dolby_digital",
        "EAC3" => "dolby_digital_plus",
        "TrueHD" => "dolby_truehd",
        "EAC3 Atmos" => "dolby_digital_plus_atmos",
        "TrueHD Atmos" => "dolby_atmos",
        "DTS" | "DTS-ES" => "dts",
        "DTS-HD MA" => "dts_ma",
        "DTS-HD HRA" => "dts_hr",
        "DTS-X" => "dts_x",
        "MP3" => "mp3",
        "MP2" => "mp2",
        "Vorbis" => "ogg",
        "WMA" => "wma",
        "AAC" => "aac",
        "PCM" => "lpcm",
        "FLAC" => "flac",
        "Opus" => "ogg_opus",
        _ => "",
    }
    .to_string()
}

/// `EpisodeFile.SeasonNumber`: the season of the file's episodes.
fn season_number(episodes: &[EpisodeInfo]) -> i32 {
    episodes.first().map_or(0, |e| e.season_number)
}

/// The collection entry for an imported file (upstream
/// `AddEpisodeToCollection`).
fn collect_payload(
    series: &SeriesInfo,
    file: &EpisodeFileInfo,
    episodes_in: &[EpisodeInfo],
    collected_at: &str,
) -> TraktShows {
    let media = file.media_info.as_ref();
    let resolution = map_resolution(
        file.quality.resolution,
        media.and_then(|m| m.scan_type.as_deref()),
    );
    let hdr = map_hdr(media.and_then(|m| m.video_hdr_format.as_deref()));
    let media_type = map_media_type(file.quality.source.as_deref());
    let audio = media
        .map(|m| map_audio(m.audio_codec.as_deref().unwrap_or_default()))
        .unwrap_or_default();
    let audio_channels = match media {
        Some(m) if m.audio_channels != 0.0 => format!("{:.1}", m.audio_channels),
        _ => String::new(),
    };
    let episodes = episodes_in
        .iter()
        .map(|e| TraktEpisode {
            number: e.episode_number,
            collected_at: collected_at.to_string(),
            resolution: Some(resolution.clone()),
            hdr: hdr.clone(),
            audio_channels: Some(audio_channels.clone()),
            audio: Some(audio.clone()),
            media_type: Some(media_type.clone()),
        })
        .collect();
    TraktShows {
        shows: vec![show(
            series,
            Some(vec![TraktSeason {
                number: season_number(episodes_in),
                episodes,
            }]),
        )],
    }
}

/// Trakt notification.
#[derive(Debug)]
pub struct Trakt {
    settings: Mutex<TraktSettings>,
    /// Set when tokens were renewed and not yet handed out.
    dirty: Mutex<bool>,
    client: reqwest::Client,
    api_url: String,
    renew_url: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Trakt {
    pub fn new(settings: TraktSettings) -> Result<Self, NotifyError> {
        Ok(Self::with_client(settings, crate::common::http_client()?))
    }

    pub fn with_client(settings: TraktSettings, client: reqwest::Client) -> Self {
        Self {
            settings: Mutex::new(settings),
            dirty: Mutex::new(false),
            client,
            api_url: API_URL.to_string(),
            renew_url: RENEW_URI.to_string(),
        }
    }

    /// Overrides the API and token renewal endpoints (tests).
    pub fn with_urls(mut self, api_url: impl Into<String>, renew_url: impl Into<String>) -> Self {
        self.api_url = api_url.into();
        self.renew_url = renew_url.into();
        self
    }

    /// The current settings (including renewed tokens).
    pub fn settings(&self) -> TraktSettings {
        lock(&self.settings).clone()
    }

    fn access_token(&self) -> String {
        lock(&self.settings).access_token.clone()
    }

    /// Upstream `RefreshTokenIfNecessary`: renews when the token expires
    /// within five minutes. Renewal HTTP failures are logged and ignored.
    async fn refresh_token_if_necessary(&self) -> Result<(), NotifyError> {
        let (expires, refresh_token) = {
            let s = lock(&self.settings);
            (s.expires, s.refresh_token.clone())
        };
        if expires.is_some_and(|e| e >= Utc::now() + Duration::minutes(5)) {
            return Ok(());
        }
        tracing::trace!("Refreshing Token");
        if is_blank(&refresh_token) {
            return Err(NotifyError::Validation(vec![ValidationFailure::new(
                "RefreshToken",
                "must not be empty",
            )]));
        }
        let request = self
            .client
            .get(&self.renew_url)
            .query(&[("refresh_token", refresh_token.as_str())]);
        let body = match send(request).await {
            Ok(body) => body,
            Err(e) if status_of(&e).is_some() => {
                tracing::warn!(
                    "Error refreshing trakt access token: {}",
                    error_message(&e, "GET")
                );
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let Ok(token) = serde_json::from_str::<AuthRefresh>(&body) else {
            tracing::warn!("Error refreshing trakt access token: invalid response");
            return Ok(());
        };
        let mut s = lock(&self.settings);
        if let Some(access) = token.access_token {
            s.access_token = access;
        }
        s.expires = Some(Utc::now() + Duration::seconds(token.expires_in));
        if let Some(refresh) = token.refresh_token {
            s.refresh_token = refresh;
        }
        *lock(&self.dirty) = true;
        Ok(())
    }

    fn request(&self, method: reqwest::Method, resource: &str) -> reqwest::RequestBuilder {
        let token = self.access_token();
        let mut request = self
            .client
            .request(method, format!("{}/{resource}", self.api_url))
            .header(reqwest::header::ACCEPT, "application/json")
            .header("trakt-api-version", "2")
            .header("trakt-api-key", CLIENT_ID);
        if !is_blank(&token) {
            request = request.bearer_auth(token);
        }
        request
    }

    async fn post_shows(&self, resource: &str, payload: &TraktShows) -> Result<(), NotifyError> {
        let request = self.request(reqwest::Method::POST, resource).json(payload);
        match send(request).await {
            Ok(_) => Ok(()),
            Err(e) => match status_of(&e) {
                Some(status) => Err(NotifyError::HttpStatus {
                    status,
                    message: "Unable to send payload".into(),
                }),
                None => Err(e),
            },
        }
    }

    /// Upstream `TraktProxy.GetUserName`: the user's slug.
    pub async fn user_name(&self) -> Result<Option<String>, NotifyError> {
        let body = send(self.request(reqwest::Method::GET, "users/settings")).await?;
        let settings: UserSettings =
            serde_json::from_str(&body).map_err(|e| NotifyError::Other(e.to_string()))?;
        Ok(settings.user.and_then(|u| u.ids).and_then(|i| i.slug))
    }

    async fn add_file(
        &self,
        series: &SeriesInfo,
        file: &EpisodeFileInfo,
        episodes: &[EpisodeInfo],
    ) -> Result<(), NotifyError> {
        // `DateTime.Now` as Newtonsoft writes a local time: seven fraction
        // digits and the UTC offset.
        let now = Local::now();
        let collected_at = format!(
            "{}.{:07}{}",
            now.format("%Y-%m-%dT%H:%M:%S"),
            now.timestamp_subsec_nanos() % 1_000_000_000 / 100,
            now.format("%:z")
        );
        let payload = collect_payload(series, file, episodes, &collected_at);
        self.post_shows("sync/collection", &payload).await
    }
}

#[async_trait]
impl Notification for Trakt {
    fn name(&self) -> &str {
        "Trakt"
    }

    fn link(&self) -> &str {
        "https://trakt.tv/"
    }

    fn validate_settings(&self) -> Result<(), NotifyError> {
        lock(&self.settings).validate()
    }

    fn updated_settings(&self) -> Option<serde_json::Value> {
        let mut dirty = lock(&self.dirty);
        if !*dirty {
            return None;
        }
        *dirty = false;
        serde_json::to_value(&*lock(&self.settings)).ok()
    }

    fn supports(&self, event: NotificationEvent) -> bool {
        matches!(
            event,
            NotificationEvent::Download
                | NotificationEvent::Upgrade
                | NotificationEvent::ImportComplete
                | NotificationEvent::SeriesAdd
                | NotificationEvent::SeriesDelete
                | NotificationEvent::EpisodeFileDelete
                | NotificationEvent::EpisodeFileDeleteForUpgrade
        )
    }

    async fn on_download(&self, m: &DownloadMessage) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        self.add_file(&m.series, &m.episode_file, &m.episodes).await
    }

    /// Each imported file is added with the episodes it contains
    /// ([`EpisodeFileInfo::episode_ids`]).
    async fn on_import_complete(&self, m: &ImportCompleteMessage) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        for file in &m.episode_files {
            let episodes = episodes_for_file(file, &m.episodes);
            self.add_file(&m.series, file, &episodes).await?;
        }
        Ok(())
    }

    async fn on_episode_file_delete(&self, m: &EpisodeDeleteMessage) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        let payload = TraktShows {
            shows: vec![show(
                &m.series,
                Some(vec![TraktSeason {
                    number: season_number(&m.episodes),
                    episodes: m
                        .episodes
                        .iter()
                        .map(|e| TraktEpisode {
                            number: e.episode_number,
                            collected_at: MIN_DATE.to_string(),
                            resolution: None,
                            hdr: None,
                            audio_channels: None,
                            audio: None,
                            media_type: None,
                        })
                        .collect(),
                }]),
            )],
        };
        self.post_shows("sync/collection/remove", &payload).await
    }

    async fn on_series_add(&self, m: &SeriesAddMessage) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        let payload = TraktShows {
            shows: vec![show(&m.series, None)],
        };
        self.post_shows("sync/collection", &payload).await
    }

    async fn on_series_delete(&self, m: &SeriesDeleteMessage) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        let payload = TraktShows {
            shows: vec![show(&m.series, None)],
        };
        self.post_shows("sync/collection/remove", &payload).await
    }

    async fn test(&self) -> Result<(), NotifyError> {
        self.refresh_token_if_necessary().await?;
        match self.user_name().await {
            Ok(_) => Ok(()),
            Err(e) if status_of(&e) == Some(401) => {
                tracing::error!("Access Token is invalid");
                Err(NotifyError::Validation(vec![ValidationFailure::new(
                    "Token",
                    "Access Token is invalid",
                )]))
            }
            Err(e) if status_of(&e).is_some() => {
                let message = error_message(&e, "GET");
                tracing::error!("Unable to send test message: {message}");
                Err(NotifyError::Validation(vec![ValidationFailure::new(
                    "Token",
                    unable_to_send_test_message(&message),
                )]))
            }
            Err(e) => {
                let message = error_message(&e, "GET");
                tracing::error!("Unable to send test message: {message}");
                Err(NotifyError::Other(unable_to_send_test_message(&message)))
            }
        }
    }
}

/// The message's episodes that are in `file` (all of them when the file
/// does not list its episode ids).
fn episodes_for_file(file: &EpisodeFileInfo, episodes: &[EpisodeInfo]) -> Vec<EpisodeInfo> {
    if file.episode_ids.is_empty() {
        return episodes.to_vec();
    }
    episodes
        .iter()
        .filter(|e| file.episode_ids.contains(&e.id))
        .cloned()
        .collect()
}
