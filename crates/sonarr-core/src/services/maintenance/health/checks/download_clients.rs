//! `DownloadClientCheck`, `DownloadClientStatusCheck`,
//! `DownloadClientRootFolderCheck`,
//! `DownloadClientRemovesCompletedDownloadsCheck`,
//! `DownloadClientSortingCheck`, `ImportMechanismCheck`,
//! `RemotePathMappingCheck`.

use async_trait::async_trait;

use super::super::{
    failed, ok, CheckContext, CheckOn, EventKind, HealthCheck, HealthCheckProvider,
    HealthCheckResult, ProviderType,
};
use super::blocked_names;
use crate::disk::path_ext::{is_path_valid, path_equals};
use crate::disk::PathValidation;
use crate::services::maintenance::strings::localized;
use crate::services::providers::status::StatusRow;
use crate::services::providers::ProviderStatusService;
use crate::services::series::root_folders::RootFolderService;
use crate::services::settings::ConfigService;

const DC: ProviderType = ProviderType::DownloadClient;

/// `GetStatus()` with the output root folders mapped to local paths:
/// upstream clients remap them (`RemapRemoteToLocal(Settings.Host, ...)`)
/// before the checks compare them with root folders or look for them on
/// disk; ours report the client's own paths.
async fn local_status(
    cx: &CheckContext<'_>,
    c: &super::super::HealthDownloadClient,
) -> Result<sonarr_download::DownloadClientInfo, sonarr_download::DownloadClientError> {
    let mut status = c.client.get_status().await?;
    let mut folders = Vec::with_capacity(status.output_root_folders.len());
    for folder in &status.output_root_folders {
        folders.push(
            crate::services::imports::completed::remap_client_path(cx.ctx, c.id, folder).await,
        );
    }
    status.output_root_folders = folders;
    Ok(status)
}

const CLIENT_FOLDER_EVENTS: &[CheckOn] = &[
    CheckOn::always(EventKind::ProviderUpdated(DC)),
    CheckOn::always(EventKind::ProviderDeleted(DC)),
    CheckOn::always(EventKind::RootFolderChanged),
    CheckOn::always(EventKind::RemotePathMappingChanged),
];

/// `DownloadClientCheck`: none available, or one cannot be reached.
pub struct DownloadClientCheck;

#[async_trait]
impl HealthCheckProvider for DownloadClientCheck {
    fn source(&self) -> &'static str {
        "DownloadClientCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderAdded(DC)),
            CheckOn::always(EventKind::ProviderUpdated(DC)),
            CheckOn::always(EventKind::ProviderDeleted(DC)),
            CheckOn::always(EventKind::ProviderStatusChanged(DC)),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let clients = cx
            .env
            .download_clients
            .download_clients(cx.ctx, false)
            .await;
        if clients.is_empty() {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("DownloadClientCheckNoneAvailableHealthCheckMessage", &[]),
                Some("#no-download-client-is-available"),
            );
        }
        for c in clients {
            if let Err(e) = c.client.get_items().await {
                tracing::debug!("Unable to communicate with {}: {e}", c.name);
                return failed(
                    self.source(),
                    HealthCheckResult::Error,
                    localized(
                        "DownloadClientCheckUnableToCommunicateWithHealthCheckMessage",
                        &[
                            ("downloadClientName", c.name.clone()),
                            ("errorMessage", e.to_string()),
                        ],
                    ),
                    Some("#unable-to-communicate-with-download-client"),
                );
            }
        }
        ok(self.source())
    }
}

/// `DownloadClientStatusCheck`: clients disabled after failures.
pub struct DownloadClientStatusCheck;

#[async_trait]
impl HealthCheckProvider for DownloadClientStatusCheck {
    fn source(&self) -> &'static str {
        "DownloadClientStatusCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(DC)),
            CheckOn::always(EventKind::ProviderDeleted(DC)),
            CheckOn::always(EventKind::ProviderStatusChanged(DC)),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let enabled: Vec<(i32, String)> = cx
            .env
            .download_clients
            .download_clients(cx.ctx, false)
            .await
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let blocked = ProviderStatusService::download_clients(cx.ctx)
            .blocked_providers()
            .await
            .unwrap_or_default();
        let names = blocked_names(&enabled, &blocked, |s| s.provider_id(), |_| true);
        if names.is_empty() {
            return ok(self.source());
        }
        if names.len() == enabled.len() {
            return failed(
                self.source(),
                HealthCheckResult::Error,
                localized("DownloadClientStatusAllClientHealthCheckMessage", &[]),
                Some("#download-clients-are-unavailable-due-to-failures"),
            );
        }
        failed(
            self.source(),
            HealthCheckResult::Warning,
            localized(
                "DownloadClientStatusSingleClientHealthCheckMessage",
                &[("downloadClientNames", names.join(", "))],
            ),
            Some("#download-clients-are-unavailable-due-to-failures"),
        )
    }
}

/// `DownloadClientRootFolderCheck`: a client downloads into a root folder.
pub struct DownloadClientRootFolderCheck;

#[async_trait]
impl HealthCheckProvider for DownloadClientRootFolderCheck {
    fn source(&self) -> &'static str {
        "DownloadClientRootFolderCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CLIENT_FOLDER_EVENTS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let clients = cx.env.download_clients.download_clients(cx.ctx, true).await;
        let roots: Vec<String> = RootFolderService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.path)
            .collect();
        for c in clients {
            match local_status(cx, &c).await {
                Ok(status) => {
                    if let Some(folder) = status
                        .output_root_folders
                        .iter()
                        .find(|f| roots.iter().any(|r| path_equals(r, f)))
                    {
                        return failed(
                            self.source(),
                            HealthCheckResult::Warning,
                            localized(
                                "DownloadClientRootFolderHealthCheckMessage",
                                &[
                                    ("downloadClientName", c.name.clone()),
                                    ("rootFolderPath", folder.clone()),
                                ],
                            ),
                            Some("#downloads-in-root-folder"),
                        );
                    }
                }
                Err(e) => tracing::debug!("Unable to communicate with {}: {e}", c.name),
            }
        }
        ok(self.source())
    }
}

/// `DownloadClientRemovesCompletedDownloadsCheck`.
pub struct DownloadClientRemovesCompletedDownloadsCheck;

#[async_trait]
impl HealthCheckProvider for DownloadClientRemovesCompletedDownloadsCheck {
    fn source(&self) -> &'static str {
        "DownloadClientRemovesCompletedDownloadsCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CLIENT_FOLDER_EVENTS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        for c in cx.env.download_clients.download_clients(cx.ctx, true).await {
            match local_status(cx, &c).await {
                Ok(status) if status.removes_completed_downloads => {
                    return failed(
                        self.source(),
                        HealthCheckResult::Warning,
                        localized(
                            "DownloadClientRemovesCompletedDownloadsHealthCheckMessage",
                            &[("downloadClientName", c.name.clone())],
                        ),
                        Some("#download-client-removes-completed-downloads"),
                    );
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("Unable to communicate with {}: {e}", c.name),
            }
        }
        ok(self.source())
    }
}

/// `DownloadClientSortingCheck`: the client sorts our category itself.
pub struct DownloadClientSortingCheck;

#[async_trait]
impl HealthCheckProvider for DownloadClientSortingCheck {
    fn source(&self) -> &'static str {
        "DownloadClientSortingCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        CLIENT_FOLDER_EVENTS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        for c in cx.env.download_clients.download_clients(cx.ctx, true).await {
            match local_status(cx, &c).await {
                Ok(status) => {
                    if let Some(mode) = status
                        .sorting_mode
                        .as_deref()
                        .filter(|m| !m.trim().is_empty())
                    {
                        return failed(
                            self.source(),
                            HealthCheckResult::Warning,
                            localized(
                                "DownloadClientSortingHealthCheckMessage",
                                &[
                                    ("downloadClientName", c.name.clone()),
                                    ("sortingMode", mode.to_string()),
                                ],
                            ),
                            Some("#download-folder-and-library-folder-not-different-folders"),
                        );
                    }
                }
                Err(e) => tracing::debug!("Unable to communicate with {}: {e}", c.name),
            }
        }
        ok(self.source())
    }
}

/// `ImportMechanismCheck`: Completed Download Handling disabled.
pub struct ImportMechanismCheck;

#[async_trait]
impl HealthCheckProvider for ImportMechanismCheck {
    fn source(&self) -> &'static str {
        "ImportMechanismCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(DC)),
            CheckOn::always(EventKind::ProviderDeleted(DC)),
            CheckOn::always(EventKind::ConfigSaved),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let mut statuses = Vec::new();
        for c in cx
            .env
            .download_clients
            .download_clients(cx.ctx, false)
            .await
        {
            match local_status(cx, &c).await {
                Ok(s) => statuses.push((c.implementation.clone(), s)),
                // One or more clients failed: assume ok and verify later.
                Err(_) => return ok(self.source()),
            }
        }
        let config = ConfigService::new(cx.ctx);
        let defined = config
            .is_defined("enablecompleteddownloadhandling")
            .await
            .unwrap_or(true);
        if !defined {
            let base = localized(
                "ImportMechanismEnableCompletedDownloadHandlingIfPossibleHealthCheckMessage",
                &[],
            );
            let fragment = Some("#completedfailed-download-handling");
            if !statuses.iter().all(|(_, s)| s.is_localhost) {
                return failed(
                    self.source(),
                    HealthCheckResult::Warning,
                    localized(
                        "ImportMechanismEnableCompletedDownloadHandlingIfPossibleMultiComputerHealthCheckMessage",
                        &[],
                    ),
                    fragment,
                );
            }
            let all_impl = |name: &str| statuses.iter().all(|(i, _)| i.eq_ignore_ascii_case(name));
            let message = if all_impl("Sabnzbd") {
                format!("{base} (Sabnzbd)")
            } else if all_impl("Nzbget") {
                format!("{base} (Nzbget)")
            } else {
                base
            };
            return failed(self.source(), HealthCheckResult::Warning, message, fragment);
        }
        let enabled = config
            .load()
            .await
            .map(|c| c.enable_completed_download_handling)
            .unwrap_or(true);
        if !enabled {
            return failed(
                self.source(),
                HealthCheckResult::Warning,
                localized("ImportMechanismHandlingDisabledHealthCheckMessage", &[]),
                Some("#completed-download-handling-is-disabled"),
            );
        }
        ok(self.source())
    }
}

/// `RemotePathMappingCheck`: a client's output folder is not a path of
/// this OS, or does not exist here.
pub struct RemotePathMappingCheck;

#[async_trait]
impl HealthCheckProvider for RemotePathMappingCheck {
    fn source(&self) -> &'static str {
        "RemotePathMappingCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(DC)),
            CheckOn::always(EventKind::ProviderDeleted(DC)),
            CheckOn::always(EventKind::RemotePathMappingChanged),
            CheckOn::when(
                EventKind::EpisodeImportFailed,
                super::super::CheckOnCondition::SuccessfulOnly,
            ),
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let cdh = ConfigService::new(cx.ctx)
            .load()
            .await
            .map(|c| c.enable_completed_download_handling)
            .unwrap_or(true);
        if !cdh {
            return ok(self.source());
        }
        let host = cx.env.host.settings().await.unwrap_or_default();
        let is_docker = host.is_docker;
        let os_name = host.os_name.clone();
        for c in cx.env.download_clients.download_clients(cx.ctx, true).await {
            let status = match local_status(cx, &c).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::debug!("Unable to communicate with {}: {e}", c.name);
                    continue;
                }
            };
            for folder in &status.output_root_folders {
                let tokens = |with_os: bool| {
                    let mut t = vec![
                        ("downloadClientName", c.name.clone()),
                        ("path", folder.clone()),
                    ];
                    if with_os {
                        t.push(("osName", os_name.clone()));
                    }
                    t
                };
                if !is_path_valid(folder, PathValidation::CurrentOs) {
                    let (key, fragment) = if !status.is_localhost {
                        (
                            "RemotePathMappingWrongOSPathHealthCheckMessage",
                            "#bad-remote-path-mapping",
                        )
                    } else if is_docker {
                        (
                            "RemotePathMappingBadDockerPathHealthCheckMessage",
                            "#docker-bad-remote-path-mapping",
                        )
                    } else {
                        (
                            "RemotePathMappingLocalWrongOSPathHealthCheckMessage",
                            "#bad-download-client-settings",
                        )
                    };
                    return failed(
                        self.source(),
                        HealthCheckResult::Error,
                        localized(key, &tokens(true)),
                        Some(fragment),
                    );
                }
                let path = folder.clone();
                let exists = cx
                    .disk(move |d| d.folder_exists(&path))
                    .await
                    .unwrap_or(true);
                if !exists {
                    let (key, fragment) = if is_docker {
                        (
                            "RemotePathMappingDockerFolderMissingHealthCheckMessage",
                            "#docker-bad-remote-path-mapping",
                        )
                    } else if !status.is_localhost {
                        (
                            "RemotePathMappingLocalFolderMissingHealthCheckMessage",
                            "#bad-remote-path-mapping",
                        )
                    } else {
                        (
                            "RemotePathMappingGenericPermissionsHealthCheckMessage",
                            "#permissions-error",
                        )
                    };
                    return failed(
                        self.source(),
                        HealthCheckResult::Error,
                        localized(key, &tokens(false)),
                        Some(fragment),
                    );
                }
            }
        }
        ok(self.source())
    }
}
