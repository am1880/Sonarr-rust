//! Ports: services owned by core that clients call back into (upstream
//! injects these into the client classes).

use std::sync::Arc;

use async_trait::async_trait;

use crate::TorrentSeedConfiguration;

/// Seeding goals recorded when a release was grabbed (upstream
/// `IDownloadSeedConfigProvider.GetSeedConfiguration(infoHash)`), keyed by
/// upper-case info hash. Clients without seeding goals of their own
/// (rTorrent, Flood) use them to decide whether a finished torrent may be
/// removed.
#[async_trait]
pub trait SeedConfigProvider: Send + Sync {
    async fn get_seed_configuration(&self, info_hash: &str) -> Option<TorrentSeedConfiguration>;
}

/// The blocklist lookup `TorrentClientBase.EnsureReleaseIsNotBlocklisted`
/// delegates to (upstream `IBlocklistService.BlocklistedTorrentHash`).
#[async_trait]
pub trait TorrentBlocklist: Send + Sync {
    /// Whether `info_hash` (upper-case hex) is blocklisted for the series.
    async fn is_blocklisted_torrent_hash(&self, series_id: i32, info_hash: &str) -> bool;
}

/// The ports passed to a client at construction. Each is optional: without
/// a seed-config provider rTorrent/Flood never mark finished torrents as
/// removable, and without a blocklist the grab-time hash check is skipped.
#[derive(Clone, Default)]
pub struct ClientPorts {
    pub seed_config: Option<Arc<dyn SeedConfigProvider>>,
    pub blocklist: Option<Arc<dyn TorrentBlocklist>>,
}

impl std::fmt::Debug for ClientPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientPorts")
            .field("seed_config", &self.seed_config.is_some())
            .field("blocklist", &self.blocklist.is_some())
            .finish()
    }
}
