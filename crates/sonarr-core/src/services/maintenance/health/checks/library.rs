//! `RootFolderCheck`, `RemovedSeriesCheck`, `MountCheck`,
//! `RecyclingBinCheck`, `ImportListRootFolderCheck`.

use std::collections::BTreeMap;

use async_trait::async_trait;
use sonarr_db::repositories::media::SeriesRepository;

use super::super::{
    failed, ok, CheckContext, CheckOn, CheckOnCondition, EventKind, HealthCheck,
    HealthCheckProvider, HealthCheckResult, HealthEvent, ProviderType,
};
use crate::app::AppContext;
use crate::disk::path_ext::{is_path_valid, path_equals};
use crate::disk::PathValidation;
use crate::models::SeriesStatus;
use crate::services::maintenance::strings::localized;
use crate::services::providers::ImportListService;
use crate::services::series::root_folders::RootFolderService;
use crate::services::series::stores::best_root_folder;
use crate::services::series::SeriesService;
use crate::services::settings::ConfigService;

async fn series_paths(ctx: &AppContext) -> Vec<String> {
    match SeriesRepository::new(ctx.main_db().pool())
        .all_series_paths()
        .await
    {
        Ok(paths) => paths.into_values().collect(),
        Err(e) => {
            tracing::warn!("Unable to read series paths: {e}");
            Vec::new()
        }
    }
}

async fn root_folder_paths(ctx: &AppContext) -> Vec<String> {
    RootFolderService::new(ctx)
        .all()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.path)
        .collect()
}

const IMPORT_EVENTS: [CheckOn; 2] = [
    CheckOn::when(EventKind::EpisodeImported, CheckOnCondition::FailedOnly),
    CheckOn::when(
        EventKind::EpisodeImportFailed,
        CheckOnCondition::SuccessfulOnly,
    ),
];

/// `RootFolderCheck`: root folders of existing series that are missing.
pub struct RootFolderCheck;

#[async_trait]
impl HealthCheckProvider for RootFolderCheck {
    fn source(&self) -> &'static str {
        "RootFolderCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::SeriesDeleted),
            CheckOn::always(EventKind::SeriesMoved),
            IMPORT_EVENTS[0],
            IMPORT_EVENTS[1],
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let roots = root_folder_paths(cx.ctx).await;
        let mut folders: Vec<String> = Vec::new();
        for path in series_paths(cx.ctx).await {
            if let Some(root) = best_root_folder(&roots, &path) {
                if !folders.contains(&root) {
                    folders.push(root);
                }
            }
        }
        let missing: Vec<String> = cx
            .disk(move |d| {
                folders
                    .into_iter()
                    .filter(|f| !is_path_valid(f, PathValidation::CurrentOs) || !d.folder_exists(f))
                    .collect()
            })
            .await
            .unwrap_or_default();
        match missing.len() {
            0 => ok(self.source()),
            1 => failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "RootFolderMissingHealthCheckMessage",
                    &[("rootFolderPath", missing[0].clone())],
                ),
                Some("#missing-root-folder"),
            ),
            _ => failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "RootFolderMultipleMissingHealthCheckMessage",
                    &[("rootFolderPaths", missing.join(" | "))],
                ),
                Some("#missing-root-folder"),
            ),
        }
    }
}

/// `RemovedSeriesCheck`: series TheTVDB no longer knows.
pub struct RemovedSeriesCheck;

#[async_trait]
impl HealthCheckProvider for RemovedSeriesCheck {
    fn source(&self) -> &'static str {
        "RemovedSeriesCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::SeriesUpdated),
            CheckOn::always(EventKind::SeriesDeleted),
            CheckOn::always(EventKind::SeriesRefreshComplete),
        ];
        ON
    }

    fn should_check_on_event(&self, event: &HealthEvent) -> bool {
        match event {
            HealthEvent::SeriesUpdated { deleted } | HealthEvent::SeriesDeleted { deleted } => {
                *deleted
            }
            _ => true,
        }
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let deleted: Vec<String> = SeriesService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.status == SeriesStatus::Deleted)
            .map(|s| format!("{} (tvdbid {})", s.title, s.tvdb_id))
            .collect();
        if deleted.is_empty() {
            return ok(self.source());
        }
        let key = if deleted.len() == 1 {
            "RemovedSeriesSingleRemovedHealthCheckMessage"
        } else {
            "RemovedSeriesMultipleRemovedHealthCheckMessage"
        };
        failed(
            self.source(),
            HealthCheckResult::Error,
            localized(key, &[("series", deleted.join(", "))]),
            Some("#series-removed-from-thetvdb"),
        )
    }
}

/// `MountCheck`: series on a read-only mount.
pub struct MountCheck;

#[async_trait]
impl HealthCheckProvider for MountCheck {
    fn source(&self) -> &'static str {
        "MountCheck"
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let paths = series_paths(cx.ctx).await;
        let mounts: Vec<String> = cx
            .disk(move |d| {
                let mut seen: Vec<String> = Vec::new();
                let mut out = Vec::new();
                for path in paths {
                    if let Some(mount) = d.get_mount(&path) {
                        if mount.mount_options.is_read_only()
                            && !seen.contains(&mount.root_directory)
                        {
                            seen.push(mount.root_directory.clone());
                            out.push(format!("{} ({})", mount.name, path));
                        }
                    }
                }
                out
            })
            .await
            .unwrap_or_default();
        if mounts.is_empty() {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Error,
            format!(
                "{}{}",
                localized("MountSeriesHealthCheckMessage", &[]),
                mounts.join(", ")
            ),
            Some("#series-mount-ro"),
        )
    }
}

/// `RecyclingBinCheck`: the recycle bin is set but not writable.
pub struct RecyclingBinCheck;

#[async_trait]
impl HealthCheckProvider for RecyclingBinCheck {
    fn source(&self) -> &'static str {
        "RecyclingBinCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        &IMPORT_EVENTS
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let bin = ConfigService::new(cx.ctx)
            .load()
            .await
            .map(|c| c.recycle_bin)
            .unwrap_or_default();
        if bin.trim().is_empty() {
            return ok(self.source());
        }
        let path = bin.clone();
        let writable = cx
            .disk(move |d| d.folder_writable(&path))
            .await
            .unwrap_or(false);
        if writable {
            return ok(self.source());
        }
        failed(
            self.source(),
            HealthCheckResult::Error,
            localized(
                "RecycleBinUnableToWriteHealthCheckMessage",
                &[("path", bin)],
            ),
            Some("#cannot-write-recycle-bin"),
        )
    }
}

/// `ImportListRootFolderCheck`: import lists adding to a missing root
/// folder.
pub struct ImportListRootFolderCheck;

#[async_trait]
impl HealthCheckProvider for ImportListRootFolderCheck {
    fn source(&self) -> &'static str {
        "ImportListRootFolderCheck"
    }

    fn check_on(&self) -> &'static [CheckOn] {
        const IL: ProviderType = ProviderType::ImportList;
        const ON: &[CheckOn] = &[
            CheckOn::always(EventKind::ProviderUpdated(IL)),
            CheckOn::always(EventKind::ProviderDeleted(IL)),
            CheckOn::always(EventKind::RootFolderChanged),
            CheckOn::always(EventKind::SeriesDeleted),
            CheckOn::always(EventKind::SeriesMoved),
            IMPORT_EVENTS[0],
            IMPORT_EVENTS[1],
        ];
        ON
    }

    async fn check(&self, cx: &CheckContext<'_>) -> HealthCheck {
        let lists = ImportListService::new(cx.ctx)
            .all()
            .await
            .unwrap_or_default();
        let roots = root_folder_paths(cx.ctx).await;
        let lists: Vec<(String, String)> = lists
            .into_iter()
            .map(|l| (l.extra.root_folder_path, l.name))
            .collect();
        // Path → list names, in first-seen order.
        let missing: Vec<(String, Vec<String>)> = cx
            .disk(move |d| {
                let mut order: Vec<String> = Vec::new();
                let mut by_path: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for (path, name) in lists {
                    if let Some(names) = by_path.get_mut(&path) {
                        names.push(name);
                        continue;
                    }
                    if path.trim().is_empty()
                        || !is_path_valid(&path, PathValidation::CurrentOs)
                        || !roots.iter().any(|r| path_equals(r, &path))
                        || !d.folder_exists(&path)
                    {
                        order.push(path.clone());
                        by_path.insert(path, vec![name]);
                    }
                }
                order
                    .into_iter()
                    .map(|p| {
                        let names = by_path.remove(&p).unwrap_or_default();
                        (p, names)
                    })
                    .collect()
            })
            .await
            .unwrap_or_default();
        let format =
            |(path, names): &(String, Vec<String>)| format!("{path} ({})", names.join(", "));
        match missing.len() {
            0 => ok(self.source()),
            1 => failed(
                self.source(),
                HealthCheckResult::Error,
                localized(
                    "ImportListRootFolderMissingRootHealthCheckMessage",
                    &[("rootFolderInfo", format(&missing[0]))],
                ),
                Some("#import-list-missing-root-folder"),
            ),
            _ => failed(
                self.source(),
                HealthCheckResult::Error,
                {
                    let info = missing.iter().map(format).collect::<Vec<_>>().join(" | ");
                    // Upstream passes `rootFoldersInfo` while en.json names
                    // the token `rootFolderInfo` (so upstream shows the bare
                    // placeholder); both are given here.
                    localized(
                        "ImportListRootFolderMultipleMissingRootsHealthCheckMessage",
                        &[("rootFoldersInfo", info.clone()), ("rootFolderInfo", info)],
                    )
                },
                Some("#import-list-missing-root-folder"),
            ),
        }
    }
}
