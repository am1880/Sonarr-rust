//! Download client selection (upstream `Download/DownloadClientProvider.cs`
//! and `DownloadClientFactory.DownloadHandlingEnabled` /
//! `ResolveDownloadClient`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use sonarr_download::DownloadClient;

use super::kinds::DownloadClientKind;
use super::status::ProviderStatusService;
use super::{
    instances, DownloadClientDefinition, IndexerService, ProviderError, ProviderResult,
    ProviderService,
};
use crate::models::DownloadProtocol;

/// A configured download client with its live instance.
#[derive(Clone)]
pub struct LiveDownloadClient {
    pub definition: DownloadClientDefinition,
    pub protocol: DownloadProtocol,
    pub client: Arc<dyn DownloadClient>,
}

impl std::fmt::Debug for LiveDownloadClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveDownloadClient")
            .field("id", &self.definition.id)
            .field("name", &self.definition.name)
            .finish_non_exhaustive()
    }
}

/// Upstream `DownloadClientUnavailableException`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DownloadClientSelectionError(pub String);

/// The last client used per protocol (upstream `lastDownloadClientId`
/// cache).
#[derive(Default)]
struct LastUsed(Mutex<HashMap<i32, i32>>);

impl LastUsed {
    fn get(&self, protocol: DownloadProtocol) -> i32 {
        match self.0.lock() {
            Ok(m) => m.get(&protocol.as_i32()).copied().unwrap_or(0),
            Err(p) => p.into_inner().get(&protocol.as_i32()).copied().unwrap_or(0),
        }
    }

    fn set(&self, protocol: DownloadProtocol, id: i32) {
        match self.0.lock() {
            Ok(mut m) => m.insert(protocol.as_i32(), id),
            Err(p) => p.into_inner().insert(protocol.as_i32(), id),
        };
    }
}

fn protocol_of(implementation: &str) -> DownloadProtocol {
    super::kinds::implementation_info::<DownloadClientKind>(implementation)
        .map(|i| i.protocol)
        .unwrap_or_default()
}

impl ProviderService<DownloadClientKind> {
    fn last_used(&self) -> Arc<LastUsed> {
        self.ctx().extensions().get_or_init(LastUsed::default)
    }

    /// The live instance of `definition` (cached per id and settings).
    pub async fn instance(
        &self,
        definition: &DownloadClientDefinition,
    ) -> ProviderResult<Arc<dyn DownloadClient>> {
        instances::download_client_instance(self.env(), definition).await
    }

    /// Upstream `GetAvailableProviders`: enabled clients with valid
    /// settings.
    pub async fn available(&self) -> ProviderResult<Vec<LiveDownloadClient>> {
        let mut out = Vec::new();
        for d in self.all().await? {
            if !d.extra.enable {
                continue;
            }
            if super::has_errors(&self.validate_settings(&d).await) {
                continue;
            }
            match self.instance(&d).await {
                Ok(client) => out.push(LiveDownloadClient {
                    protocol: protocol_of(&d.implementation),
                    definition: d,
                    client,
                }),
                Err(_) => {
                    tracing::warn!(client = %d.name, "skipping download client with unusable settings")
                }
            }
        }
        Ok(out)
    }

    async fn blocked_ids(&self) -> ProviderResult<HashSet<i32>> {
        Ok(ProviderStatusService::download_clients(self.ctx())
            .blocked_providers()
            .await?
            .into_iter()
            .map(|s| s.provider_id)
            .collect())
    }

    /// Upstream `DownloadHandlingEnabled` / `GetDownloadClients(filter)`.
    pub async fn download_handling_enabled(
        &self,
        filter_blocked: bool,
    ) -> ProviderResult<Vec<LiveDownloadClient>> {
        let clients = self.available().await?;
        if !filter_blocked {
            return Ok(clients);
        }
        let blocked = self.blocked_ids().await?;
        Ok(clients
            .into_iter()
            .filter(|c| !blocked.contains(&c.definition.id))
            .collect())
    }

    async fn filtered(
        &self,
        protocol: DownloadProtocol,
        indexer_id: i32,
        filter_blocked: bool,
        tags: &BTreeSet<i32>,
    ) -> ProviderResult<Result<Vec<LiveDownloadClient>, DownloadClientSelectionError>> {
        let blocked = self.blocked_ids().await?;
        let available: Vec<LiveDownloadClient> = self
            .available()
            .await?
            .into_iter()
            .filter(|c| c.protocol == protocol)
            .collect();
        if available.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let matching: Vec<LiveDownloadClient> = available
            .iter()
            .filter(|c| !c.definition.tags.is_disjoint(tags))
            .cloned()
            .collect();
        let mut available = if matching.is_empty() {
            available
                .into_iter()
                .filter(|c| c.definition.tags.is_empty())
                .collect()
        } else {
            matching
        };
        if available.is_empty() {
            return Ok(Err(DownloadClientSelectionError(
                "No download client was found without tags or a matching series tag. Please check your settings.".into(),
            )));
        }
        if indexer_id > 0 {
            let indexer = IndexerService::new(self.ctx()).find(indexer_id).await?;
            if let Some(indexer) = indexer.filter(|i| i.extra.download_client_id > 0) {
                let Some(client) = available
                    .iter()
                    .find(|c| c.definition.id == indexer.extra.download_client_id)
                    .cloned()
                else {
                    return Ok(Err(DownloadClientSelectionError(format!(
                        "Indexer specified download client does not exist for {}",
                        indexer.name
                    ))));
                };
                if filter_blocked && blocked.contains(&client.definition.id) {
                    return Ok(Err(DownloadClientSelectionError(format!(
                        "Indexer specified download client is not available due to recent failures for {}",
                        indexer.name
                    ))));
                }
                return Ok(Ok(vec![client]));
            }
        }
        if !blocked.is_empty() {
            let non_blocked: Vec<LiveDownloadClient> = available
                .iter()
                .filter(|c| !blocked.contains(&c.definition.id))
                .cloned()
                .collect();
            if !non_blocked.is_empty() {
                available = non_blocked;
            } else if filter_blocked {
                let name = match protocol {
                    DownloadProtocol::Usenet => "Usenet",
                    DownloadProtocol::Torrent => "Torrent",
                    DownloadProtocol::Unknown => "Unknown",
                };
                return Ok(Err(DownloadClientSelectionError(format!(
                    "All download clients for {name} are not available"
                ))));
            }
        }
        Ok(Ok(available))
    }

    /// Upstream `GetDownloadClient`: the first-priority clients, rotating
    /// round-robin by id among them.
    pub async fn get_download_client(
        &self,
        protocol: DownloadProtocol,
        indexer_id: i32,
        filter_blocked: bool,
        tags: &BTreeSet<i32>,
    ) -> ProviderResult<Result<Option<LiveDownloadClient>, DownloadClientSelectionError>> {
        let available = match self
            .filtered(protocol, indexer_id, filter_blocked, tags)
            .await?
        {
            Ok(a) => a,
            Err(e) => return Ok(Err(e)),
        };
        let Some(top) = available.iter().map(|c| c.definition.extra.priority).min() else {
            return Ok(Ok(None));
        };
        let mut group: Vec<LiveDownloadClient> = available
            .into_iter()
            .filter(|c| c.definition.extra.priority == top)
            .collect();
        group.sort_by_key(|c| c.definition.id);
        let last = self.last_used();
        let last_id = last.get(protocol);
        let chosen = group
            .iter()
            .find(|c| c.definition.id > last_id)
            .or_else(|| group.first())
            .cloned();
        if let Some(c) = &chosen {
            last.set(protocol, c.definition.id);
        }
        Ok(Ok(chosen))
    }

    /// Upstream `GetDownloadClients(protocol, ...)`: every candidate, by
    /// priority, each priority group rotated after the last used client.
    pub async fn get_download_clients(
        &self,
        protocol: DownloadProtocol,
        indexer_id: i32,
        filter_blocked: bool,
        tags: &BTreeSet<i32>,
    ) -> ProviderResult<Result<Vec<LiveDownloadClient>, DownloadClientSelectionError>> {
        let available = match self
            .filtered(protocol, indexer_id, filter_blocked, tags)
            .await?
        {
            Ok(a) => a,
            Err(e) => return Ok(Err(e)),
        };
        let last_id = self.last_used().get(protocol);
        let mut priorities: Vec<i32> = available
            .iter()
            .map(|c| c.definition.extra.priority)
            .collect();
        priorities.sort_unstable();
        priorities.dedup();
        let mut ordered = Vec::new();
        for p in priorities {
            let mut group: Vec<LiveDownloadClient> = available
                .iter()
                .filter(|c| c.definition.extra.priority == p)
                .cloned()
                .collect();
            group.sort_by_key(|c| c.definition.id);
            match group.iter().position(|c| c.definition.id == last_id) {
                Some(i) => {
                    let last = group[i].clone();
                    ordered.extend(group[i + 1..].iter().cloned());
                    ordered.extend(group[..i].iter().cloned());
                    ordered.push(last);
                }
                None => ordered.extend(group),
            }
        }
        Ok(Ok(ordered))
    }

    /// Upstream `ReportSuccessfulDownloadClient`.
    pub fn report_successful_download_client(&self, protocol: DownloadProtocol, id: i32) {
        self.last_used().set(protocol, id);
    }

    /// Upstream `DownloadClientFactory.ResolveDownloadClient(id, name)`.
    pub async fn resolve_download_client(
        &self,
        id: Option<i32>,
        name: Option<&str>,
    ) -> ProviderResult<Option<DownloadClientDefinition>> {
        let all = self.all().await?;
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        let by_name = name.and_then(|n| all.iter().find(|d| d.name.eq_ignore_ascii_case(n)));
        let id = id.filter(|i| *i > 0);
        let by_id = id.and_then(|i| all.iter().find(|d| d.id == i));
        if let (Some(i), None) = (id, by_id) {
            return Err(ProviderError::Unavailable(format!(
                "Download client with ID '{i}' could not be found"
            )));
        }
        if let (Some(n), None) = (name, by_name) {
            return Err(ProviderError::Unavailable(format!(
                "Download client with name '{n}' could not be found"
            )));
        }
        let client = match (by_name, by_id) {
            (Some(a), Some(b)) if a.id != b.id => {
                return Err(ProviderError::Unavailable(format!(
                    "Download client with name '{}' does not match download client with ID '{}'",
                    a.name, b.id
                )))
            }
            (a, b) => b.or(a),
        };
        let Some(client) = client else {
            return Ok(None);
        };
        if !client.extra.enable {
            return Err(ProviderError::Unavailable(format!(
                "Download client '{}' ({}) is not enabled",
                client.name,
                id.map(|i| i.to_string()).unwrap_or_default()
            )));
        }
        Ok(Some(client.clone()))
    }
}
