//! Shared helpers for notification implementations.
//!
//! - [`validation`]: upstream validation rules and [`ValidationFailure`];
//! - [`http`]: sending requests and mapping statuses (never leaking URLs);
//! - [`titles`]: upstream `NotificationBase` title constants;
//! - [`dotnet`]: .NET / Newtonsoft-style formatting;
//! - [`language`]: the upstream language table;
//! - [`links`]: the metadata link generator;
//! - `simple`: the shared `Notification` impl of the title + message
//!   push services;
//! - [`os_path`] and [`update_queue`]: media-server path mapping and the
//!   library update queue used by Plex, Emby / Jellyfin and Kodi.

use std::time::Duration;

pub(crate) mod dotnet;
pub(crate) mod http;
pub mod language;
pub mod links;
pub(crate) mod os_path;
pub(crate) mod simple;
pub mod titles;
pub(crate) mod update_queue;
pub mod validation;

pub use links::{generate_links, metadata_link, MetadataLink, MetadataLinkType};
pub use validation::ValidationFailure;

pub(crate) use http::{
    build_base_url, check_status, error_message, http_failure_message, is_connect_error, post_json,
    send, status_of, to_url_host, transport,
};
pub(crate) use titles::health_restored_message;
pub(crate) use validation::{
    is_blank, is_valid_host, is_valid_url, is_valid_url_base, not_blank, null_default,
    validate_url, Validation,
};

/// The `User-Agent` sent by notifications, `Sonarr/<version>`.
pub fn user_agent() -> String {
    format!("Sonarr/{}", env!("CARGO_PKG_VERSION"))
}

/// A `reqwest::ClientBuilder` preconfigured for notification requests:
/// Sonarr user agent, gzip and a 100s timeout. Callers may adjust it before
/// `build()`.
pub fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .gzip(true)
        .timeout(Duration::from_secs(100))
}

/// Builds the default notification HTTP client.
pub fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    client_builder().build()
}
