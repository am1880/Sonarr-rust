//! Release title and file path parsing, to be ported from upstream
//! `NzbDrone.Core/Parser/Parser.cs` (the report-title regex table, series
//! title cleaning, release group extraction, episode title normalisation).
//!
//! Owner: the title-parser module. The functions below are the public entry
//! points other crates code against; they are placeholders until ported.

use crate::model::ParsedEpisodeInfo;

/// Parses a release title (upstream `Parser.ParseTitle`).
///
/// Placeholder: always returns `None` until implemented.
pub fn parse_title(title: &str) -> Option<ParsedEpisodeInfo> {
    let _ = title;
    None
}

/// Parses a file path, falling back to the parent folder name
/// (upstream `Parser.ParsePath`).
///
/// Placeholder: always returns `None` until implemented.
pub fn parse_path(path: &str) -> Option<ParsedEpisodeInfo> {
    let _ = path;
    None
}

/// Extracts the release group from a title (upstream
/// `ReleaseGroupParser.ParseReleaseGroup` / `Parser.ParseReleaseGroup`).
///
/// Placeholder: always returns `None` until implemented.
pub fn parse_release_group(title: &str) -> Option<String> {
    let _ = title;
    None
}

/// Normalises a series title for matching (upstream `Parser.CleanSeriesTitle`,
/// e.g. `"The Office (US)"` -> `"theofficeus"`).
///
/// Placeholder: lowercases and keeps only alphanumerics until implemented.
pub fn clean_series_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Normalises an episode title for comparison (upstream
/// `Parser.NormalizeEpisodeTitle`).
///
/// Placeholder: trims and lowercases until implemented.
pub fn normalize_episode_title(title: &str) -> String {
    title.trim().to_lowercase()
}
