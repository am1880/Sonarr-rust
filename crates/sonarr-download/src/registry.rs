//! The provider registry: builds a client from a stored `DownloadClients`
//! row (upstream `DownloadClientFactory` + `ProviderFactory`) and describes
//! the available implementations.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::aria2::{Aria2, Aria2Settings};
use crate::blackhole::{
    TorrentBlackhole, TorrentBlackholeSettings, UsenetBlackhole, UsenetBlackholeSettings,
};
use crate::deluge::{Deluge, DelugeSettings};
use crate::download_station::{
    DownloadStationSettings, TorrentDownloadStation, UsenetDownloadStation,
};
use crate::flood::{Flood, FloodSettings};
use crate::freebox::{FreeboxDownloadSettings, TorrentFreeboxDownload};
use crate::hadouken::{Hadouken, HadoukenSettings};
use crate::nzbget::{Nzbget, NzbgetSettings};
use crate::nzbvortex::{NzbVortex, NzbVortexSettings};
use crate::pneumatic::{Pneumatic, PneumaticSettings};
use crate::qbittorrent::{QBittorrent, QBittorrentSettings};
use crate::rtorrent::{RTorrent, RTorrentSettings};
use crate::sabnzbd::{Sabnzbd, SabnzbdSettings};
use crate::transmission::{Transmission, TransmissionSettings, Vuze};
use crate::utorrent::{UTorrent, UTorrentSettings};
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadProtocol,
};

/// Static description of a download client implementation (the fields of
/// upstream's provider resource that do not depend on a definition).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImplementationInfo {
    /// The name stored in `DownloadClients.Implementation` (upstream class
    /// name), e.g. `"QBittorrent"`.
    pub implementation: &'static str,
    /// Upstream `implementationName` (the provider's `Name`), e.g.
    /// `"qBittorrent"`.
    pub name: &'static str,
    pub protocol: DownloadProtocol,
    /// The settings class (`DownloadClients.ConfigContract`).
    pub config_contract: &'static str,
    /// `https://wiki.servarr.com/sonarr/supported#<implementation>`.
    pub info_link: &'static str,
}

macro_rules! info {
    ($implementation:literal, $name:literal, $protocol:ident, $contract:literal) => {
        ImplementationInfo {
            implementation: $implementation,
            name: $name,
            protocol: DownloadProtocol::$protocol,
            config_contract: $contract,
            info_link: concat!(
                "https://wiki.servarr.com/sonarr/supported#",
                $implementation
            ),
        }
    };
}

const IMPLEMENTATIONS: &[ImplementationInfo] = &[
    info!("Aria2", "Aria2", Torrent, "Aria2Settings"),
    info!("Deluge", "Deluge", Torrent, "DelugeSettings"),
    info!(
        "TorrentDownloadStation",
        "Download Station", Torrent, "DownloadStationSettings"
    ),
    info!(
        "UsenetDownloadStation",
        "Download Station", Usenet, "DownloadStationSettings"
    ),
    info!("Flood", "Flood", Torrent, "FloodSettings"),
    info!(
        "TorrentFreeboxDownload",
        "Freebox Download", Torrent, "FreeboxDownloadSettings"
    ),
    info!("Hadouken", "Hadouken", Torrent, "HadoukenSettings"),
    info!("Nzbget", "NZBGet", Usenet, "NzbgetSettings"),
    info!("NzbVortex", "NZBVortex", Usenet, "NzbVortexSettings"),
    info!("Pneumatic", "Pneumatic", Usenet, "PneumaticSettings"),
    info!("QBittorrent", "qBittorrent", Torrent, "QBittorrentSettings"),
    info!("RTorrent", "rTorrent", Torrent, "RTorrentSettings"),
    info!("Sabnzbd", "SABnzbd", Usenet, "SabnzbdSettings"),
    info!(
        "TorrentBlackhole",
        "Torrent Blackhole", Torrent, "TorrentBlackholeSettings"
    ),
    info!(
        "Transmission",
        "Transmission", Torrent, "TransmissionSettings"
    ),
    info!(
        "UsenetBlackhole",
        "Usenet Blackhole", Usenet, "UsenetBlackholeSettings"
    ),
    info!("UTorrent", "uTorrent", Torrent, "UTorrentSettings"),
    info!("Vuze", "Vuze", Torrent, "TransmissionSettings"),
];

/// Every implementation this crate provides, in upstream's alphabetical
/// class-name order (`Implementation` values as stored in the database).
pub fn implementations() -> &'static [ImplementationInfo] {
    IMPLEMENTATIONS
}

/// Looks up an implementation by its stored name (ASCII case-insensitive,
/// like upstream's provider lookup).
pub(crate) fn find_implementation(implementation: &str) -> Option<&'static ImplementationInfo> {
    IMPLEMENTATIONS
        .iter()
        .find(|i| i.implementation.eq_ignore_ascii_case(implementation))
}

fn parse<S: DeserializeOwned>(contract: &str, settings: &Value) -> Result<S, DownloadClientError> {
    let settings = if settings.is_null() {
        Value::Object(Default::default())
    } else {
        settings.clone()
    };
    // The serde message may quote a value (e.g. a password), so only its
    // category is reported.
    serde_json::from_value(settings).map_err(|e| {
        DownloadClientError::Parse(format!(
            "invalid {contract} settings ({:?} error)",
            e.classify()
        ))
    })
}

fn to_json<S: Serialize + Default>() -> Option<Value> {
    serde_json::to_value(S::default()).ok()
}

/// The default settings of an implementation as upstream would store them
/// for a new client (the settings class's constructor defaults), e.g. for
/// the schema endpoint. `None` for an unknown implementation.
pub fn default_settings(implementation: &str) -> Option<Value> {
    match find_implementation(implementation)?.config_contract {
        "SabnzbdSettings" => to_json::<SabnzbdSettings>(),
        "NzbgetSettings" => to_json::<NzbgetSettings>(),
        "UsenetBlackholeSettings" => to_json::<UsenetBlackholeSettings>(),
        "TorrentBlackholeSettings" => to_json::<TorrentBlackholeSettings>(),
        "QBittorrentSettings" => to_json::<QBittorrentSettings>(),
        "TransmissionSettings" => to_json::<TransmissionSettings>(),
        "DelugeSettings" => to_json::<DelugeSettings>(),
        "RTorrentSettings" => to_json::<RTorrentSettings>(),
        "UTorrentSettings" => to_json::<UTorrentSettings>(),
        "FloodSettings" => to_json::<FloodSettings>(),
        "Aria2Settings" => to_json::<Aria2Settings>(),
        "DownloadStationSettings" => to_json::<DownloadStationSettings>(),
        "HadoukenSettings" => to_json::<HadoukenSettings>(),
        "NzbVortexSettings" => to_json::<NzbVortexSettings>(),
        "PneumaticSettings" => to_json::<PneumaticSettings>(),
        "FreeboxDownloadSettings" => to_json::<FreeboxDownloadSettings>(),
        _ => None,
    }
}

/// Builds a download client from a stored definition.
///
/// - `implementation`: `DownloadClients.Implementation` (e.g. `"Sabnzbd"`).
/// - `definition`: the row's id, name, priority, removal flags and tags.
/// - `settings_json`: `DownloadClients.Settings` (upstream camelCase JSON);
///   missing fields take the settings class defaults.
/// - `client`: the HTTP client for requests to the download client and for
///   fetching `.nzb` files; build it with
///   [`common::http_client`](crate::common::http_client) (it must not keep
///   a cookie store: clients manage their session cookies themselves).
///   `.torrent` files are fetched with an internal client that does not
///   follow redirects.
/// - `ports`: core services the client calls back into.
///
/// The returned client keeps per-instance state (login cookies, session
/// ids, API-version caches): keep it alive while the definition is
/// unchanged instead of building one per request.
pub fn create_download_client(
    implementation: &str,
    definition: DownloadClientDefinition,
    settings_json: &Value,
    client: reqwest::Client,
    ports: ClientPorts,
) -> Result<Box<dyn DownloadClient>, DownloadClientError> {
    let info = find_implementation(implementation).ok_or_else(|| {
        DownloadClientError::NotSupported(format!(
            "unknown download client implementation '{implementation}'"
        ))
    })?;
    let contract = info.config_contract;
    let settings = settings_json;

    Ok(match info.implementation {
        "Sabnzbd" => Box::new(Sabnzbd::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "Nzbget" => Box::new(Nzbget::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "NzbVortex" => Box::new(NzbVortex::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "Pneumatic" => Box::new(Pneumatic::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "UsenetBlackhole" => Box::new(UsenetBlackhole::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "UsenetDownloadStation" => Box::new(UsenetDownloadStation::from_definition(
            definition,
            parse(contract, settings)?,
            client,
        )),
        "TorrentBlackhole" => Box::new(TorrentBlackhole::from_definition(
            definition,
            parse(contract, settings)?,
            ports,
        )?),
        "QBittorrent" => Box::new(QBittorrent::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Transmission" => Box::new(Transmission::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Vuze" => Box::new(Vuze::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Deluge" => Box::new(Deluge::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "RTorrent" => Box::new(RTorrent::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "UTorrent" => Box::new(UTorrent::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "TorrentFreeboxDownload" => Box::new(TorrentFreeboxDownload::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Flood" => Box::new(Flood::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Aria2" => Box::new(Aria2::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "TorrentDownloadStation" => Box::new(TorrentDownloadStation::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        "Hadouken" => Box::new(Hadouken::from_definition(
            definition,
            parse(contract, settings)?,
            client,
            ports,
        )?),
        other => {
            return Err(DownloadClientError::NotSupported(format!(
                "unknown download client implementation '{other}'"
            )))
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn creates_every_implementation() {
        let http = reqwest::Client::new();
        for info in implementations() {
            let definition = DownloadClientDefinition {
                id: 3,
                name: format!("My {}", info.name),
                ..Default::default()
            };
            let client = create_download_client(
                info.implementation,
                definition.clone(),
                &json!({}),
                http.clone(),
                ClientPorts::default(),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", info.implementation));
            assert_eq!(client.name(), info.name, "{}", info.implementation);
            assert_eq!(client.protocol(), info.protocol, "{}", info.implementation);
            assert_eq!(client.definition(), &definition);
            assert!(default_settings(info.implementation).is_some());
            assert_eq!(
                info.info_link,
                format!(
                    "https://wiki.servarr.com/sonarr/supported#{}",
                    info.implementation
                )
            );
        }
        assert_eq!(implementations().len(), 18);
    }

    #[test]
    fn parses_stored_settings_and_rejects_bad_ones() {
        let http = reqwest::Client::new();
        let client = create_download_client(
            "sabnzbd",
            DownloadClientDefinition::default(),
            &json!({ "host": "sab", "port": 8085, "apiKey": "k", "tvCategory": "tv" }),
            http.clone(),
            ClientPorts::default(),
        )
        .unwrap();
        assert_eq!(client.name(), "SABnzbd");
        assert!(create_download_client(
            "Sabnzbd",
            DownloadClientDefinition::default(),
            &Value::Null,
            http.clone(),
            ClientPorts::default(),
        )
        .is_ok());

        let err = create_download_client(
            "Sabnzbd",
            DownloadClientDefinition::default(),
            &json!({ "port": "not-a-number-secret" }),
            http.clone(),
            ClientPorts::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(err, DownloadClientError::Parse(_)));
        assert!(!err.to_string().contains("secret"), "{err}");

        let err = create_download_client(
            "FutureClient",
            DownloadClientDefinition::default(),
            &json!({}),
            http,
            ClientPorts::default(),
        )
        .err()
        .unwrap();
        assert!(matches!(err, DownloadClientError::NotSupported(_)));
    }
}
