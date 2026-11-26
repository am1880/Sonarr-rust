//! Decision result types, ported from upstream `DecisionEngine/`
//! (`DownloadDecision.cs`, `Rejection.cs`, `DownloadRejection.cs`,
//! `DownloadRejectionReason.cs`, `RejectionType.cs`,
//! `SpecificationPriority.cs`, `DownloadSpecDecision.cs`,
//! `UpgradeableRejectReason.cs`, `ReleaseDecisionInformation.cs`) plus the
//! config enums the engine reads (`Qualities/ProperDownloadTypes.cs`,
//! `MediaFiles/SeasonPackUpgradeType.cs`).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::search_criteria::SearchCriteria;
use crate::models::RemoteEpisode;

/// Why a release was rejected (`DownloadRejectionReason`). The names are
/// part of the API (serialised camelCase, as upstream's JSON serializer
/// writes enums), so keep them identical to upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadRejectionReason {
    #[default]
    Unknown,
    UnknownSeries,
    UnknownEpisode,
    MatchesAnotherSeries,
    UnableToParse,
    Error,
    DecisionError,
    MinimumAgeDelay,
    MinimumAgeDelayPushed,
    SeriesNotMonitored,
    EpisodeNotMonitored,
    HistoryRecentCutoffMet,
    HistoryCdhDisabledCutoffMet,
    HistoryHigherPreference,
    HistoryHigherRevision,
    HistoryCutoffMet,
    HistoryCustomFormatCutoffMet,
    HistoryCustomFormatScore,
    HistoryCustomFormatScoreIncrement,
    HistoryUpgradesNotAllowed,
    NoMatchingTag,
    PropersDisabled,
    ProperForOldFile,
    WrongEpisode,
    WrongSeason,
    WrongSeries,
    FullSeason,
    UnknownRuntime,
    BelowMinimumSize,
    AboveMaximumSize,
    AlreadyImportedSameHash,
    AlreadyImportedSameName,
    UnknownReleaseGroup,
    ReleaseGroupDoesNotMatch,
    IndexerDisabled,
    Blocklisted,
    CustomFormatMinimumScore,
    MinimumFreeSpace,
    FullSeasonNotAired,
    MaximumSizeExceeded,
    MinimumAge,
    MaximumAge,
    MultiSeason,
    Sample,
    ProtocolDisabled,
    QualityNotWanted,
    QualityUpgradesDisabled,
    QueueHigherPreference,
    QueueHigherRevision,
    QueueCutoffMet,
    QueueCustomFormatCutoffMet,
    QueueCustomFormatScore,
    QueueCustomFormatScoreIncrement,
    QueueUpgradesNotAllowed,
    QueuePropersDisabled,
    Raw,
    MustContainMissing,
    MustNotContainPresent,
    RepackDisabled,
    RepackUnknownReleaseGroup,
    RepackReleaseGroupDoesNotMatch,
    ExistingFileHasMoreEpisodes,
    AmbiguousNumbering,
    NotSeasonPack,
    SplitEpisode,
    MinimumSeeders,
    DiskHigherPreference,
    DiskHigherRevision,
    DiskCutoffMet,
    DiskCustomFormatCutoffMet,
    DiskCustomFormatScore,
    DiskCustomFormatScoreIncrement,
    DiskUpgradesNotAllowed,
    DiskNotUpgrade,
    BeforeAirDate,
    MultipleSeries,
}

/// Whether a rejection may clear up by itself (`RejectionType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RejectionType {
    #[default]
    Permanent = 0,
    Temporary = 1,
}

impl fmt::Display for RejectionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RejectionType::Permanent => "Permanent",
            RejectionType::Temporary => "Temporary",
        })
    }
}

/// When a specification runs (`SpecificationPriority`). Specifications are
/// evaluated in ascending priority groups; a group only runs when every
/// earlier group accepted. Upstream's `Default`, `Parsing` and `Database`
/// all share the value 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum SpecificationPriority {
    /// Also upstream's `Parsing` and `Database`.
    #[default]
    Default = 0,
    Disk = 1,
}

impl SpecificationPriority {
    /// Upstream alias of [`SpecificationPriority::Default`].
    pub const PARSING: SpecificationPriority = SpecificationPriority::Default;
    /// Upstream alias of [`SpecificationPriority::Default`].
    pub const DATABASE: SpecificationPriority = SpecificationPriority::Default;
}

/// A download rejection (`Rejection<DownloadRejectionReason>` /
/// `DownloadRejection`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rejection {
    pub reason: DownloadRejectionReason,
    pub message: String,
    #[serde(rename = "type")]
    pub rejection_type: RejectionType,
}

impl Rejection {
    /// A permanent rejection.
    pub fn new(reason: DownloadRejectionReason, message: impl Into<String>) -> Self {
        Self::with_type(reason, message, RejectionType::Permanent)
    }

    pub fn with_type(
        reason: DownloadRejectionReason,
        message: impl Into<String>,
        rejection_type: RejectionType,
    ) -> Self {
        Self {
            reason,
            message: message.into(),
            rejection_type,
        }
    }
}

impl fmt::Display for Rejection {
    /// Upstream `ToString`: `[Permanent] message`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.rejection_type, self.message)
    }
}

/// The outcome of one specification (`DownloadSpecDecision`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadSpecDecision {
    Accept,
    Reject {
        reason: DownloadRejectionReason,
        message: String,
    },
}

impl DownloadSpecDecision {
    pub fn accept() -> Self {
        DownloadSpecDecision::Accept
    }

    pub fn reject(reason: DownloadRejectionReason, message: impl Into<String>) -> Self {
        DownloadSpecDecision::Reject {
            reason,
            message: message.into(),
        }
    }

    /// Upstream `Accepted`.
    pub fn accepted(&self) -> bool {
        matches!(self, DownloadSpecDecision::Accept)
    }

    /// The rejection reason, `Unknown` when accepted.
    pub fn reason(&self) -> DownloadRejectionReason {
        match self {
            DownloadSpecDecision::Accept => DownloadRejectionReason::Unknown,
            DownloadSpecDecision::Reject { reason, .. } => *reason,
        }
    }

    /// The rejection message, `None` when accepted.
    pub fn message(&self) -> Option<&str> {
        match self {
            DownloadSpecDecision::Accept => None,
            DownloadSpecDecision::Reject { message, .. } => Some(message),
        }
    }
}

/// The decision for one release (`DownloadDecision`).
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadDecision {
    pub remote_episode: RemoteEpisode,
    pub rejections: Vec<Rejection>,
}

impl DownloadDecision {
    pub fn new(remote_episode: RemoteEpisode, rejections: Vec<Rejection>) -> Self {
        Self {
            remote_episode,
            rejections,
        }
    }

    /// An approved decision.
    pub fn approved_for(remote_episode: RemoteEpisode) -> Self {
        Self::new(remote_episode, Vec::new())
    }

    /// Upstream `Approved`: no rejections.
    pub fn approved(&self) -> bool {
        self.rejections.is_empty()
    }

    /// Upstream `TemporarilyRejected`: rejected, but only temporarily.
    pub fn temporarily_rejected(&self) -> bool {
        !self.rejections.is_empty()
            && self
                .rejections
                .iter()
                .all(|r| r.rejection_type == RejectionType::Temporary)
    }

    /// Upstream `Rejected`: at least one permanent rejection.
    pub fn rejected(&self) -> bool {
        self.rejections
            .iter()
            .any(|r| r.rejection_type == RejectionType::Permanent)
    }
}

impl fmt::Display for DownloadDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.approved() {
            write!(f, "[OK] {}", self.remote_episode)
        } else {
            write!(
                f,
                "[Rejected {}]{}",
                self.rejections.len(),
                self.remote_episode
            )
        }
    }
}

/// Why an item is not an upgrade (`UpgradeableRejectReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UpgradeableRejectReason {
    #[default]
    None,
    BetterQuality,
    BetterRevision,
    QualityCutoff,
    CustomFormatScore,
    CustomFormatCutoff,
    MinCustomFormatScore,
    UpgradesNotAllowed,
}

/// How propers/repacks are handled (`ProperDownloadTypes`, config key
/// `DownloadPropersAndRepacks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProperDownloadTypes {
    #[default]
    PreferAndUpgrade = 0,
    DoNotUpgrade = 1,
    DoNotPrefer = 2,
}

/// When a season pack counts as an upgrade (`SeasonPackUpgradeType`,
/// config key `SeasonPackUpgrade`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeasonPackUpgradeType {
    #[default]
    All = 0,
    Threshold = 1,
    Any = 2,
}

impl fmt::Display for SeasonPackUpgradeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SeasonPackUpgradeType::All => "All",
            SeasonPackUpgradeType::Threshold => "Threshold",
            SeasonPackUpgradeType::Any => "Any",
        })
    }
}

/// How the release reached the engine (`ReleaseDecisionInformation`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReleaseDecisionInformation {
    pub pushed_release: bool,
    /// `None` for RSS sync / pushed releases.
    pub search_criteria: Option<SearchCriteria>,
}

impl ReleaseDecisionInformation {
    pub fn new(pushed_release: bool, search_criteria: Option<SearchCriteria>) -> Self {
        Self {
            pushed_release,
            search_criteria,
        }
    }

    /// A decision made for a search with these criteria.
    pub fn search(criteria: SearchCriteria) -> Self {
        Self::new(false, Some(criteria))
    }
}
