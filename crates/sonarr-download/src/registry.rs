//! Provider registry (placeholder).
use crate::{
    ClientPorts, DownloadClient, DownloadClientDefinition, DownloadClientError, DownloadProtocol,
};

/// Static description of a download client implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImplementationInfo {
    pub implementation: &'static str,
    pub name: &'static str,
    pub protocol: DownloadProtocol,
    pub config_contract: &'static str,
    pub info_link: &'static str,
}

pub fn implementations() -> &'static [ImplementationInfo] {
    &[]
}

pub fn create_download_client(
    implementation: &str,
    definition: DownloadClientDefinition,
    settings_json: &serde_json::Value,
    client: reqwest::Client,
    ports: ClientPorts,
) -> Result<Box<dyn DownloadClient>, DownloadClientError> {
    let _ = (definition, settings_json, client, ports);
    Err(DownloadClientError::NotSupported(
        implementation.to_string(),
    ))
}
