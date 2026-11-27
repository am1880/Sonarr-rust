//! Upstream `Download/ProcessDownloadDecisions.cs`: grabs the best approved
//! release per episode, stores temporarily rejected ones (and those no
//! client could take) as pending, and falls back across protocols when a
//! protocol's clients are unavailable.

use std::collections::HashSet;

use tracing::{debug, trace, warn};

use super::decisions::prioritize;
use super::download::download_report;
use super::error::{ReleaseError, ReleaseResult};
use super::pending::{pending_reason_of, PendingReleaseService, PendingReport};
use super::progress::Progress;
use crate::app::AppContext;
use crate::decision::{DecisionSettings, DownloadDecision};
use crate::ids::EpisodeId;
use crate::models::DownloadProtocol;
use crate::services::activity::queue::PendingReleaseReason;

/// Upstream `ProcessedDecisions`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcessedDecisions {
    pub grabbed: Vec<DownloadDecision>,
    pub pending: Vec<DownloadDecision>,
    pub rejected: Vec<DownloadDecision>,
}

/// Upstream `ProcessedDecisionResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessedDecisionResult {
    Grabbed,
    Pending,
    Rejected,
    Failed,
    Skipped,
}

/// Upstream `IsQualifiedReport`: approved or temporarily rejected, with
/// episodes.
pub fn is_qualified(decision: &DownloadDecision) -> bool {
    (decision.approved() || decision.temporarily_rejected())
        && !decision.remote_episode.episodes.is_empty()
}

fn episode_ids(decision: &DownloadDecision) -> impl Iterator<Item = EpisodeId> + '_ {
    decision.remote_episode.episodes.iter().map(|e| e.id)
}

/// Upstream `IsEpisodeProcessed`.
fn is_processed(done: &[DownloadDecision], report: &DownloadDecision) -> bool {
    let ids: HashSet<EpisodeId> = done.iter().flat_map(episode_ids).collect();
    episode_ids(report).any(|id| ids.contains(&id))
}

/// Upstream `PreparePending`: a release whose episodes were already
/// grabbed or are already pending in this run is stored as `Fallback`.
fn prepare_pending(
    queue: &mut Vec<(DownloadDecision, PendingReleaseReason)>,
    grabbed: &[DownloadDecision],
    pending: &mut Vec<DownloadDecision>,
    report: DownloadDecision,
    mut reason: PendingReleaseReason,
) {
    if is_processed(grabbed, &report) || is_processed(pending, &report) {
        reason = PendingReleaseReason::Fallback;
    }
    queue.push((report.clone(), reason));
    pending.push(report);
}

/// Upstream `ProcessDecisionInternal`.
async fn process_internal(
    ctx: &AppContext,
    decision: &mut DownloadDecision,
    download_client_id: Option<i32>,
    filter_blocked_clients: bool,
    progress: &Progress,
) -> ProcessedDecisionResult {
    let remote = &mut decision.remote_episode;
    let indexer = remote.release.indexer.clone();
    trace!(
        "Grabbing release '{}' from Indexer {} at priority {}.",
        remote,
        indexer,
        remote.release.indexer_priority
    );
    match download_report(
        ctx,
        remote,
        download_client_id,
        filter_blocked_clients,
        progress,
    )
    .await
    {
        Ok(()) => ProcessedDecisionResult::Grabbed,
        Err(ReleaseError::ReleaseUnavailable(_)) => {
            warn!(
                "Failed to download release '{}' from Indexer {}. Release not available",
                remote, indexer
            );
            ProcessedDecisionResult::Rejected
        }
        Err(
            e @ (ReleaseError::DownloadClientUnavailable(_)
            | ReleaseError::DownloadClientAuthentication(_)),
        ) => {
            debug!(
                "Failed to send release '{}' from Indexer {} to download client, storing until later. {}",
                remote, indexer, e
            );
            ProcessedDecisionResult::Failed
        }
        Err(e) => {
            warn!(
                "Couldn't add release '{}' from Indexer {} to download queue. {}",
                remote, indexer, e
            );
            ProcessedDecisionResult::Skipped
        }
    }
}

/// Upstream `ProcessDecisions`. `pending_reports` are the releases this
/// run took from the pending store (their reasons decide whether blocked
/// clients are skipped); pass an empty slice for searches.
pub async fn process_decisions(
    ctx: &AppContext,
    decisions: Vec<DownloadDecision>,
    settings: &DecisionSettings,
    pending_reports: &[PendingReport],
    progress: &Progress,
) -> ReleaseResult<ProcessedDecisions> {
    let mut rejected: Vec<DownloadDecision> =
        decisions.iter().filter(|d| d.rejected()).cloned().collect();
    let qualified: Vec<DownloadDecision> = decisions.into_iter().filter(is_qualified).collect();
    let prioritized = prioritize(ctx, qualified, settings).await?;

    let mut grabbed: Vec<DownloadDecision> = Vec::new();
    let mut pending: Vec<DownloadDecision> = Vec::new();
    let mut pending_add: Vec<(DownloadDecision, PendingReleaseReason)> = Vec::new();
    let mut usenet_failed = false;
    let mut torrent_failed = false;

    for mut report in prioritized {
        let protocol = report.remote_episode.release.download_protocol;

        // Skip if already grabbed
        if is_processed(&grabbed, &report) {
            continue;
        }

        if report.temporarily_rejected() {
            prepare_pending(
                &mut pending_add,
                &grabbed,
                &mut pending,
                report,
                PendingReleaseReason::Delay,
            );
            continue;
        }

        if (protocol == DownloadProtocol::Usenet && usenet_failed)
            || (protocol == DownloadProtocol::Torrent && torrent_failed)
        {
            prepare_pending(
                &mut pending_add,
                &grabbed,
                &mut pending,
                report,
                PendingReleaseReason::DownloadClientUnavailable,
            );
            continue;
        }

        let filter_blocked = pending_reason_of(pending_reports, &report.remote_episode.release)
            == Some(PendingReleaseReason::DownloadClientUnavailable);
        match process_internal(ctx, &mut report, None, filter_blocked, progress).await {
            ProcessedDecisionResult::Grabbed => grabbed.push(report),
            ProcessedDecisionResult::Pending => prepare_pending(
                &mut pending_add,
                &grabbed,
                &mut pending,
                report,
                PendingReleaseReason::Delay,
            ),
            ProcessedDecisionResult::Rejected => rejected.push(report),
            ProcessedDecisionResult::Failed => {
                prepare_pending(
                    &mut pending_add,
                    &grabbed,
                    &mut pending,
                    report,
                    PendingReleaseReason::DownloadClientUnavailable,
                );
                match protocol {
                    DownloadProtocol::Usenet => usenet_failed = true,
                    DownloadProtocol::Torrent => torrent_failed = true,
                    DownloadProtocol::Unknown => {}
                }
            }
            ProcessedDecisionResult::Skipped => {}
        }
    }

    if !pending_add.is_empty() {
        PendingReleaseService::new(ctx)
            .add_many(&pending_add)
            .await?;
    }

    Ok(ProcessedDecisions {
        grabbed,
        pending,
        rejected,
    })
}

/// Upstream `ProcessDecision(decision, downloadClientId)` (release push).
pub async fn process_decision(
    ctx: &AppContext,
    decision: Option<&DownloadDecision>,
    download_client_id: Option<i32>,
    progress: &Progress,
) -> ReleaseResult<ProcessedDecisionResult> {
    let Some(decision) = decision else {
        return Ok(ProcessedDecisionResult::Skipped);
    };
    if !is_qualified(decision) {
        return Ok(ProcessedDecisionResult::Rejected);
    }
    let pending = PendingReleaseService::new(ctx);
    if decision.temporarily_rejected() {
        pending.add(decision, PendingReleaseReason::Delay).await?;
        return Ok(ProcessedDecisionResult::Pending);
    }
    let mut decision = decision.clone();
    let result = process_internal(ctx, &mut decision, download_client_id, false, progress).await;
    if result == ProcessedDecisionResult::Failed {
        pending
            .add(&decision, PendingReleaseReason::DownloadClientUnavailable)
            .await?;
    }
    Ok(result)
}
