//! Release and file name parsing for Sonarr.
//!
//! This crate is pure (no I/O) and depends on nothing else in the workspace.
//! It ports upstream's `NzbDrone.Core/Parser`, `Qualities` and `Languages`.
//!
//! Module ownership:
//! - [`model`]: parsed result types (`ParsedEpisodeInfo`, `SeriesTitleInfo`, ...).
//! - [`title`]: release title / path parsing (`Parser.cs`).
//! - [`quality`]: quality types and quality parsing (`QualityParser.cs`).
//! - [`language`]: language types and language parsing (`LanguageParser.cs`).

pub mod language;
pub mod model;
pub mod quality;
pub mod title;

pub use language::Language;
pub use model::{IndexerFlags, ParsedEpisodeInfo, ReleaseType, SeriesTitleInfo, SubtitleTitleInfo};
pub use quality::{Quality, QualityModel, QualitySource, Revision};
