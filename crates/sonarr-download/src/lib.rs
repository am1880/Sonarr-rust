//! Download client integrations (SABnzbd, NZBGet, qBittorrent, Transmission,
//! ...), ported from upstream `NzbDrone.Core/Download`.
//!
//! This crate is a leaf: it defines its own input ([`RemoteRelease`],
//! [`DownloadClientDefinition`]) and output ([`DownloadClientItem`],
//! [`DownloadClientInfo`]) types; `sonarr-core` maps domain types into and
//! out of them, and implements the [`ports`] the clients call back into.
//!
//! Core builds clients with [`create_download_client`] from a stored
//! `DownloadClients` row (implementation name, definition fields, settings
//! JSON); [`implementations`] and [`settings_schema`] describe the providers
//! for the API's `/downloadclient/schema`. See the crate README for which
//! upstream behaviours are left to core.
//!
//! Shared plumbing (upstream `DownloadClientBase`, `TorrentClientBase`,
//! `UsenetClientBase`, `OsPath`, ...) lives in [`common`].

pub mod common;
mod error;
pub mod ports;
mod registry;
pub mod schema;
mod types;

pub mod aria2;
pub mod blackhole;
pub mod deluge;
pub mod download_station;
pub mod flood;
pub mod freebox;
pub mod hadouken;
pub mod nzbget;
pub mod nzbvortex;
pub mod pneumatic;
pub mod qbittorrent;
pub mod rtorrent;
pub mod sabnzbd;
pub mod transmission;
pub mod utorrent;

pub use common::validation::ValidationFailure;
pub use common::version::Version;
pub use error::DownloadClientError;
pub use ports::{ClientPorts, SeedConfigProvider, TorrentBlocklist};
pub use registry::{create_download_client, default_settings, implementations, ImplementationInfo};
pub use schema::{
    settings_fields, settings_schema, FieldSchema, FieldType, PrivacyLevel, SelectOption,
};
pub use types::{
    DownloadClientDefinition, DownloadClientInfo, DownloadClientItem, DownloadClientItemClientInfo,
    DownloadItemStatus, DownloadProtocol, ReleaseSeriesInfo, RemoteRelease,
    TorrentSeedConfiguration,
};

use async_trait::async_trait;

/// A download client (upstream `IDownloadClient` / `DownloadClientBase`).
///
/// Implementations are configured at construction from a
/// [`DownloadClientDefinition`] and their settings. They keep per-instance
/// state (login cookies, session ids, API-version caches), so core should
/// keep one instance per definition alive and rebuild it only when the
/// definition changes.
#[async_trait]
pub trait DownloadClient: Send + Sync {
    /// Upstream provider `Name`, e.g. `"SABnzbd"`, `"Download Station"`.
    fn name(&self) -> &str;

    /// The protocol this client handles.
    fn protocol(&self) -> DownloadProtocol;

    /// The definition this client was built from.
    fn definition(&self) -> &DownloadClientDefinition;

    /// Sends a release to the client and returns the client's download id
    /// (for torrents, the upper-case info hash; for Usenet, the client's
    /// job id), or `None` when the client cannot track the download
    /// (blackholes; upstream returns `null`).
    async fn download(
        &self,
        release: &RemoteRelease,
    ) -> Result<Option<String>, DownloadClientError>;

    /// Lists the items in the client that belong to Sonarr (its category /
    /// label / directory).
    async fn get_items(&self) -> Result<Vec<DownloadClientItem>, DownloadClientError>;

    /// Upstream `GetImportItem`: called before importing, with the previous
    /// attempt's item when there was one; clients may refresh details that
    /// are expensive to get in [`get_items`](Self::get_items) (e.g. the
    /// output path). Default: the item unchanged.
    async fn get_import_item(
        &self,
        item: &DownloadClientItem,
        previous_import_attempt: Option<&DownloadClientItem>,
    ) -> Result<DownloadClientItem, DownloadClientError> {
        let _ = previous_import_attempt;
        Ok(item.clone())
    }

    /// Removes an item, optionally deleting its downloaded data (the item's
    /// `output_path` must then be a local path).
    async fn remove_item(
        &self,
        item: &DownloadClientItem,
        delete_data: bool,
    ) -> Result<(), DownloadClientError>;

    /// Reports client-wide status (upstream `GetStatus`).
    async fn get_status(&self) -> Result<DownloadClientInfo, DownloadClientError>;

    /// Called after an item has been imported, e.g. to move it to a
    /// post-import category. Default: [`DownloadClientError::NotSupported`]
    /// (upstream throws `NotSupportedException`, which core logs at debug).
    async fn mark_item_as_imported(
        &self,
        item: &DownloadClientItem,
    ) -> Result<(), DownloadClientError> {
        let _ = item;
        Err(DownloadClientError::NotSupported(format!(
            "{} does not support marking items as imported",
            self.name()
        )))
    }

    /// Checks connectivity, credentials and configuration (upstream
    /// `Test(List<ValidationFailure>)`), returning every failure, warnings
    /// included. Unexpected errors become a "Test was aborted" failure.
    async fn validate(&self) -> Vec<ValidationFailure>;

    /// Upstream `Test()`: `Ok` when [`validate`](Self::validate) found no
    /// errors (warnings allowed), otherwise
    /// [`DownloadClientError::Validation`] with all failures.
    async fn test(&self) -> Result<(), DownloadClientError> {
        common::validation::failures_to_result(self.validate().await)
    }
}
