//! Upstream `Download/Pending/PendingReleaseService.cs`: storing delayed
//! and undeliverable releases (`Add` / `AddMany` with de-duplication and
//! the reason rules), handing them back to RSS sync (`GetPending`), and
//! removing them once something better was grabbed (`RemoveGrabbed`) or
//! they are now rejected (`RemoveRejected`). The pending part of the queue
//! is listed by [`crate::services::activity::queue`].

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sonarr_db::repositories::media::{PendingReleaseRepository, PendingReleaseRow};
use tracing::debug;

use super::decisions::parsing_service;
use super::error::ReleaseResult;
use crate::app::AppContext;
use crate::decision::{DownloadDecision, QualityModelComparer};
use crate::ids::{EpisodeId, IndexerId};
use crate::models::{
    Episode, ParsedEpisodeInfo, ReleaseInfo, ReleaseSourceType, RemoteEpisode, Series,
    SeriesMatchType,
};
use crate::parsing::{validate_for_series_type, ParsingService};
use crate::services::activity::queue::{publish_queue_changed, PendingReleaseReason};
use crate::services::providers::ProviderStatusService;
use crate::services::series::DbSeriesStore;
use crate::services::settings::QualityProfileService;

/// A release handed back to RSS sync with the reason it was pending
/// (upstream `ReleaseInfo.PendingReleaseReason`).
#[derive(Debug, Clone, PartialEq)]
pub struct PendingReport {
    pub release: ReleaseInfo,
    pub reason: PendingReleaseReason,
}

/// Upstream `MatchingReleasePredicate`: same title, publish date and
/// indexer.
pub fn same_release(a: &ReleaseInfo, b: &ReleaseInfo) -> bool {
    a.title == b.title && a.publish_date == b.publish_date && a.indexer == b.indexer
}

/// The reason a report was pending, when it came from the pending store.
pub fn pending_reason_of(
    reports: &[PendingReport],
    release: &ReleaseInfo,
) -> Option<PendingReleaseReason> {
    reports
        .iter()
        .find(|p| same_release(&p.release, release))
        .map(|p| p.reason)
}

fn camel(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn match_type_name(t: SeriesMatchType) -> String {
    camel(&format!("{t:?}"))
}

fn release_source_name(s: ReleaseSourceType) -> String {
    camel(&format!("{s:?}"))
}

/// A stored row with its parsed document and the episodes it maps to.
#[derive(Debug, Clone)]
struct Loaded {
    row: PendingReleaseRow,
    release: ReleaseInfo,
    parsed: ParsedEpisodeInfo,
    episodes: Vec<Episode>,
}

impl Loaded {
    fn episode_ids(&self) -> impl Iterator<Item = EpisodeId> + '_ {
        self.episodes.iter().map(|e| e.id)
    }
}

fn release_of(row: &PendingReleaseRow) -> ReleaseInfo {
    serde_json::from_value(row.release.clone()).unwrap_or_default()
}

fn parsed_of(row: &PendingReleaseRow) -> ParsedEpisodeInfo {
    let mut parsed: ParsedEpisodeInfo =
        serde_json::from_value(row.parsed_episode_info.clone()).unwrap_or_default();
    // Languages are empty for releases stored before v4.
    if parsed.languages.is_empty() {
        parsed.languages = sonarr_parser::language::parse_languages(&row.title);
    }
    parsed
}

/// The pending release store (`IPendingReleaseService`).
#[derive(Debug, Clone)]
pub struct PendingReleaseService {
    ctx: AppContext,
    repo: PendingReleaseRepository,
}

impl PendingReleaseService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: PendingReleaseRepository::new(ctx.main_db().pool()),
        }
    }

    /// Upstream `Add(decision, reason)`.
    pub async fn add(
        &self,
        decision: &DownloadDecision,
        reason: PendingReleaseReason,
    ) -> ReleaseResult<()> {
        self.add_many(&[(decision.clone(), reason)]).await
    }

    /// Upstream `AddMany`: per series, a release that is already pending
    /// (same title, publish date and indexer) keeps its row — its reason is
    /// updated unless it was `DownloadClientUnavailable`, duplicates are
    /// deleted; anything else is inserted.
    pub async fn add_many(
        &self,
        decisions: &[(DownloadDecision, PendingReleaseReason)],
    ) -> ReleaseResult<()> {
        let mut by_series: Vec<(Series, Vec<&(DownloadDecision, PendingReleaseReason)>)> =
            Vec::new();
        for pair in decisions {
            let Some(series) = pair.0.remote_episode.series.as_ref() else {
                continue;
            };
            match by_series.iter_mut().find(|(s, _)| s.id == series.id) {
                Some((_, group)) => group.push(pair),
                None => by_series.push((series.clone(), vec![pair])),
            }
        }
        if by_series.is_empty() {
            return Ok(());
        }

        let parsing = parsing_service(&self.ctx).await?;
        let mut changed = false;

        for (series, group) in by_series {
            let known: HashMap<&str, &RemoteEpisode> = group
                .iter()
                .map(|(d, _)| (d.remote_episode.release.title.as_str(), &d.remote_episode))
                .collect();
            let rows = self.repo.all_by_series_id(series.id.get()).await?;
            let mut already = self.include_episodes(&parsing, rows, &series, &known).await;

            for (decision, reason) in group {
                let remote = &decision.remote_episode;
                let episode_ids: HashSet<EpisodeId> =
                    remote.episodes.iter().map(|e| e.id).collect();
                let mut seen = HashSet::new();
                let matching: Vec<usize> = already
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.episode_ids().any(|id| episode_ids.contains(&id)))
                    .filter(|(_, p)| seen.insert(p.row.id))
                    .filter(|(_, p)| same_release(&p.release, &remote.release))
                    .map(|(i, _)| i)
                    .collect();

                let Some(&first) = matching.first() else {
                    debug!(
                        "Adding release {} to pending releases with reason {:?}",
                        remote, reason
                    );
                    self.insert(remote, *reason).await?;
                    changed = true;
                    continue;
                };

                let existing_reason =
                    PendingReleaseReason::from_i32(already[first].row.reason).unwrap_or_default();
                if existing_reason != *reason {
                    if existing_reason == PendingReleaseReason::DownloadClientUnavailable {
                        debug!(
                            "The release {} is already pending with reason {:?}, not changing reason",
                            remote, existing_reason
                        );
                    } else {
                        debug!(
                            "The release {} is already pending with reason {:?}, changing to {:?}",
                            remote, existing_reason, reason
                        );
                        already[first].row.reason = reason.as_i32();
                        self.repo.update(&already[first].row).await?;
                        changed = true;
                    }
                } else {
                    debug!(
                        "The release {} is already pending with reason {:?}, not adding again",
                        remote, reason
                    );
                }

                if matching.len() > 1 {
                    debug!(
                        "The release {} had {} duplicate pending, removing duplicates.",
                        remote,
                        matching.len() - 1
                    );
                    let duplicates: Vec<i32> =
                        matching[1..].iter().map(|&i| already[i].row.id).collect();
                    self.repo.delete_many(&duplicates).await?;
                    already.retain(|p| !duplicates.contains(&p.row.id));
                    changed = true;
                }
            }
        }

        if changed {
            publish_queue_changed(&self.ctx).await;
        }
        Ok(())
    }

    async fn insert(
        &self,
        remote: &RemoteEpisode,
        reason: PendingReleaseReason,
    ) -> ReleaseResult<()> {
        let Some(series) = remote.series.as_ref() else {
            return Ok(());
        };
        let row = PendingReleaseRow {
            series_id: series.id.get(),
            title: remote.release.title.clone(),
            added: Utc::now(),
            parsed_episode_info: serde_json::to_value(&remote.parsed_episode_info)
                .unwrap_or(Value::Null),
            release: serde_json::to_value(&remote.release).unwrap_or(Value::Null),
            reason: reason.as_i32(),
            additional_info: Some(json!({
                "seriesMatchType": match_type_name(remote.series_match_type),
                "releaseSource": release_source_name(remote.release_source),
            })),
            ..Default::default()
        };
        self.repo.insert(&row).await?;
        Ok(())
    }

    /// Upstream `IncludeRemoteEpisodes` (the episode part): rows of series
    /// that no longer exist are dropped by the caller.
    async fn include_episodes(
        &self,
        parsing: &ParsingService,
        rows: Vec<PendingReleaseRow>,
        series: &Series,
        known: &HashMap<&str, &RemoteEpisode>,
    ) -> Vec<Loaded> {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let release = release_of(&row);
            let parsed = parsed_of(&row);
            let episodes = if let Some(remote) = known.get(release.title.as_str()) {
                remote.episodes.clone()
            } else if validate_for_series_type(&parsed, series, false) {
                match parsing.map_to_series(&parsed, series).await {
                    Ok(mapped) => mapped.episodes,
                    Err(e) => {
                        debug!("{}", e);
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            out.push(Loaded {
                row,
                release,
                parsed,
                episodes,
            });
        }
        out
    }

    /// Upstream `GetPending`: every stored release with its reason, without
    /// those of indexers that are currently blocked. Rows of deleted series
    /// are removed (upstream's housekeeper does this).
    pub async fn get_pending(&self) -> ReleaseResult<Vec<PendingReport>> {
        let rows = self.repo.all().await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let series_ids: Vec<i32> = rows
            .iter()
            .map(|r| r.series_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let existing: HashSet<i32> = DbSeriesStore::new(self.ctx.main_db().pool())
            .repository()
            .find_many(&series_ids)
            .await?
            .iter()
            .map(|s| s.id)
            .collect();
        let orphans: Vec<i32> = rows
            .iter()
            .filter(|r| !existing.contains(&r.series_id))
            .map(|r| r.id)
            .collect();
        if !orphans.is_empty() {
            self.repo.delete_many(&orphans).await?;
        }

        let blocked: HashSet<i32> = ProviderStatusService::indexers(&self.ctx)
            .blocked_providers()
            .await?
            .into_iter()
            .map(|s| s.provider_id)
            .collect();

        Ok(rows
            .iter()
            .filter(|r| existing.contains(&r.series_id))
            .map(|r| PendingReport {
                release: release_of(r),
                reason: PendingReleaseReason::from_i32(r.reason).unwrap_or_default(),
            })
            .filter(|p| !blocked.contains(&p.release.indexer_id.get()))
            .collect())
    }

    /// Upstream `Handle(EpisodeGrabbedEvent)` → `RemoveGrabbed`: deletes the
    /// series' pending releases for any of the grabbed episodes whose
    /// quality is not better than the grabbed one.
    pub async fn remove_grabbed(&self, remote: &RemoteEpisode) -> ReleaseResult<()> {
        let Some(series) = remote.series.as_ref() else {
            return Ok(());
        };
        let rows = self.repo.all_by_series_id(series.id.get()).await?;
        if rows.is_empty() {
            return Ok(());
        }
        let parsing = parsing_service(&self.ctx).await?;
        let loaded = self
            .include_episodes(&parsing, rows, series, &HashMap::new())
            .await;
        let grabbed: HashSet<EpisodeId> = remote.episodes.iter().map(|e| e.id).collect();
        let existing: Vec<&Loaded> = loaded
            .iter()
            .filter(|p| p.episode_ids().any(|id| grabbed.contains(&id)))
            .collect();
        if existing.is_empty() {
            return Ok(());
        }
        let profile = QualityProfileService::new(&self.ctx)
            .get(series.quality_profile_id)
            .await?;
        let comparer = QualityModelComparer::new(&profile);
        let mut removed = Vec::new();
        for p in existing {
            // Only lower/equal quality pending releases are removed.
            if comparer.compare(&remote.parsed_episode_info.quality, &p.parsed.quality)
                != std::cmp::Ordering::Less
            {
                debug!("Removing previously pending release, as it was grabbed.");
                removed.push(p.row.id);
            }
        }
        if !removed.is_empty() {
            self.repo.delete_many(&removed).await?;
            publish_queue_changed(&self.ctx).await;
        }
        Ok(())
    }

    /// Upstream `Handle(RssSyncCompleteEvent)` → `RemoveRejected`.
    pub async fn remove_rejected(&self, rejected: &[DownloadDecision]) -> ReleaseResult<()> {
        if rejected.is_empty() {
            return Ok(());
        }
        debug!("Removing failed releases from pending");
        let rows = self.repo.all().await?;
        let ids: Vec<i32> = rows
            .iter()
            .filter(|row| {
                let release = release_of(row);
                rejected
                    .iter()
                    .any(|d| same_release(&release, &d.remote_episode.release))
            })
            .map(|r| r.id)
            .collect();
        if !ids.is_empty() {
            debug!("Removing previously pending release, as it has now been rejected.");
            self.repo.delete_many(&ids).await?;
            publish_queue_changed(&self.ctx).await;
        }
        Ok(())
    }

    /// Upstream `Handle(SeriesDeletedEvent)`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> ReleaseResult<()> {
        self.repo.delete_by_series_ids(series_ids).await?;
        Ok(())
    }

    /// Releases of one indexer published at `publish_date` with `title`
    /// (tests and diagnostics).
    pub async fn find(
        &self,
        title: &str,
        publish_date: DateTime<Utc>,
        indexer_id: IndexerId,
    ) -> ReleaseResult<Vec<PendingReleaseRow>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .filter(|r| {
                let release = release_of(r);
                r.title == title
                    && release.publish_date == publish_date
                    && release.indexer_id == indexer_id
            })
            .collect())
    }
}
