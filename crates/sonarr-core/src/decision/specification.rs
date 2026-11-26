//! The specification interface (upstream
//! `IDownloadDecisionEngineSpecification`) and what each evaluation sees.

use async_trait::async_trait;
use thiserror::Error;

use super::ports::{DecisionPorts, PortError};
use super::settings::DecisionSettings;
use super::term_matcher::TermError;
use super::types::{
    DownloadSpecDecision, RejectionType, ReleaseDecisionInformation, SpecificationPriority,
};
use super::upgradable::UpgradableSpecification;
use crate::models::{Episode, EpisodeFile, QualityProfile, RemoteEpisode, Series};

/// A specification failed to evaluate (upstream: an exception, turned into
/// a `DecisionError` rejection by the decision maker).
#[derive(Debug, Error)]
pub enum DecisionError {
    /// A port call failed.
    #[error("{0}")]
    Port(PortError),
    #[error(transparent)]
    Term(#[from] TermError),
    /// Data the specification needs is missing or inconsistent (where
    /// upstream would throw, e.g. a quality profile without items).
    #[error("{0}")]
    InvalidData(String),
}

impl From<PortError> for DecisionError {
    fn from(error: PortError) -> Self {
        DecisionError::Port(error)
    }
}

/// One evaluation's inputs: the release plus the navigation properties
/// upstream lazy-loads through it (`Series`, `Series.QualityProfile`,
/// `Episode.EpisodeFile`), the snapshot settings and the ports.
#[derive(Debug, Clone, Copy)]
pub struct SpecContext<'a> {
    pub remote_episode: &'a RemoteEpisode,
    /// The matched series (`remote_episode.series`).
    pub series: &'a Series,
    /// The series' quality profile.
    pub quality_profile: &'a QualityProfile,
    /// The file of each episode in `remote_episode.episodes`, by position;
    /// `None` when the episode has no file or it could not be loaded.
    pub episode_files: &'a [Option<EpisodeFile>],
    pub information: &'a ReleaseDecisionInformation,
    pub settings: &'a DecisionSettings,
    pub ports: &'a DecisionPorts,
}

impl<'a> SpecContext<'a> {
    /// Upstream
    /// `Episodes.Where(c => c.EpisodeFileId != 0).Select(c => c.EpisodeFile.Value)`:
    /// one entry per episode that has a file id, `None` when the file is
    /// no longer available.
    pub fn existing_files(&self) -> Vec<(&'a Episode, Option<&'a EpisodeFile>)> {
        self.remote_episode
            .episodes
            .iter()
            .enumerate()
            .filter(|(_, e)| e.episode_file_id.get() != 0)
            .map(|(i, e)| (e, self.episode_files.get(i).and_then(Option::as_ref)))
            .collect()
    }

    /// The upgrade checks configured for this run.
    pub fn upgradable(&self) -> UpgradableSpecification {
        UpgradableSpecification::new(self.settings.config.download_propers_and_repacks)
    }
}

/// A download specification (`IDownloadDecisionEngineSpecification`).
#[async_trait]
pub trait DownloadSpecification: Send + Sync {
    /// Upstream class name, used in `DecisionError` messages.
    fn name(&self) -> &'static str;

    /// Upstream `Priority`.
    fn priority(&self) -> SpecificationPriority {
        SpecificationPriority::Default
    }

    /// Upstream `Type`.
    fn rejection_type(&self) -> RejectionType {
        RejectionType::Permanent
    }

    /// Upstream `IsSatisfiedBy`.
    async fn is_satisfied_by(
        &self,
        ctx: &SpecContext<'_>,
    ) -> Result<DownloadSpecDecision, DecisionError>;
}
