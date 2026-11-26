//! The health checks, ported from upstream `HealthCheck/Checks/*.cs`,
//! with upstream's messages (`en.json`), result types, sources and wiki
//! fragments.
//!
//! Not ported: `MetadataCheck`'s other metadata providers (only Kometa is
//! checked, as upstream), `UpdateCheck`'s "update available" part (updates
//! come with the container image) and `RemotePathMappingCheck`'s
//! `Check(IEvent)` overload (upstream's service never calls it).

mod download_clients;
mod host;
mod indexers;
mod library;
mod providers;
mod system;

use std::sync::Arc;

pub use download_clients::{
    DownloadClientCheck, DownloadClientRemovesCompletedDownloadsCheck,
    DownloadClientRootFolderCheck, DownloadClientSortingCheck, DownloadClientStatusCheck,
    ImportMechanismCheck, RemotePathMappingCheck,
};
pub use host::{
    AllowedHostsCheck, ApiKeyValidationCheck, AppDataLocationCheck, OidcConfigurationCheck,
    PackageGlobalMessageCheck, PasswordResetTokenCheck, UpdateCheck, parse_allowed_hosts,
};
pub use indexers::{
    IndexerDownloadClientCheck, IndexerJackettAllCheck, IndexerLongTermStatusCheck,
    IndexerRssCheck, IndexerSearchCheck, IndexerStatusCheck,
};
pub use library::{
    ImportListRootFolderCheck, MountCheck, RecyclingBinCheck, RemovedSeriesCheck, RootFolderCheck,
};
pub use providers::{ImportListStatusCheck, MetadataCheck, NotificationStatusCheck};
pub use system::{ProxyCheck, SystemTimeCheck};

use super::HealthCheckProvider;

/// Every check, in upstream's (alphabetical) registration order.
pub fn all() -> Vec<Arc<dyn HealthCheckProvider>> {
    vec![
        Arc::new(AllowedHostsCheck),
        Arc::new(ApiKeyValidationCheck),
        Arc::new(AppDataLocationCheck),
        Arc::new(DownloadClientCheck),
        Arc::new(DownloadClientRemovesCompletedDownloadsCheck),
        Arc::new(DownloadClientRootFolderCheck),
        Arc::new(DownloadClientSortingCheck),
        Arc::new(DownloadClientStatusCheck),
        Arc::new(ImportListRootFolderCheck),
        Arc::new(ImportListStatusCheck),
        Arc::new(ImportMechanismCheck),
        Arc::new(IndexerDownloadClientCheck),
        Arc::new(IndexerJackettAllCheck),
        Arc::new(IndexerLongTermStatusCheck),
        Arc::new(IndexerRssCheck),
        Arc::new(IndexerSearchCheck),
        Arc::new(IndexerStatusCheck),
        Arc::new(MetadataCheck),
        Arc::new(MountCheck),
        Arc::new(NotificationStatusCheck),
        Arc::new(OidcConfigurationCheck),
        Arc::new(PackageGlobalMessageCheck),
        Arc::new(PasswordResetTokenCheck),
        Arc::new(ProxyCheck),
        Arc::new(RecyclingBinCheck),
        Arc::new(RemotePathMappingCheck),
        Arc::new(RemovedSeriesCheck),
        Arc::new(RootFolderCheck),
        Arc::new(SystemTimeCheck),
        Arc::new(UpdateCheck),
    ]
}

/// Upstream's status-check shape (`IndexerStatusCheck`,
/// `DownloadClientStatusCheck`, ...): the enabled providers joined with the
/// blocked statuses that pass `filter`.
pub(crate) fn blocked_names<R>(
    enabled: &[(i32, String)],
    blocked: &[R],
    provider_id: impl Fn(&R) -> i32,
    filter: impl Fn(&R) -> bool,
) -> Vec<String> {
    enabled
        .iter()
        .filter(|(id, _)| {
            blocked
                .iter()
                .any(|s| provider_id(s) == *id && filter(s))
        })
        .map(|(_, name)| name.clone())
        .collect()
}
