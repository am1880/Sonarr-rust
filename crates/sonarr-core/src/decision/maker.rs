//! Upstream `DownloadDecisionMaker.cs`: parses and maps raw releases (via
//! the [`ReleaseMapper`](super::ports::ReleaseMapper) port), then runs the
//! specifications over each mapped release.

use std::sync::Arc;

use tracing::{debug, error, info, trace};

use super::format::{concat_formats, custom_format_score};
use super::ports::{DecisionPorts, PortError};
use super::search_criteria::SearchCriteria;
use super::settings::DecisionSettings;
use super::specification::{DecisionError, DownloadSpecification, SpecContext};
use super::specifications::all_specifications;
use super::types::{
    DownloadDecision, DownloadRejectionReason, Rejection, ReleaseDecisionInformation,
};
use crate::models::{
    EpisodeFile, ParsedEpisodeInfo, ReleaseInfo, ReleaseSourceType, RemoteEpisode,
};

/// Makes download decisions (`IMakeDownloadDecision`).
#[derive(Clone)]
pub struct DownloadDecisionMaker {
    specifications: Vec<Arc<dyn DownloadSpecification>>,
    ports: DecisionPorts,
}

impl std::fmt::Debug for DownloadDecisionMaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadDecisionMaker")
            .field(
                "specifications",
                &self
                    .specifications
                    .iter()
                    .map(|s| s.name())
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// Upstream `AmbiguousSeriesExtensions.ToAmbiguousSeriesMessage`.
fn ambiguous_series_message(remote: &RemoteEpisode) -> String {
    format!(
        "Matches multiple series: {}",
        remote
            .ambiguous_series
            .iter()
            .map(|s| s.title.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Upstream `GetReleaseSource`.
fn release_source(pushed_release: bool, criteria: Option<&SearchCriteria>) -> ReleaseSourceType {
    match criteria {
        None if pushed_release => ReleaseSourceType::ReleasePush,
        None => ReleaseSourceType::Rss,
        Some(c) if c.interactive_search => ReleaseSourceType::InteractiveSearch,
        Some(c) if c.user_invoked_search => ReleaseSourceType::UserInvokedSearch,
        Some(_) => ReleaseSourceType::Search,
    }
}

impl DownloadDecisionMaker {
    /// A maker running `specifications` with `ports`.
    pub fn new(specifications: Vec<Arc<dyn DownloadSpecification>>, ports: DecisionPorts) -> Self {
        Self {
            specifications,
            ports,
        }
    }

    /// A maker running every upstream specification.
    pub fn with_all_specifications(ports: DecisionPorts) -> Self {
        Self::new(all_specifications(), ports)
    }

    pub fn ports(&self) -> &DecisionPorts {
        &self.ports
    }

    /// Upstream `GetRssDecision`.
    pub async fn rss_decisions(
        &self,
        reports: Vec<ReleaseInfo>,
        pushed_release: bool,
        settings: &DecisionSettings,
    ) -> Vec<DownloadDecision> {
        self.decisions(reports, pushed_release, None, settings)
            .await
    }

    /// Upstream `GetSearchDecision`.
    pub async fn search_decisions(
        &self,
        reports: Vec<ReleaseInfo>,
        criteria: &SearchCriteria,
        settings: &DecisionSettings,
    ) -> Vec<DownloadDecision> {
        self.decisions(reports, false, Some(criteria), settings)
            .await
    }

    async fn decisions(
        &self,
        reports: Vec<ReleaseInfo>,
        pushed_release: bool,
        criteria: Option<&SearchCriteria>,
        settings: &DecisionSettings,
    ) -> Vec<DownloadDecision> {
        if reports.is_empty() {
            info!("No results found");
        } else {
            info!("Processing {} releases", reports.len());
        }

        let total = reports.len();
        let mut decisions = Vec::with_capacity(total);

        for (number, report) in reports.into_iter().enumerate() {
            trace!("Processing release {}/{}", number + 1, total);
            debug!(
                "Processing release '{}' from '{}'",
                report.title, report.indexer
            );

            let title = report.title.clone();
            let indexer = report.indexer.clone();

            let decision = self
                .decision_for_report(report, pushed_release, criteria, settings)
                .await;

            if let Some(decision) = decision {
                if decision.rejections.is_empty() {
                    debug!("Release '{}' from '{}' accepted", title, indexer);
                } else {
                    debug!(
                        "Release '{}' from '{}' rejected for the following reasons: {}",
                        title,
                        indexer,
                        decision
                            .rejections
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                decisions.push(decision);
            }
        }

        decisions
    }

    /// One iteration of upstream `GetDecisions`, including its catch-all
    /// error handling. `None` when an RSS release could not be parsed (no
    /// decision is reported for those).
    async fn decision_for_report(
        &self,
        report: ReleaseInfo,
        pushed_release: bool,
        criteria: Option<&SearchCriteria>,
        settings: &DecisionSettings,
    ) -> Option<DownloadDecision> {
        let mut parsed: Option<ParsedEpisodeInfo> = None;

        match self
            .try_decision_for_report(&report, pushed_release, criteria, settings, &mut parsed)
            .await
        {
            Ok(decision) => decision,
            Err(e) => {
                error!("Couldn't process release. {}", e);
                let mapper = &self.ports.release_mapper;
                let parsed = parsed.unwrap_or_else(|| ParsedEpisodeInfo {
                    languages: mapper.parse_languages(&report.title),
                    quality: mapper.parse_quality(&report.title),
                    ..Default::default()
                });
                let remote = RemoteEpisode {
                    release_source: release_source(pushed_release, criteria),
                    languages: parsed.languages.clone(),
                    parsed_episode_info: parsed,
                    release: report,
                    ..Default::default()
                };
                Some(DownloadDecision::new(
                    remote,
                    vec![Rejection::new(
                        DownloadRejectionReason::Error,
                        "Unexpected error processing release",
                    )],
                ))
            }
        }
    }

    async fn try_decision_for_report(
        &self,
        report: &ReleaseInfo,
        pushed_release: bool,
        criteria: Option<&SearchCriteria>,
        settings: &DecisionSettings,
        parsed_out: &mut Option<ParsedEpisodeInfo>,
    ) -> Result<Option<DownloadDecision>, PortError> {
        let mapper = &self.ports.release_mapper;
        let mut decision = None;

        let mut parsed = mapper.parse_title(&report.title);

        if parsed
            .as_ref()
            .is_none_or(|p| p.is_possible_special_episode())
        {
            if let Some(special) = mapper
                .parse_special_episode_title(parsed.as_ref(), report, criteria)
                .await?
            {
                parsed = Some(special);
            }
        }

        if parsed.is_none() {
            // Attempt to parse as a release that includes the season title without a season number
            parsed = mapper.parse_season_title(&report.title);
        }
        parsed_out.clone_from(&parsed);

        if let Some(info) = parsed
            .as_ref()
            .filter(|p| !p.series_title.trim().is_empty())
        {
            let mut remote = mapper.map(info, report, criteria).await?;
            remote.release = report.clone();
            remote.release_source = release_source(pushed_release, criteria);

            if remote.series.is_none() {
                let season = info.season_numbers.first().copied().unwrap_or(-1);
                let matching_tvdb_id = mapper
                    .find_tvdb_id(&info.series_title, &info.release_title, season)
                    .await?;

                let rejection = if remote.ambiguous_series.len() > 1 {
                    Rejection::new(
                        DownloadRejectionReason::MultipleSeries,
                        ambiguous_series_message(&remote),
                    )
                } else if let Some(tvdb_id) = matching_tvdb_id {
                    Rejection::new(
                        DownloadRejectionReason::MatchesAnotherSeries,
                        format!(
                            "{} matches an alias for series with TVDB ID: {}",
                            info.series_title, tvdb_id
                        ),
                    )
                } else {
                    Rejection::new(DownloadRejectionReason::UnknownSeries, "Unknown Series")
                };
                decision = Some(DownloadDecision::new(remote, vec![rejection]));
            } else if remote.episodes.is_empty() {
                decision = Some(DownloadDecision::new(
                    remote,
                    vec![Rejection::new(
                        DownloadRejectionReason::UnknownEpisode,
                        "Unable to identify correct episode(s) using release name and scene mappings",
                    )],
                ));
            } else {
                mapper.augment(&mut remote).await?;
                let information =
                    ReleaseDecisionInformation::new(pushed_release, criteria.cloned());
                decision = Some(
                    self.prepare_and_decide(remote, &information, settings)
                        .await?,
                );
            }
        }

        if criteria.is_some() {
            let parsed = parsed.unwrap_or_else(|| ParsedEpisodeInfo {
                languages: mapper.parse_languages(&report.title),
                quality: mapper.parse_quality(&report.title),
                ..Default::default()
            });

            if parsed.series_title.trim().is_empty() {
                let remote = RemoteEpisode {
                    release: report.clone(),
                    release_source: release_source(pushed_release, criteria),
                    languages: parsed.languages.clone(),
                    parsed_episode_info: parsed,
                    ..Default::default()
                };
                decision = Some(DownloadDecision::new(
                    remote,
                    vec![Rejection::new(
                        DownloadRejectionReason::UnableToParse,
                        "Unable to parse release",
                    )],
                ));
            }
        }

        Ok(decision)
    }

    /// Loads the quality profile and episode files, computes custom formats
    /// and runs the specifications.
    async fn prepare_and_decide(
        &self,
        mut remote: RemoteEpisode,
        information: &ReleaseDecisionInformation,
        settings: &DecisionSettings,
    ) -> Result<DownloadDecision, PortError> {
        let Some(series) = remote.series.as_ref() else {
            return Err("Remote episode has no series".into());
        };
        let profile_id = series.quality_profile_id;
        let profile = self
            .ports
            .quality_profiles
            .quality_profile(profile_id)
            .await?
            .ok_or_else(|| PortError::from(format!("Quality profile {profile_id} not found")))?;

        remote.custom_formats = self
            .ports
            .custom_formats
            .for_remote_episode(&remote, remote.release.size);
        remote.custom_format_score = custom_format_score(&profile, &remote.custom_formats);

        trace!(
            "Custom Format Score of '{}' [{}] calculated for '{}'",
            remote.custom_format_score,
            concat_formats(&remote.custom_formats),
            remote.release.title
        );

        remote.download_allowed = !remote.episodes.is_empty();

        let episode_files = self.load_episode_files(&remote).await?;
        Ok(self
            .decide(remote, &profile, &episode_files, information, settings)
            .await)
    }

    /// Upstream `Episode.EpisodeFile` for each episode, by position.
    async fn load_episode_files(
        &self,
        remote: &RemoteEpisode,
    ) -> Result<Vec<Option<EpisodeFile>>, PortError> {
        let mut files = Vec::with_capacity(remote.episodes.len());
        for episode in &remote.episodes {
            let file = if episode.episode_file_id.get() == 0 {
                None
            } else {
                self.ports
                    .episode_files
                    .episode_file(episode.episode_file_id)
                    .await?
            };
            files.push(file);
        }
        Ok(files)
    }

    /// Upstream `GetDecisionForReport`: runs the specifications over an
    /// already-mapped release whose series, quality profile and episode
    /// files are known. Specifications run in ascending priority groups;
    /// the first group with rejections ends the evaluation.
    ///
    /// `episode_files` holds the file of each of `remote.episodes`, by
    /// position (missing entries count as "no longer available").
    pub async fn decide(
        &self,
        remote: RemoteEpisode,
        quality_profile: &crate::models::QualityProfile,
        episode_files: &[Option<EpisodeFile>],
        information: &ReleaseDecisionInformation,
        settings: &DecisionSettings,
    ) -> DownloadDecision {
        let Some(series) = remote.series.as_ref() else {
            return DownloadDecision::new(
                remote,
                vec![Rejection::new(
                    DownloadRejectionReason::UnknownSeries,
                    "Unknown Series",
                )],
            );
        };

        let ctx = SpecContext {
            remote_episode: &remote,
            series,
            quality_profile,
            episode_files,
            information,
            settings,
            ports: &self.ports,
        };

        let mut priorities: Vec<_> = self.specifications.iter().map(|s| s.priority()).collect();
        priorities.sort();
        priorities.dedup();

        let mut rejections = Vec::new();
        for priority in priorities {
            for spec in self
                .specifications
                .iter()
                .filter(|s| s.priority() == priority)
            {
                if let Some(rejection) = evaluate_spec(spec.as_ref(), &ctx).await {
                    rejections.push(rejection);
                }
            }

            if !rejections.is_empty() {
                break;
            }
        }

        DownloadDecision::new(remote, rejections)
    }
}

/// Upstream `EvaluateSpec`.
async fn evaluate_spec(
    spec: &dyn DownloadSpecification,
    ctx: &SpecContext<'_>,
) -> Option<Rejection> {
    match spec.is_satisfied_by(ctx).await {
        Ok(super::types::DownloadSpecDecision::Accept) => None,
        Ok(super::types::DownloadSpecDecision::Reject { reason, message }) => {
            Some(Rejection::with_type(reason, message, spec.rejection_type()))
        }
        Err(e) => {
            log_spec_error(spec, ctx, &e);
            Some(Rejection::new(
                DownloadRejectionReason::DecisionError,
                format!("{}: {}", spec.name(), e),
            ))
        }
    }
}

fn log_spec_error(spec: &dyn DownloadSpecification, ctx: &SpecContext<'_>, e: &DecisionError) {
    error!(
        "Couldn't evaluate decision on {} ({}): {}",
        ctx.remote_episode.release.title,
        spec.name(),
        e
    );
}
