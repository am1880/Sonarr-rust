//! Webhook payloads as sent by upstream `WebhookBase` (used by Notifiarr),
//! serialised the way upstream's `ToJson()` does: camelCase, `null`s
//! omitted, enums as camelCase strings except the event type.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Map, Value};

use crate::{
    ApplicationUpdateMessage, CustomFormatInfo, DeleteMediaFileReason, DownloadMessage,
    EpisodeDeleteMessage, EpisodeFileInfo, EpisodeInfo, GrabMessage, GrabbedReleaseSummary,
    HealthCheck, HealthCheckResult, ImageType, ImportCompleteMessage,
    ManualInteractionRequiredMessage, RenameMessage, SeriesAddMessage, SeriesDeleteMessage,
    SeriesInfo, SeriesType,
};

/// Instance-level values every payload carries (upstream config).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebhookContext {
    /// `InstanceName` from `config.xml` (default `"Sonarr"`).
    pub instance_name: String,
    /// `ApplicationUrl` from the general settings, when set.
    pub application_url: Option<String>,
}

/// Upstream `Language` ids by name (`Languages/Language.cs`).
const LANGUAGES: &[(i32, &str)] = &[
    (0, "Unknown"),
    (1, "English"),
    (2, "French"),
    (3, "Spanish"),
    (4, "German"),
    (5, "Italian"),
    (6, "Danish"),
    (7, "Dutch"),
    (8, "Japanese"),
    (9, "Icelandic"),
    (10, "Chinese"),
    (11, "Russian"),
    (12, "Polish"),
    (13, "Vietnamese"),
    (14, "Swedish"),
    (15, "Norwegian"),
    (16, "Finnish"),
    (17, "Turkish"),
    (18, "Portuguese"),
    (19, "Flemish"),
    (20, "Greek"),
    (21, "Korean"),
    (22, "Hungarian"),
    (23, "Hebrew"),
    (24, "Lithuanian"),
    (25, "Czech"),
    (26, "Arabic"),
    (27, "Hindi"),
    (28, "Bulgarian"),
    (29, "Malayalam"),
    (30, "Ukrainian"),
    (31, "Slovak"),
    (32, "Thai"),
    (33, "Portuguese (Brazil)"),
    (34, "Spanish (Latino)"),
    (35, "Romanian"),
    (36, "Latvian"),
    (37, "Persian"),
    (38, "Catalan"),
    (39, "Croatian"),
    (40, "Serbian"),
    (41, "Bosnian"),
    (42, "Estonian"),
    (43, "Tamil"),
    (44, "Indonesian"),
    (45, "Macedonian"),
    (46, "Slovenian"),
    (47, "Azerbaijani"),
    (48, "Uzbek"),
    (49, "Malay"),
    (50, "Urdu"),
    (51, "Romansh"),
    (52, "Georgian"),
    (53, "Irish"),
    (-2, "Original"),
];

/// A `Language` object (`{"id": .., "name": ..}`) from its name.
fn language(name: &str) -> Value {
    let id = LANGUAGES
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name))
        .map(|(id, _)| *id)
        .unwrap_or(0);
    json!({ "id": id, "name": name })
}

fn languages(names: &[String]) -> Value {
    Value::Array(names.iter().map(|n| language(n)).collect())
}

/// Builds a JSON object, dropping `null` values (Newtonsoft
/// `NullValueHandling.Ignore`).
fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    for (k, v) in entries {
        if !v.is_null() {
            map.insert(k.to_string(), v);
        }
    }
    Value::Object(map)
}

fn opt_str(s: Option<&str>) -> Value {
    s.map_or(Value::Null, |s| Value::String(s.to_string()))
}

fn date(d: Option<&DateTime<Utc>>) -> Value {
    d.map_or(Value::Null, |d| {
        Value::String(d.to_rfc3339_opts(SecondsFormat::AutoSi, true))
    })
}

fn series_type(t: SeriesType) -> &'static str {
    match t {
        SeriesType::Standard => "standard",
        SeriesType::Daily => "daily",
        SeriesType::Anime => "anime",
    }
}

fn cover_type(t: ImageType) -> &'static str {
    match t {
        ImageType::Unknown => "unknown",
        ImageType::Poster => "poster",
        ImageType::Banner => "banner",
        ImageType::Fanart => "fanart",
        ImageType::Screenshot => "screenshot",
        ImageType::Headshot => "headshot",
        ImageType::Clearlogo => "clearlogo",
    }
}

/// `WebhookSeries`.
pub(crate) fn series(s: &SeriesInfo) -> Value {
    let mut tags: Vec<&String> = s.tags.iter().filter(|t| !t.trim().is_empty()).collect();
    tags.sort();
    object(vec![
        ("id", json!(s.id)),
        ("title", json!(s.title)),
        ("titleSlug", json!(s.title_slug)),
        ("path", json!(s.path)),
        ("tvdbId", json!(s.tvdb_id)),
        ("tvMazeId", json!(s.tv_maze_id)),
        ("tmdbId", json!(s.tmdb_id)),
        ("imdbId", opt_str(s.imdb_id.as_deref())),
        ("malIds", json!(s.mal_ids)),
        ("aniListIds", json!(s.ani_list_ids)),
        ("type", json!(series_type(s.series_type))),
        ("year", json!(s.year)),
        ("genres", json!(s.genres)),
        (
            "images",
            Value::Array(
                s.images
                    .iter()
                    .map(|i| {
                        object(vec![
                            ("coverType", json!(cover_type(i.cover_type))),
                            ("url", opt_str(i.url.as_deref())),
                            ("remoteUrl", opt_str(i.remote_url.as_deref())),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("tags", json!(tags)),
        (
            "originalLanguage",
            s.original_language.as_deref().map_or(Value::Null, language),
        ),
        ("originalCountry", opt_str(s.original_country.as_deref())),
    ])
}

/// `WebhookEpisode`.
pub(crate) fn episode(e: &EpisodeInfo) -> Value {
    object(vec![
        ("id", json!(e.id)),
        ("episodeNumber", json!(e.episode_number)),
        ("seasonNumber", json!(e.season_number)),
        ("title", json!(e.title)),
        ("overview", opt_str(e.overview.as_deref())),
        ("airDate", opt_str(e.air_date.as_deref())),
        ("airDateUtc", date(e.air_date_utc.as_ref())),
        ("seriesId", json!(e.series_id)),
        ("tvdbId", json!(e.tvdb_id)),
        ("finaleType", opt_str(e.finale_type.as_deref())),
    ])
}

fn episodes(list: &[EpisodeInfo]) -> Value {
    Value::Array(list.iter().map(episode).collect())
}

fn combine_path(dir: &str, relative: &str) -> String {
    if dir.is_empty() {
        return relative.to_string();
    }
    let sep = if dir.contains('\\') && !dir.contains('/') {
        '\\'
    } else {
        '/'
    };
    format!("{}{sep}{relative}", dir.trim_end_matches(['/', '\\']))
}

/// `WebhookEpisodeFile` entries; `extra` adds/overrides fields.
pub(crate) fn episode_file_entries(
    f: &EpisodeFileInfo,
    series_path: &str,
) -> Vec<(&'static str, Value)> {
    let path = if f.path.is_empty() {
        combine_path(series_path, &f.relative_path)
    } else {
        f.path.clone()
    };
    let media_info = f.media_info.as_ref().map_or(Value::Null, |m| {
        object(vec![
            ("audioChannels", json!(m.audio_channels)),
            ("audioCodec", opt_str(m.audio_codec.as_deref())),
            ("audioLanguages", json!(m.audio_languages)),
            ("height", json!(m.height)),
            ("width", json!(m.width)),
            ("subtitles", json!(m.subtitles)),
            ("videoCodec", opt_str(m.video_codec.as_deref())),
            (
                "videoDynamicRange",
                opt_str(m.video_dynamic_range.as_deref()),
            ),
            (
                "videoDynamicRangeType",
                opt_str(m.video_dynamic_range_type.as_deref()),
            ),
        ])
    });
    vec![
        ("id", json!(f.id)),
        ("relativePath", json!(f.relative_path)),
        ("path", json!(path)),
        ("quality", json!(f.quality.name)),
        ("qualityVersion", json!(f.quality.version)),
        ("releaseGroup", opt_str(f.release_group.as_deref())),
        ("sceneName", opt_str(f.scene_name.as_deref())),
        ("size", json!(f.size)),
        (
            "dateAdded",
            match f.date_added.as_ref() {
                Some(d) => date(Some(d)),
                None => json!("0001-01-01T00:00:00Z"),
            },
        ),
        ("languages", languages(&f.languages)),
        ("mediaInfo", media_info),
    ]
}

fn episode_file(f: &EpisodeFileInfo, series_path: &str) -> Value {
    object(episode_file_entries(f, series_path))
}

fn custom_format_info(formats: &[CustomFormatInfo], score: i32) -> Value {
    json!({
        "customFormats": formats
            .iter()
            .map(|c| json!({ "id": c.id, "name": c.name }))
            .collect::<Vec<_>>(),
        "customFormatScore": score,
    })
}

/// `WebhookGrabbedRelease`. Without a release upstream falls back to the
/// episode file's indexer flags / release type, which `EpisodeFileInfo`
/// does not carry, so those are empty / `unknown` here.
fn grabbed_release(release: Option<&GrabbedReleaseSummary>, with_file_fallback: bool) -> Value {
    match release {
        Some(r) => object(vec![
            ("releaseTitle", json!(r.release_title)),
            ("indexer", json!(r.indexer)),
            ("size", r.size.map_or(Value::Null, |s| json!(s))),
            ("indexerFlags", json!(r.indexer_flags)),
            (
                "releaseType",
                json!(r.release_type.as_deref().unwrap_or("unknown")),
            ),
        ]),
        None if with_file_fallback => json!({ "indexerFlags": [], "releaseType": "unknown" }),
        None => json!({ "releaseType": "unknown" }),
    }
}

fn base(event_type: &str, ctx: &WebhookContext, with_url: bool) -> Vec<(&'static str, Value)> {
    vec![
        ("eventType", json!(event_type)),
        ("instanceName", json!(ctx.instance_name)),
        (
            "applicationUrl",
            if with_url {
                opt_str(ctx.application_url.as_deref())
            } else {
                Value::Null
            },
        ),
    ]
}

/// `BuildOnGrabPayload`.
pub fn grab(m: &GrabMessage, ctx: &WebhookContext) -> Value {
    let r = &m.release;
    let mut e = base("Grab", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("episodes", episodes(&m.episodes)),
        (
            "release",
            object(vec![
                ("quality", json!(m.quality.name)),
                ("qualityVersion", json!(m.quality.version)),
                ("releaseGroup", opt_str(r.release_group.as_deref())),
                ("releaseTitle", json!(r.release_title)),
                ("indexer", json!(r.indexer)),
                ("size", json!(r.size)),
                ("customFormatScore", json!(r.custom_format_score)),
                (
                    "customFormats",
                    json!(r.custom_formats.iter().map(|c| &c.name).collect::<Vec<_>>()),
                ),
                ("languages", languages(&r.languages)),
                ("indexerFlags", json!(r.indexer_flags)),
            ]),
        ),
        (
            "downloadClient",
            opt_str(m.download_client.as_ref().map(|d| d.name.as_str())),
        ),
        (
            "downloadClientType",
            opt_str(m.download_client.as_ref().map(|d| d.type_name.as_str())),
        ),
        ("downloadId", opt_str(m.download_id.as_deref())),
        (
            "customFormatInfo",
            custom_format_info(&r.custom_formats, r.custom_format_score),
        ),
    ]);
    object(e)
}

/// `BuildOnDownloadPayload`.
pub fn download(m: &DownloadMessage, ctx: &WebhookContext) -> Value {
    let mut file = episode_file_entries(&m.episode_file, &m.series.path);
    file.push((
        "sourcePath",
        opt_str(
            m.source_path
                .as_deref()
                .or(m.episode_file.source_path.as_deref()),
        ),
    ));

    let mut e = base("Download", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("episodes", episodes(&m.episodes)),
        ("episodeFile", object(file)),
        ("release", grabbed_release(m.release.as_ref(), true)),
        ("isUpgrade", json!(m.is_upgrade())),
        (
            "downloadClient",
            opt_str(m.download_client.as_ref().map(|d| d.name.as_str())),
        ),
        (
            "downloadClientType",
            opt_str(m.download_client.as_ref().map(|d| d.type_name.as_str())),
        ),
        ("downloadId", opt_str(m.download_id.as_deref())),
        (
            "customFormatInfo",
            custom_format_info(&m.custom_formats, m.custom_format_score),
        ),
    ]);
    if m.is_upgrade() {
        let deleted: Vec<Value> = m
            .old_files
            .iter()
            .map(|f| {
                let mut entries = episode_file_entries(f, &m.series.path);
                entries.push(("recycleBinPath", opt_str(f.recycle_bin_path.as_deref())));
                object(entries)
            })
            .collect();
        e.push(("deletedFiles", Value::Array(deleted)));
    }
    object(e)
}

/// `BuildOnImportCompletePayload`.
pub fn import_complete(m: &ImportCompleteMessage, ctx: &WebhookContext) -> Value {
    let files: Vec<Value> = m
        .episode_files
        .iter()
        .map(|f| episode_file(f, &m.series.path))
        .collect();
    let mut e = base("Download", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("episodes", episodes(&m.episodes)),
        ("fileCount", json!(files.len())),
        ("episodeFiles", Value::Array(files)),
        (
            "downloadClient",
            opt_str(m.download_client.as_ref().map(|d| d.name.as_str())),
        ),
        (
            "downloadClientType",
            opt_str(m.download_client.as_ref().map(|d| d.type_name.as_str())),
        ),
        ("downloadId", opt_str(m.download_id.as_deref())),
        ("release", grabbed_release(m.release.as_ref(), true)),
        ("sourcePath", opt_str(m.source_path.as_deref())),
        ("destinationPath", opt_str(m.destination_path.as_deref())),
    ]);
    object(e)
}

fn delete_reason(r: DeleteMediaFileReason) -> &'static str {
    match r {
        DeleteMediaFileReason::MissingFromDisk => "missingFromDisk",
        DeleteMediaFileReason::Manual => "manual",
        DeleteMediaFileReason::Upgrade => "upgrade",
        DeleteMediaFileReason::NoLinkedEpisodes => "noLinkedEpisodes",
        DeleteMediaFileReason::ManualOverride => "manualOverride",
    }
}

/// `BuildOnEpisodeFileDelete`.
pub fn episode_file_delete(m: &EpisodeDeleteMessage, ctx: &WebhookContext) -> Value {
    let mut e = base("EpisodeFileDelete", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("episodes", episodes(&m.episodes)),
        ("episodeFile", episode_file(&m.episode_file, &m.series.path)),
        ("deleteReason", json!(delete_reason(m.reason))),
    ]);
    object(e)
}

/// `BuildOnSeriesAdd`.
pub fn series_add(m: &SeriesAddMessage, ctx: &WebhookContext) -> Value {
    let mut e = base("SeriesAdd", ctx, true);
    e.push(("series", series(&m.series)));
    object(e)
}

/// `BuildOnSeriesDelete`.
pub fn series_delete(m: &SeriesDeleteMessage, ctx: &WebhookContext) -> Value {
    let mut e = base("SeriesDelete", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("deletedFiles", json!(m.deleted_files)),
    ]);
    object(e)
}

/// `BuildOnRenamePayload`.
pub fn rename(m: &RenameMessage, ctx: &WebhookContext) -> Value {
    let files: Vec<Value> = m
        .renamed_files
        .iter()
        .map(|r| {
            let mut entries = episode_file_entries(&r.episode_file, &m.series.path);
            entries.push(("previousRelativePath", json!(r.previous_relative_path)));
            entries.push(("previousPath", json!(r.previous_path)));
            object(entries)
        })
        .collect();
    let mut e = base("Rename", ctx, true);
    e.extend([
        ("series", series(&m.series)),
        ("renamedEpisodeFiles", Value::Array(files)),
    ]);
    object(e)
}

fn health_level(r: HealthCheckResult) -> &'static str {
    match r {
        HealthCheckResult::Ok => "ok",
        HealthCheckResult::Notice => "notice",
        HealthCheckResult::Warning => "warning",
        HealthCheckResult::Error => "error",
    }
}

fn health_payload(event: &str, c: &HealthCheck, ctx: &WebhookContext) -> Value {
    let mut e = base(event, ctx, false);
    e.extend([
        ("level", json!(health_level(c.kind))),
        ("message", json!(c.message)),
        ("type", json!(c.source)),
        ("wikiUrl", opt_str(c.wiki_url.as_deref())),
    ]);
    object(e)
}

/// `BuildHealthPayload`.
pub fn health(c: &HealthCheck, ctx: &WebhookContext) -> Value {
    health_payload("Health", c, ctx)
}

/// `BuildHealthRestoredPayload`.
pub fn health_restored(c: &HealthCheck, ctx: &WebhookContext) -> Value {
    health_payload("HealthRestored", c, ctx)
}

/// `BuildApplicationUpdatePayload`.
pub fn application_update(m: &ApplicationUpdateMessage, ctx: &WebhookContext) -> Value {
    let mut e = base("ApplicationUpdate", ctx, false);
    e.extend([
        ("message", json!(m.message)),
        ("previousVersion", json!(m.previous_version)),
        ("newVersion", json!(m.new_version)),
    ]);
    object(e)
}

/// `BuildManualInteractionRequiredPayload`.
pub fn manual_interaction_required(
    m: &ManualInteractionRequiredMessage,
    ctx: &WebhookContext,
) -> Value {
    let mut e = base("ManualInteractionRequired", ctx, true);
    e.extend([
        ("series", m.series.as_ref().map_or(Value::Null, series)),
        ("episodes", episodes(&m.episodes)),
        (
            "downloadInfo",
            object(vec![
                (
                    "quality",
                    opt_str(m.quality.as_ref().map(|q| q.name.as_str())),
                ),
                (
                    "qualityVersion",
                    json!(m.quality.as_ref().map_or(0, |q| q.version)),
                ),
                ("title", json!(m.download_title)),
                ("size", json!(m.download_size)),
            ]),
        ),
        (
            "downloadClient",
            opt_str(m.download_client.as_ref().map(|d| d.name.as_str())),
        ),
        (
            "downloadClientType",
            opt_str(m.download_client.as_ref().map(|d| d.type_name.as_str())),
        ),
        ("downloadId", opt_str(m.download_id.as_deref())),
        ("downloadStatus", json!(m.download_status)),
        (
            "downloadStatusMessages",
            Value::Array(
                m.download_status_messages
                    .iter()
                    .map(|s| json!({ "title": s.title, "messages": s.messages }))
                    .collect(),
            ),
        ),
        (
            "customFormatInfo",
            custom_format_info(&m.custom_formats, m.custom_format_score),
        ),
        ("release", grabbed_release(m.release.as_ref(), false)),
    ]);
    object(e)
}

/// `BuildTestPayload`.
pub fn test(ctx: &WebhookContext) -> Value {
    let mut e = base("Test", ctx, true);
    e.extend([
        (
            "series",
            json!({
                "id": 1,
                "title": "Test Title",
                "path": "C:\\testpath",
                "tvdbId": 1234,
                "tvMazeId": 0,
                "tmdbId": 0,
                "type": "standard",
                "year": 0,
                "tags": ["test-tag"],
            }),
        ),
        (
            "episodes",
            json!([{
                "id": 123,
                "episodeNumber": 1,
                "seasonNumber": 1,
                "title": "Test title",
                "seriesId": 0,
                "tvdbId": 0,
            }]),
        ),
    ]);
    object(e)
}
