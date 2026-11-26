//! Qualities: shared type definitions (in `types.rs`, ported from upstream
//! `NzbDrone.Core/Qualities`), default quality definitions, the quality
//! finder, media file extensions and quality parsing from release names
//! (`NzbDrone.Core/Parser/QualityParser.cs`).
//!
//! Owner: the quality-parser module. The public types re-exported here are
//! used across the workspace; do not change their ids, names or serialised
//! form.

mod definitions;
pub mod extensions;
mod finder;
mod parser;
mod types;

pub use definitions::{
    default_quality_definition, default_quality_definitions, default_weight,
    DefaultQualityDefinition, QualityDefinition, DEFAULT_QUALITY_DEFINITIONS,
    QUALITY_DEFINITION_LIMIT_MAX, QUALITY_DEFINITION_LIMIT_MIN,
};
pub use finder::find_by_source_and_resolution;
pub use parser::{parse_quality, parse_quality_name, parse_resolution, Resolution};
pub use types::{Quality, QualityDetectionSource, QualityModel, QualitySource, Revision};
