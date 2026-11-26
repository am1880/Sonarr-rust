//! The download decision engine, ported from upstream
//! `NzbDrone.Core/DecisionEngine`.
//!
//! - [`DownloadDecisionMaker`] turns raw releases into [`DownloadDecision`]s:
//!   it parses and maps them through the [`ports::ReleaseMapper`] port, then
//!   runs every [`DownloadSpecification`] (one per upstream
//!   `Specifications/**` class, see [`specifications`]) in priority groups.
//! - [`prioritize_decisions`] ranks decisions best first
//!   (`DownloadDecisionPriorizationService` / `DownloadDecisionComparer`).
//! - [`UpgradableSpecification`] and [`QualityModelComparer`] hold the
//!   upgrade / cutoff logic shared with other modules.
//! - [`term_matcher`] matches release-profile terms.
//!
//! Upstream services the specifications call are [`ports`] traits the
//! caller implements; config values and delay/release profiles are passed
//! as a [`DecisionSettings`] snapshot.
//!
//! Owner: the decision-engine module.

pub mod comparer;
pub mod format;
pub mod maker;
pub mod ports;
pub mod quality_comparer;
pub mod search_criteria;
pub mod settings;
pub mod specification;
pub mod specifications;
pub mod term_matcher;
pub mod types;
pub mod upgradable;

pub use comparer::{prioritize_decisions, DownloadDecisionComparer, PrioritizationContext};
pub use maker::DownloadDecisionMaker;
pub use ports::DecisionPorts;
pub use quality_comparer::QualityModelComparer;
pub use search_criteria::{SearchCriteria, SearchKind};
pub use settings::{DecisionConfig, DecisionSettings};
pub use specification::{DecisionError, DownloadSpecification, SpecContext};
pub use term_matcher::{TermMatcher, TermMatcherService};
pub use types::{
    DownloadDecision, DownloadRejectionReason, DownloadSpecDecision, ProperDownloadTypes,
    Rejection, RejectionType, ReleaseDecisionInformation, SeasonPackUpgradeType,
    SpecificationPriority, UpgradeableRejectReason,
};
pub use upgradable::UpgradableSpecification;
