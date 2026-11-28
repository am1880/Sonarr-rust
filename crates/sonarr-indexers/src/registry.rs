//! Provider registry for the app layer: construction by the implementation
//! name upstream stores in `Indexers.Implementation`, the implementation
//! catalogue, default settings and default definitions / presets (upstream
//! `IndexerFactory`, `IndexerBase.DefaultDefinitions`,
//! `Newznab.DefaultDefinitions`).

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::broadcasthenet::{BroadcastheNet, BroadcastheNetSettings};
use crate::common::{HttpIndexerBase, RateLimitService, ValidationResult};
use crate::fanzub::{Fanzub, FanzubSettings};
use crate::filelist::{FileList, FileListSettings};
use crate::hdbits::{HdBits, HdBitsSettings};
use crate::iptorrents::{IPTorrents, IPTorrentsSettings};
use crate::newznab::{fail_downloads, Newznab, NewznabCapabilitiesProvider, NewznabSettings};
use crate::nyaa::{Nyaa, NyaaSettings};
use crate::torrent_rss::{TorrentRssIndexer, TorrentRssIndexerSettings, TorrentRssParserFactory};
use crate::torrentleech::{Torrentleech, TorrentleechSettings};
use crate::torznab::{Torznab, TorznabSettings};
use crate::{DownloadProtocol, Indexer, IndexerDefinition, IndexerError};

/// Caches shared by all indexer instances. Create one per application and
/// pass it to every [`create_indexer`] call, so capabilities and detected
/// feed formats are cached and rate limits hold across instances.
#[derive(Clone)]
pub struct SharedState {
    /// Newznab / Torznab `t=caps` cache (upstream
    /// `NewznabCapabilitiesProvider`).
    pub capabilities: Arc<NewznabCapabilitiesProvider>,
    /// Torrent RSS feed format detection cache (upstream
    /// `TorrentRssParserFactory`).
    pub torrent_rss_parsers: Arc<TorrentRssParserFactory>,
    /// Per-indexer request timings (upstream `RateLimitService`).
    pub rate_limits: Arc<RateLimitService>,
}

impl SharedState {
    /// Shared state whose caches fetch with `client`.
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            capabilities: Arc::new(NewznabCapabilitiesProvider::new(client.clone())),
            torrent_rss_parsers: Arc::new(TorrentRssParserFactory::with_client(client)),
            rate_limits: Arc::new(RateLimitService::new()),
        }
    }
}

impl std::fmt::Debug for SharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedState").finish_non_exhaustive()
    }
}

/// An indexer implementation (what upstream's `/api/v3/indexer/schema`
/// reports per provider).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImplementationInfo {
    /// `Indexers.Implementation` (upstream class name), e.g. `"Newznab"`.
    pub implementation: &'static str,
    /// Upstream `IIndexer.Name`, e.g. `"Torrent RSS Feed"`
    /// (`implementationName` on the wire).
    pub name: &'static str,
    pub protocol: DownloadProtocol,
    /// `Indexers.ConfigContract`, e.g. `"NewznabSettings"`.
    pub config_contract: &'static str,
    /// `https://wiki.servarr.com/sonarr/supported#<implementation>`.
    pub info_link: &'static str,
    pub supports_rss: bool,
    pub supports_search: bool,
    /// Upstream `DefaultFailDownloads`: applied to the settings of new
    /// definitions and presets.
    pub default_fail_downloads: &'static [i32],
}

const FAIL_DEFAULTS: &[i32] = &[
    fail_downloads::EXECUTABLES,
    fail_downloads::POTENTIALLY_DANGEROUS,
];

const IMPLEMENTATIONS: &[ImplementationInfo] = &[
    ImplementationInfo {
        implementation: "BroadcastheNet",
        name: "BroadcasTheNet",
        protocol: DownloadProtocol::Torrent,
        config_contract: "BroadcastheNetSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#broadcasthenet",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: &[],
    },
    ImplementationInfo {
        implementation: "Fanzub",
        name: "Fanzub",
        protocol: DownloadProtocol::Usenet,
        config_contract: "FanzubSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#fanzub",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: FAIL_DEFAULTS,
    },
    ImplementationInfo {
        implementation: "FileList",
        name: "FileList",
        protocol: DownloadProtocol::Torrent,
        config_contract: "FileListSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#filelist",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: &[],
    },
    ImplementationInfo {
        implementation: "HDBits",
        name: "HDBits",
        protocol: DownloadProtocol::Torrent,
        config_contract: "HDBitsSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#hdbits",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: &[],
    },
    ImplementationInfo {
        implementation: "IPTorrents",
        name: "IP Torrents",
        protocol: DownloadProtocol::Torrent,
        config_contract: "IPTorrentsSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#iptorrents",
        supports_rss: true,
        supports_search: false,
        default_fail_downloads: &[],
    },
    ImplementationInfo {
        implementation: "Newznab",
        name: "Newznab",
        protocol: DownloadProtocol::Usenet,
        config_contract: "NewznabSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#newznab",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: FAIL_DEFAULTS,
    },
    ImplementationInfo {
        implementation: "Nyaa",
        name: "Nyaa",
        protocol: DownloadProtocol::Torrent,
        config_contract: "NyaaSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#nyaa",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: FAIL_DEFAULTS,
    },
    ImplementationInfo {
        implementation: "TorrentRssIndexer",
        name: "Torrent RSS Feed",
        protocol: DownloadProtocol::Torrent,
        config_contract: "TorrentRssIndexerSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#torrentrssindexer",
        supports_rss: true,
        supports_search: false,
        default_fail_downloads: FAIL_DEFAULTS,
    },
    ImplementationInfo {
        implementation: "Torrentleech",
        name: "TorrentLeech",
        protocol: DownloadProtocol::Torrent,
        config_contract: "TorrentleechSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#torrentleech",
        supports_rss: true,
        supports_search: false,
        default_fail_downloads: &[],
    },
    ImplementationInfo {
        implementation: "Torznab",
        name: "Torznab",
        protocol: DownloadProtocol::Torrent,
        config_contract: "TorznabSettings",
        info_link: "https://wiki.servarr.com/sonarr/supported#torznab",
        supports_rss: true,
        supports_search: true,
        default_fail_downloads: FAIL_DEFAULTS,
    },
];

/// Every implementation, ordered by implementation name.
pub fn implementations() -> &'static [ImplementationInfo] {
    IMPLEMENTATIONS
}

/// The implementation stored as `implementation` (case-insensitive, like
/// upstream's provider lookup by type name).
pub fn implementation(implementation: &str) -> Option<&'static ImplementationInfo> {
    IMPLEMENTATIONS
        .iter()
        .find(|i| i.implementation.eq_ignore_ascii_case(implementation))
}

fn parse_settings<S: DeserializeOwned>(
    implementation: &str,
    settings: &Value,
) -> Result<S, IndexerError> {
    // Upstream stores `{}`-like objects; a missing / null settings column
    // means defaults.
    let settings = if settings.is_null() {
        &Value::Object(Default::default())
    } else {
        settings
    };
    S::deserialize(settings)
        .map_err(|e| IndexerError::Other(format!("Invalid {implementation} settings: {e}")))
}

/// Constructs the indexer stored with `implementation` and `settings_json`
/// (the `Indexers.Implementation` and `Indexers.Settings` columns). The
/// indexer shares `shared`'s caches and rate-limit timings.
///
/// Fails with [`IndexerError::Unsupported`] for an unknown implementation
/// and [`IndexerError::Other`] when the settings do not deserialise.
pub fn create_indexer(
    implementation: &str,
    definition: IndexerDefinition,
    settings_json: &Value,
    client: reqwest::Client,
    shared: &SharedState,
) -> Result<Box<dyn Indexer>, IndexerError> {
    let Some(info) = self::implementation(implementation) else {
        return Err(IndexerError::Unsupported(format!(
            "Unknown indexer implementation '{implementation}'"
        )));
    };
    let base = HttpIndexerBase::new(definition, client, info.protocol)
        .with_rate_limit_service(shared.rate_limits.clone());
    let name = info.implementation;
    let indexer: Box<dyn Indexer> = match name {
        "Newznab" => Box::new(Newznab::from_base(
            base,
            parse_settings::<NewznabSettings>(name, settings_json)?,
            shared.capabilities.clone(),
        )),
        "Torznab" => Box::new(Torznab::from_base(
            base,
            parse_settings::<TorznabSettings>(name, settings_json)?,
            shared.capabilities.clone(),
        )),
        "TorrentRssIndexer" => Box::new(TorrentRssIndexer::from_base(
            base,
            parse_settings::<TorrentRssIndexerSettings>(name, settings_json)?,
            shared.torrent_rss_parsers.clone(),
        )),
        "Nyaa" => Box::new(Nyaa::from_base(
            base,
            parse_settings::<NyaaSettings>(name, settings_json)?,
        )),
        "IPTorrents" => Box::new(IPTorrents::from_base(
            base,
            parse_settings::<IPTorrentsSettings>(name, settings_json)?,
        )),
        "Torrentleech" => Box::new(Torrentleech::from_base(
            base,
            parse_settings::<TorrentleechSettings>(name, settings_json)?,
        )),
        "Fanzub" => Box::new(Fanzub::from_base(
            base,
            parse_settings::<FanzubSettings>(name, settings_json)?,
        )),
        "BroadcastheNet" => Box::new(BroadcastheNet::from_base(
            base.with_rate_limit(crate::broadcasthenet::RATE_LIMIT),
            parse_settings::<BroadcastheNetSettings>(name, settings_json)?,
        )),
        "HDBits" => Box::new(HdBits::from_base(
            base,
            parse_settings::<HdBitsSettings>(name, settings_json)?,
        )),
        "FileList" => Box::new(FileList::from_base(
            base,
            parse_settings::<FileListSettings>(name, settings_json)?,
        )),
        other => {
            return Err(IndexerError::Unsupported(format!(
                "Unknown indexer implementation '{other}'"
            )))
        }
    };
    Ok(indexer)
}

fn with_fail_downloads<S: Serialize>(settings: &S, info: &ImplementationInfo) -> Option<Value> {
    let mut value = serde_json::to_value(settings).ok()?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "failDownloads".to_string(),
            Value::from(info.default_fail_downloads.to_vec()),
        );
    }
    Some(value)
}

/// Default settings and their validation for an implementation.
fn defaults(implementation: &str) -> Option<(Value, ValidationResult)> {
    let info = self::implementation(implementation)?;
    macro_rules! of {
        ($settings:ty) => {{
            let s = <$settings>::default();
            (with_fail_downloads(&s, info)?, s.validate())
        }};
    }
    Some(match info.implementation {
        "Newznab" => of!(NewznabSettings),
        "Torznab" => of!(TorznabSettings),
        "TorrentRssIndexer" => of!(TorrentRssIndexerSettings),
        "Nyaa" => of!(NyaaSettings),
        "IPTorrents" => of!(IPTorrentsSettings),
        "Torrentleech" => of!(TorrentleechSettings),
        "Fanzub" => of!(FanzubSettings),
        "BroadcastheNet" => of!(BroadcastheNetSettings),
        "HDBits" => of!(HdBitsSettings),
        "FileList" => of!(FileListSettings),
        _ => return None,
    })
}

/// Upstream's default settings JSON for a new indexer of `implementation`
/// (`new TSettings()` with the provider's `DefaultFailDownloads`).
pub fn default_settings(implementation: &str) -> Option<Value> {
    defaults(implementation).map(|(v, _)| v)
}

/// A ready-made indexer definition (upstream `DefaultDefinitions` entry).
#[derive(Debug, Clone, PartialEq)]
pub struct PresetDefinition {
    /// The definition name (`""` for the plain schema template of
    /// Newznab, which has presets instead).
    pub name: String,
    pub implementation: &'static str,
    pub enable_rss: bool,
    pub enable_automatic_search: bool,
    pub enable_interactive_search: bool,
    /// Settings JSON as stored in `Indexers.Settings`.
    pub settings: Value,
}

/// The schema template of `implementation` (upstream
/// `ProviderFactory.GetDefaultDefinitions` entry): upstream
/// `IndexerBase.DefaultDefinitions` names it after the implementation and
/// enables RSS / search when the default settings are valid; Newznab, whose
/// defaults are all presets, gets an empty, disabled template.
pub fn default_definition(implementation: &str) -> Option<PresetDefinition> {
    let info = self::implementation(implementation)?;
    let (settings, validation) = defaults(info.implementation)?;
    if info.implementation == "Newznab" {
        return Some(PresetDefinition {
            name: String::new(),
            implementation: info.implementation,
            enable_rss: false,
            enable_automatic_search: false,
            enable_interactive_search: false,
            settings,
        });
    }
    let valid = validation.is_valid();
    Some(PresetDefinition {
        name: info.implementation.to_string(),
        implementation: info.implementation,
        enable_rss: valid && info.supports_rss,
        enable_automatic_search: valid && info.supports_search,
        enable_interactive_search: valid && info.supports_search,
        settings,
    })
}

struct NewznabPreset {
    name: &'static str,
    url: &'static str,
    api_path: Option<&'static str>,
    categories: Option<&'static [i32]>,
    anime_categories: Option<&'static [i32]>,
}

const fn preset(name: &'static str, url: &'static str) -> NewznabPreset {
    NewznabPreset {
        name,
        url,
        api_path: None,
        categories: None,
        anime_categories: None,
    }
}

/// Upstream `Newznab.DefaultDefinitions`.
const NEWZNAB_PRESETS: &[NewznabPreset] = &[
    preset("DOGnzb", "https://api.dognzb.cr"),
    preset("DrunkenSlug", "https://drunkenslug.com"),
    preset("Nzb.life", "https://api.nzb.life"),
    preset("NZBCat", "https://nzb.cat"),
    NewznabPreset {
        categories: Some(&[5030, 5040, 5045]),
        ..preset("NZBFinder.ws", "https://nzbfinder.ws")
    },
    preset("NZBgeek", "https://api.nzbgeek.info"),
    preset("nzbplanet.net", "https://api.nzbplanet.net"),
    preset("SimplyNZBs", "https://simplynzbs.com"),
    NewznabPreset {
        api_path: Some("/api/v1/api"),
        ..preset("Tabula Rasa", "https://www.tabula-rasa.pw")
    },
    NewznabPreset {
        api_path: Some("/nabapi"),
        categories: Some(&[]),
        anime_categories: Some(&[5070]),
        ..preset("AnimeTosho Usenet", "https://feed.animetosho.org")
    },
];

/// The presets of `implementation` (upstream
/// `ProviderFactory.GetPresetDefinitions`): only Newznab has any. They are
/// disabled until the user adds an API key.
pub fn presets(implementation: &str) -> Vec<PresetDefinition> {
    let Some(info) = self::implementation(implementation) else {
        return Vec::new();
    };
    if info.implementation != "Newznab" {
        return Vec::new();
    }
    NEWZNAB_PRESETS
        .iter()
        .filter_map(|p| {
            let mut settings = NewznabSettings::new(p.url);
            if let Some(path) = p.api_path {
                settings.api_path = path.to_string();
            }
            if let Some(categories) = p.categories {
                settings.categories = categories.to_vec();
            }
            if let Some(categories) = p.anime_categories {
                settings.anime_categories = categories.to_vec();
            }
            Some(PresetDefinition {
                name: p.name.to_string(),
                implementation: info.implementation,
                enable_rss: false,
                enable_automatic_search: false,
                enable_interactive_search: false,
                settings: with_fail_downloads(&settings, info)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> reqwest::Client {
        reqwest::Client::new()
    }

    #[test]
    fn creates_every_implementation_from_empty_settings() {
        let shared = SharedState::new(client());
        for info in implementations() {
            let indexer = create_indexer(
                info.implementation,
                IndexerDefinition::new(7, "x"),
                &serde_json::json!({}),
                client(),
                &shared,
            )
            .unwrap_or_else(|e| panic!("{}: {e}", info.implementation));
            assert_eq!(indexer.implementation(), info.implementation);
            assert_eq!(indexer.name(), info.name);
            assert_eq!(indexer.protocol(), info.protocol);
            assert_eq!(indexer.supports_rss(), info.supports_rss);
            assert_eq!(indexer.supports_search(), info.supports_search);
            assert_eq!(indexer.definition().id, 7);
        }
    }

    #[test]
    fn rejects_unknown_implementations_and_bad_settings() {
        let shared = SharedState::new(client());
        let def = || IndexerDefinition::new(1, "x");
        assert!(matches!(
            create_indexer("Omgwtfnzbs", def(), &Value::Null, client(), &shared),
            Err(IndexerError::Unsupported(_))
        ));
        assert!(matches!(
            create_indexer(
                "Newznab",
                def(),
                &serde_json::json!({"categories": "nope"}),
                client(),
                &shared
            ),
            Err(IndexerError::Other(m)) if m.contains("Newznab")
        ));
        assert!(create_indexer("newznab", def(), &Value::Null, client(), &shared).is_ok());
    }

    #[test]
    fn creates_from_upstream_settings_json() {
        let shared = SharedState::new(client());
        let json = serde_json::json!({
            "baseUrl": "https://api.nzbgeek.info",
            "apiPath": "/api",
            "apiKey": "key",
            "categories": [5030, 5040],
            "animeCategories": [],
            "animeStandardFormatSearch": false,
            "additionalParameters": null,
            "multiLanguages": [],
            "failDownloads": [0, 1]
        });
        let indexer = create_indexer(
            "Newznab",
            IndexerDefinition::new(2, "Geek"),
            &json,
            client(),
            &shared,
        )
        .unwrap();
        assert!(indexer.validate().is_valid());
        assert_eq!(indexer.definition().name, "Geek");
    }

    #[test]
    fn default_settings_and_definitions() {
        let s = default_settings("Torznab").unwrap();
        assert_eq!(s["apiPath"], "/api");
        assert_eq!(s["minimumSeeders"], 1);
        assert_eq!(s["failDownloads"], serde_json::json!([0, 1]));
        assert_eq!(
            default_settings("HDBits").unwrap()["failDownloads"],
            serde_json::json!([])
        );

        let fanzub = default_definition("Fanzub").unwrap();
        assert_eq!(fanzub.name, "Fanzub");
        assert!(fanzub.enable_rss && fanzub.enable_automatic_search);
        let btn = default_definition("BroadcastheNet").unwrap();
        assert!(!btn.enable_rss, "api key is required");
        let iptorrents = default_definition("IPTorrents").unwrap();
        assert!(!iptorrents.enable_automatic_search);
        let newznab = default_definition("Newznab").unwrap();
        assert_eq!(newznab.name, "");
        assert!(!newznab.enable_rss);

        let newznab_presets = presets("Newznab");
        assert_eq!(newznab_presets.len(), 10);
        let finder = newznab_presets
            .iter()
            .find(|p| p.name == "NZBFinder.ws")
            .unwrap();
        assert_eq!(
            finder.settings["categories"],
            serde_json::json!([5030, 5040, 5045])
        );
        let tabula = newznab_presets
            .iter()
            .find(|p| p.name == "Tabula Rasa")
            .unwrap();
        assert_eq!(tabula.settings["apiPath"], "/api/v1/api");
        // Listed by a real Sonarr 4.0.20 (and missing here before).
        let tosho = newznab_presets
            .iter()
            .find(|p| p.name == "AnimeTosho Usenet")
            .unwrap();
        assert_eq!(tosho.settings["apiPath"], "/nabapi");
        assert_eq!(tosho.settings["categories"], serde_json::json!([]));
        assert_eq!(tosho.settings["animeCategories"], serde_json::json!([5070]));
        assert!(newznab_presets.iter().all(|p| !p.enable_rss));
        assert!(presets("Torznab").is_empty());
    }

    #[test]
    fn catalogue() {
        assert_eq!(implementations().len(), 10);
        let rss = implementation("TorrentRssIndexer").unwrap();
        assert_eq!(rss.name, "Torrent RSS Feed");
        assert_eq!(rss.config_contract, "TorrentRssIndexerSettings");
        assert!(!rss.supports_search);
        assert_eq!(
            implementation("HDBits").unwrap().config_contract,
            "HDBitsSettings"
        );
    }
}
