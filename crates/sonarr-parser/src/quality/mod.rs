//! Qualities: shared type definitions (in `types.rs`, ported from upstream
//! `NzbDrone.Core/Qualities`) and quality parsing from release names
//! (to be ported from `NzbDrone.Core/Parser/QualityParser.cs`).
//!
//! Owner: the quality-parser module. The public types re-exported here are
//! used across the workspace; do not change their ids, names or serialised
//! form. Upstream's `DefaultQualityDefinitions` (weights/sizes) may be added
//! here by the owner.

mod types;

pub use types::{Quality, QualityDetectionSource, QualityModel, QualitySource, Revision};

/// Parses the quality (source, resolution, revision) of a release or file
/// name (upstream `QualityParser.ParseQuality`).
///
/// Placeholder: always returns [`Quality::UNKNOWN`] until implemented.
pub fn parse_quality(name: &str) -> QualityModel {
    let _ = name;
    QualityModel::default()
}
