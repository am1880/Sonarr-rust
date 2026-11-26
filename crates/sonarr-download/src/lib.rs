//! Download client integrations (SABnzbd, NZBGet, qBittorrent, Transmission,
//! ...), ported from upstream `NzbDrone.Core/Download`.
//!
//! This crate is a leaf: it defines its own input ([`RemoteRelease`]) and
//! output ([`DownloadClientItem`], [`DownloadClientInfo`]) types;
//! `sonarr-core` maps domain types into and out of them.
//!
//! Shared definitions live in the crate root files (`types.rs`, `error.rs`)
//! and in [`common`]. Each provider module is owned by one implementer and
//! exposes a type implementing [`DownloadClient`].

pub mod common;
mod error;
mod types;

pub mod aria2;
pub mod blackhole;
pub mod deluge;
pub mod download_station;
pub mod flood;
pub mod hadouken;
pub mod nzbget;
pub mod qbittorrent;
pub mod rtorrent;
pub mod sabnzbd;
pub mod transmission;
pub mod utorrent;

pub use error::DownloadClientError;
pub use types::{
    DownloadClientInfo, DownloadClientItem, DownloadClientItemClientInfo, DownloadItemStatus,
    DownloadProtocol, ReleaseSeriesInfo, RemoteRelease, TorrentSeedConfiguration,
};

use async_trait::async_trait;

/// A download client (upstream `IDownloadClient`).
///
/// Implementations are configured at construction (host, port, credentials,
/// category, ...).
#[async_trait]
pub trait DownloadClient: Send + Sync {
    /// Implementation name, as upstream's provider name (e.g. `"SABnzbd"`).
    fn name(&self) -> &str;

    /// The protocol this client handles.
    fn protocol(&self) -> DownloadProtocol;

    /// Sends a release to the client and returns the client's download id
    /// (for torrents, the upper-case info hash; for Usenet, the client's
    /// job id).
    async fn download(&self, release: &RemoteRelease) -> Result<String, DownloadClientError>;

    /// Lists the items in the client that belong to Sonarr (its category /
    /// label / directory).
    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError>;

    /// Removes an item, optionally deleting its downloaded data.
    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError>;

    /// Reports client-wide status (upstream `GetStatus`).
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError>;

    /// Called after an item has been imported, e.g. to move it to a
    /// post-import category. Default: does nothing.
    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        let _ = item;
        Ok(())
    }

    /// Checks connectivity, credentials and configuration (upstream `Test`).
    async fn test(&self) -> Result<(), DownloadClientError>;
}
