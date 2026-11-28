//! The implementation catalogue of every provider kind, in one shape
//! (what upstream's `SetProviderCharacteristics` copies onto a definition),
//! plus the metadata consumers, which have no provider crate yet.

use chrono::TimeDelta;
use serde_json::{json, Value};

use super::fields::ProviderField;
use crate::models::DownloadProtocol;

/// Upstream `ProviderMessageType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProviderMessageKind {
    #[default]
    Info,
    Warning,
    Error,
}

/// Upstream `ProviderMessage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderMessageInfo {
    pub message: String,
    pub kind: ProviderMessageKind,
}

/// Upstream `INotification.SupportsOn*` and `Link`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NotificationSupports {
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
    pub on_health_restored: bool,
    pub on_application_update: bool,
    pub on_manual_interaction_required: bool,
}

/// One implementation of a provider kind.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplementationInfo {
    /// Upstream class name, stored in `Implementation`.
    pub implementation: String,
    /// Upstream provider `Name` (`implementationName`).
    pub name: String,
    pub config_contract: String,
    pub message: Option<ProviderMessageInfo>,
    /// Indexers and download clients.
    pub protocol: DownloadProtocol,
    pub supports_rss: bool,
    pub supports_search: bool,
    /// Notifications: upstream `Link`.
    pub link: Option<String>,
    pub notification: NotificationSupports,
    /// Import lists: upstream `ImportListType` value and
    /// `MinRefreshInterval`.
    pub list_type: i32,
    pub min_refresh_interval: TimeDelta,
}

impl ImplementationInfo {
    fn base(implementation: &str, name: &str, config_contract: &str) -> Self {
        Self {
            implementation: implementation.to_string(),
            name: name.to_string(),
            config_contract: config_contract.to_string(),
            message: None,
            protocol: DownloadProtocol::Unknown,
            supports_rss: false,
            supports_search: false,
            link: None,
            notification: NotificationSupports::default(),
            list_type: 0,
            min_refresh_interval: TimeDelta::zero(),
        }
    }
}

/// `https://wiki.servarr.com/sonarr/supported#<implementation lower-case>`
/// (upstream `ProviderResourceMapper.ToResource`).
pub fn info_link(implementation: &str) -> String {
    format!(
        "https://wiki.servarr.com/sonarr/supported#{}",
        implementation.to_lowercase()
    )
}

fn protocol(value: i32) -> DownloadProtocol {
    DownloadProtocol::from_i32(value).unwrap_or_default()
}

/// Indexer implementations.
pub fn indexer_implementations() -> Vec<ImplementationInfo> {
    sonarr_indexers::implementations()
        .iter()
        .map(|i| ImplementationInfo {
            protocol: protocol(i.protocol as i32),
            supports_rss: i.supports_rss,
            supports_search: i.supports_search,
            ..ImplementationInfo::base(i.implementation, i.name, i.config_contract)
        })
        .collect()
}

/// Download client implementations.
pub fn download_client_implementations() -> Vec<ImplementationInfo> {
    sonarr_download::implementations()
        .iter()
        .map(|i| ImplementationInfo {
            protocol: protocol(i.protocol as i32),
            message: download_client_message(i.implementation),
            ..ImplementationInfo::base(i.implementation, i.name, i.config_contract)
        })
        .collect()
}

/// The `Message` overrides of upstream's download clients (`RTorrent`,
/// `Flood`, `TorrentDownloadStation`, `UsenetDownloadStation`), with
/// `{appName}` resolved as upstream's localisation does.
fn download_client_message(implementation: &str) -> Option<ProviderMessageInfo> {
    let (message, kind) = match implementation {
        "RTorrent" => (
            "rTorrent will not pause torrents when they meet the seed criteria. Sonarr will handle automatic removal of torrents based on the current seed criteria in Settings->Indexers only when Remove Completed is enabled.  After importing it will also set sonarr_imported as an rTorrent view, which can be used in rTorrent scripts to customize behavior.",
            ProviderMessageKind::Info,
        ),
        "Flood" => (
            "Sonarr will handle automatic removal of torrents based on the current seed criteria in Settings -> Indexers",
            ProviderMessageKind::Info,
        ),
        "TorrentDownloadStation" | "UsenetDownloadStation" => (
            "Sonarr is unable to connect to Download Station if 2-Factor Authentication is enabled on your DSM account",
            ProviderMessageKind::Warning,
        ),
        _ => return None,
    };
    Some(ProviderMessageInfo {
        message: message.to_string(),
        kind,
    })
}

/// Notification implementations.
pub fn notification_implementations() -> Vec<ImplementationInfo> {
    sonarr_notify::implementations()
        .iter()
        .map(|i| ImplementationInfo {
            message: i.message.as_ref().map(|m| ProviderMessageInfo {
                message: m.message.to_string(),
                kind: match m.message_type {
                    "warning" => ProviderMessageKind::Warning,
                    "error" => ProviderMessageKind::Error,
                    _ => ProviderMessageKind::Info,
                },
            }),
            link: i.link.map(str::to_string),
            notification: NotificationSupports {
                on_grab: i.supports_on_grab,
                on_download: i.supports_on_download,
                on_upgrade: i.supports_on_upgrade,
                on_import_complete: i.supports_on_import_complete,
                on_rename: i.supports_on_rename,
                on_series_add: i.supports_on_series_add,
                on_series_delete: i.supports_on_series_delete,
                on_episode_file_delete: i.supports_on_episode_file_delete,
                on_episode_file_delete_for_upgrade: i.supports_on_episode_file_delete_for_upgrade,
                on_health_issue: i.supports_on_health_issue,
                on_health_restored: i.supports_on_health_restored,
                on_application_update: i.supports_on_application_update,
                on_manual_interaction_required: i.supports_on_manual_interaction_required,
            },
            ..ImplementationInfo::base(i.implementation, i.name, i.config_contract)
        })
        .collect()
}

/// Import list implementations (`services::import_lists`).
pub fn import_list_implementations() -> Vec<ImplementationInfo> {
    crate::services::import_lists::implementations()
        .iter()
        .map(|d| ImplementationInfo {
            list_type: d.list_type as i32,
            min_refresh_interval: d.min_refresh_interval,
            ..ImplementationInfo::base(d.implementation, d.name, d.config_contract)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Metadata consumers (upstream `Extras/Metadata/Consumers/*`)
// ---------------------------------------------------------------------------

struct MetadataFieldDef {
    property: &'static str,
    label: &'static str,
    help_text: &'static str,
    section: &'static str,
    default: bool,
    hidden: bool,
}

struct MetadataDef {
    implementation: &'static str,
    name: &'static str,
    config_contract: &'static str,
    fields: &'static [MetadataFieldDef],
}

const fn mf(
    property: &'static str,
    label: &'static str,
    help_text: &'static str,
    section: &'static str,
    default: bool,
) -> MetadataFieldDef {
    MetadataFieldDef {
        property,
        label,
        help_text,
        section,
        default,
        hidden: false,
    }
}

const META: &str = "metadata";
const IMAGE: &str = "image";

/// Upstream v4's metadata consumers in its container's order (by class
/// name, descending): the order of the default definitions a new database
/// gets (Xbmc id 1, Wdtv 2, Roksbox 3, Plex 4, Kometa 5), and so the order
/// enabled consumers run in (Roksbox and WDTV both write `<episode>.xml`;
/// the later one wins) and existing files are claimed in.
pub(crate) const METADATA_CONTAINER_ORDER: &[&str] = &[
    "XbmcMetadata",
    "WdtvMetadata",
    "RoksboxMetadata",
    "PlexMetadata",
    "KometaMetadata",
];

/// Upstream's metadata consumers.
const METADATA: &[MetadataDef] = &[
    MetadataDef {
        implementation: "KometaMetadata",
        name: "Kometa",
        config_contract: "KometaMetadataSettings",
        fields: &[MetadataFieldDef {
            property: "deprecated",
            label: "Deprecated",
            help_text: "",
            section: IMAGE,
            default: true,
            hidden: true,
        }],
    },
    MetadataDef {
        implementation: "PlexMetadata",
        name: "Plex",
        config_contract: "PlexMetadataSettings",
        fields: &[
            mf(
                "seriesPlexMatchFile",
                "Series Plex Match File",
                "Creates a .plexmatch file in the series folder",
                META,
                true,
            ),
            mf(
                "episodeMappings",
                "Episode Mappings",
                "Include episode mappings for all files in .plexmatch file",
                META,
                false,
            ),
        ],
    },
    MetadataDef {
        implementation: "RoksboxMetadata",
        name: "Roksbox",
        config_contract: "RoksboxMetadataSettings",
        fields: &[
            mf("episodeMetadata", "Episode Metadata", "Season##\\filename.xml", META, true),
            mf("seriesImages", "Series Images", "Series Title.jpg", IMAGE, true),
            mf("seasonImages", "Season Images", "Season ##.jpg", IMAGE, true),
            mf("episodeImages", "Episode Images", "Season##\\filename.jpg", IMAGE, true),
        ],
    },
    MetadataDef {
        implementation: "WdtvMetadata",
        name: "WDTV",
        config_contract: "WdtvMetadataSettings",
        fields: &[
            mf("episodeMetadata", "Episode Metadata", "Season##\\filename.xml", META, true),
            mf("seriesImages", "Series Images", "folder.jpg", IMAGE, true),
            mf("seasonImages", "Season Images", "Season##\\folder.jpg", IMAGE, true),
            mf(
                "episodeImages",
                "Episode Images",
                "Season##\\filename.metathumb",
                IMAGE,
                true,
            ),
        ],
    },
    MetadataDef {
        implementation: "XbmcMetadata",
        name: "Kodi (XBMC) / Emby",
        config_contract: "XbmcMetadataSettings",
        fields: &[
            mf(
                "seriesMetadata",
                "Series Metadata",
                "tvshow.nfo with full series metadata",
                META,
                true,
            ),
            mf(
                "seriesMetadataEpisodeGuide",
                "Series Metadata Episode Guide",
                "Include JSON formatted episode guide element in tvshow.nfo (Requires 'Series Metadata')",
                META,
                false,
            ),
            mf(
                "seriesMetadataUrl",
                "Series Metadata URL",
                "Include TheTVDB show URL in tvshow.nfo (can be combined with 'Series Metadata')",
                META,
                false,
            ),
            mf("episodeMetadata", "Episode Metadata", "<filename>.nfo", META, true),
            mf(
                "episodeImageThumb",
                "Episode Metadata Image Thumbs",
                "Include image thumb tags in <filename>.nfo (Requires 'Episode Metadata')",
                IMAGE,
                false,
            ),
            mf("seriesImages", "Series Images", "fanart.jpg, poster.jpg, banner.jpg", IMAGE, true),
            mf(
                "seasonImages",
                "Season Images",
                "season##-poster.jpg, season##-banner.jpg, season-specials-poster.jpg, season-specials-banner.jpg",
                IMAGE,
                true,
            ),
            mf("episodeImages", "Episode Images", "<filename>-thumb.jpg", IMAGE, true),
        ],
    },
];

fn metadata_def(implementation: &str) -> Option<&'static MetadataDef> {
    METADATA
        .iter()
        .find(|d| d.implementation.eq_ignore_ascii_case(implementation))
}

/// Metadata consumer implementations, in [`METADATA_CONTAINER_ORDER`].
pub fn metadata_implementations() -> Vec<ImplementationInfo> {
    METADATA_CONTAINER_ORDER
        .iter()
        .filter_map(|i| metadata_def(i))
        .map(|d| {
            let mut info = ImplementationInfo::base(d.implementation, d.name, d.config_contract);
            if d.implementation == "KometaMetadata" {
                info.message = Some(ProviderMessageInfo {
                    message: "Kometa files will no longer be created, support will be removed completely in v5".into(),
                    kind: ProviderMessageKind::Warning,
                });
            }
            info
        })
        .collect()
}

/// Default settings of a metadata consumer.
pub fn metadata_default_settings(implementation: &str) -> Option<Value> {
    let def = metadata_def(implementation)?;
    let mut map = serde_json::Map::new();
    for f in def.fields {
        map.insert(f.property.to_string(), Value::Bool(f.default));
    }
    Some(Value::Object(map))
}

/// The settings fields of a metadata consumer, with default values.
pub fn metadata_schema(implementation: &str) -> Vec<ProviderField> {
    let Some(def) = metadata_def(implementation) else {
        return Vec::new();
    };
    def.fields
        .iter()
        .enumerate()
        .map(|(i, f)| ProviderField {
            order: i32::try_from(i).unwrap_or(i32::MAX),
            name: f.property.to_string(),
            label: Some(f.label.to_string()),
            unit: None,
            help_text: (!f.help_text.is_empty()).then(|| f.help_text.to_string()),
            help_text_warning: None,
            help_link: None,
            value: json!(f.default),
            field_type: "checkbox".to_string(),
            // `Advanced = true` in upstream's `XbmcMetadataSettings` (the
            // only consumer with these fields).
            advanced: matches!(
                f.property,
                "seriesMetadataEpisodeGuide" | "seriesMetadataUrl" | "episodeImageThumb"
            ),
            select_options: None,
            select_options_provider_action: None,
            section: Some(f.section.to_string()),
            hidden: f.hidden.then(|| "hidden".to_string()),
            privacy: "normal".to_string(),
            placeholder: None,
            is_float: false,
        })
        .collect()
}
