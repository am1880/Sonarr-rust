//! Naming-format validation: upstream `Organizer/FileNameValidation.cs`
//! (the format validators used by the naming settings API) and
//! `FileNameValidationService.cs` (checking that a sample file name parses
//! back to its episodes).

use std::sync::LazyLock;

use regex::Regex;
use sonarr_parser::ParsedEpisodeInfo;

use super::patterns::{
    has_absolute_episode_pattern, has_season_episode_pattern, AIR_DATE_REGEX, EPISODE_REGEX,
    SEASON_REGEX, SERIES_TITLE_REGEX,
};
use super::sample::SampleResult;
use super::tokens::BAD_CHARACTERS;
use crate::models::Episode;

// Static patterns below are verified by the naming validation tests.

/// Upstream `FileNameValidation.SeasonFolderRegex`.
static SEASON_FOLDER_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\{season(:\d+)?\})").expect("valid regex"));

/// Upstream `FileNameValidation.OriginalTokenRegex`.
static ORIGINAL_TOKEN_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\{original[- ._](?:title|filename)\})").expect("valid regex")
});

/// Upstream `DiskScanService.ExcludedSubFoldersRegex`.
static EXCLUDED_SUB_FOLDERS_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\\|/|^)(?:@eadir|\.@__thumb|plex versions|\.[^\\/]+)(?:\\|/)")
        .expect("valid regex")
});

/// Upstream `DiskScanService.ExcludedExtrasSubFolderRegex`.
static EXCLUDED_EXTRAS_SUB_FOLDER_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\\|/|^)(?:extras|extrafanart|behind the scenes|deleted scenes|featurettes|interviews|other|scenes|samples|shorts|trailers|theme[-_. ]music|backdrops)(?:\\|/)",
    )
    .expect("valid regex")
});

/// Characters .NET's `Path.GetInvalidPathChars()` reports on Linux.
const INVALID_PATH_CHARS: &[char] = &['\0'];

/// Message of upstream's `NotEmptyValidator`.
pub const NOT_EMPTY_MESSAGE: &str = "Must not be empty";

/// The naming settings a format belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatKind {
    StandardEpisode,
    DailyEpisode,
    AnimeEpisode,
    SeriesFolder,
    SeasonFolder,
    SpecialsFolder,
    CustomColonReplacement,
}

/// Upstream `ValidStandardEpisodeFormatValidator`.
pub fn is_valid_standard_episode_format(value: &str) -> bool {
    has_season_episode_pattern(value)
        || (SEASON_REGEX.is_match(value) && EPISODE_REGEX.is_match(value))
        || ORIGINAL_TOKEN_REGEX.is_match(value)
}

/// Upstream `ValidDailyEpisodeFormatValidator`.
pub fn is_valid_daily_episode_format(value: &str) -> bool {
    is_valid_standard_episode_format(value) || AIR_DATE_REGEX.is_match(value)
}

/// Upstream `ValidAnimeEpisodeFormatValidator`.
pub fn is_valid_anime_episode_format(value: &str) -> bool {
    is_valid_standard_episode_format(value) || has_absolute_episode_pattern(value)
}

/// Upstream `IllegalCharactersValidator`: the illegal path characters in
/// `value` (empty when valid).
pub fn illegal_characters(value: &str) -> String {
    INVALID_PATH_CHARS
        .iter()
        .filter(|c| value.contains(**c))
        .collect()
}

/// Upstream `IllegalColonCharactersValidator`: the characters a custom
/// colon replacement must not contain that `value` does contain.
pub fn illegal_colon_replacement_characters(value: &str) -> String {
    BAD_CHARACTERS
        .iter()
        .copied()
        .chain([":"])
        .filter(|c| value.contains(c))
        .collect()
}

/// Upstream `DiskScanService.FilteredSubFolderMatches`.
pub fn filtered_sub_folder_matches(subfolder: &str) -> Vec<String> {
    EXCLUDED_SUB_FOLDERS_REGEX
        .find_iter(subfolder)
        .chain(EXCLUDED_EXTRAS_SUB_FOLDER_REGEX.find_iter(subfolder))
        .map(|m| m.as_str().to_string())
        .collect()
}

/// Validates a naming format as upstream's `FileNameValidation` rules do,
/// returning every failure message (empty when valid).
pub fn validate_format(kind: FormatKind, value: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let blank = value.trim().is_empty();

    if kind != FormatKind::CustomColonReplacement && blank {
        errors.push(NOT_EMPTY_MESSAGE.to_string());
    }

    if kind == FormatKind::CustomColonReplacement && !blank {
        let illegal = illegal_colon_replacement_characters(value);
        if !illegal.is_empty() {
            errors.push(format!("Contains illegal characters: {illegal}"));
        }
    }

    if !blank {
        let illegal = illegal_characters(value);
        if !illegal.is_empty() {
            errors.push(format!("Contains illegal characters: {illegal}"));
        }
    }

    match kind {
        FormatKind::StandardEpisode => {
            if !is_valid_standard_episode_format(value) {
                errors.push("Must contain season and episode numbers OR Original Title".into());
            }
        }
        FormatKind::DailyEpisode => {
            if !is_valid_daily_episode_format(value) {
                errors.push("Must contain Air Date OR Season and Episode OR Original Title".into());
            }
        }
        FormatKind::AnimeEpisode => {
            if !is_valid_anime_episode_format(value) {
                errors.push(
                    "Must contain Absolute Episode number OR Season and Episode OR Original Title"
                        .into(),
                );
            }
        }
        FormatKind::SeriesFolder => {
            if !SERIES_TITLE_REGEX.is_match(value) {
                errors.push("Must contain series title".into());
            }
        }
        FormatKind::SeasonFolder => {
            if !SEASON_FOLDER_REGEX.is_match(value) {
                errors.push("Must contain season number".into());
            }
        }
        FormatKind::SpecialsFolder => {
            if !blank {
                let matches = filtered_sub_folder_matches(&format!("{value}/"));
                if !matches.is_empty() {
                    let joined: String = matches.iter().map(|m| m.trim_end_matches('/')).collect();
                    errors.push(format!("Matches excluded subfolder pattern: {joined}"));
                }
            }
        }
        FormatKind::CustomColonReplacement => {}
    }

    errors
}

/// Upstream's `ValidationFailure` for a sample file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationFailure {
    pub property_name: String,
    pub error_message: String,
}

/// Upstream `FileNameValidationService.ERROR_MESSAGE`.
pub const INVALID_FILE_NAMES_MESSAGE: &str = "Produces invalid file names";

fn failure(property: &str) -> ValidationFailure {
    ValidationFailure {
        property_name: property.to_string(),
        error_message: INVALID_FILE_NAMES_MESSAGE.to_string(),
    }
}

/// Parses a sample file name as upstream does (`ParsePath` when it has a
/// directory separator, else `ParseTitle`).
fn parse_sample(file_name: &str) -> Option<ParsedEpisodeInfo> {
    if file_name.contains('/') {
        sonarr_parser::title::parse_path(file_name)
    } else {
        sonarr_parser::title::parse_title(file_name)
    }
}

/// Upstream `ValidateStandardFilename`.
pub fn validate_standard_filename(sample: &SampleResult) -> Option<ValidationFailure> {
    validate_standard_parsed(sample, parse_sample(&sample.file_name).as_ref())
}

/// Upstream `ValidateDailyFilename`.
pub fn validate_daily_filename(sample: &SampleResult) -> Option<ValidationFailure> {
    validate_daily_parsed(sample, parse_sample(&sample.file_name).as_ref())
}

/// Upstream `ValidateAnimeFilename`.
pub fn validate_anime_filename(sample: &SampleResult) -> Option<ValidationFailure> {
    validate_anime_parsed(sample, parse_sample(&sample.file_name).as_ref())
}

/// [`validate_standard_filename`] against an already parsed sample.
pub fn validate_standard_parsed(
    sample: &SampleResult,
    parsed: Option<&ParsedEpisodeInfo>,
) -> Option<ValidationFailure> {
    let property = "StandardEpisodeFormat";
    let Some(parsed) = parsed else {
        return Some(failure(property));
    };
    (!season_and_episode_numbers_match(&sample.episodes, parsed)).then(|| failure(property))
}

/// [`validate_daily_filename`] against an already parsed sample.
pub fn validate_daily_parsed(
    sample: &SampleResult,
    parsed: Option<&ParsedEpisodeInfo>,
) -> Option<ValidationFailure> {
    let property = "DailyEpisodeFormat";
    let Some(parsed) = parsed else {
        return Some(failure(property));
    };

    if parsed.is_daily() {
        let expected = match sample.episodes.as_slice() {
            [single] => single.air_date.as_deref(),
            _ => return Some(failure(property)),
        };
        return (parsed.air_date.as_deref() != expected).then(|| failure(property));
    }

    (!season_and_episode_numbers_match(&sample.episodes, parsed)).then(|| failure(property))
}

/// [`validate_anime_filename`] against an already parsed sample.
pub fn validate_anime_parsed(
    sample: &SampleResult,
    parsed: Option<&ParsedEpisodeInfo>,
) -> Option<ValidationFailure> {
    let property = "AnimeEpisodeFormat";
    let Some(parsed) = parsed else {
        return Some(failure(property));
    };

    if let Some(first_absolute) = parsed.absolute_episode_numbers.first() {
        let expected = sample
            .episodes
            .first()
            .and_then(|e| e.absolute_episode_number);
        return (Some(*first_absolute) != expected).then(|| failure(property));
    }

    (!season_and_episode_numbers_match(&sample.episodes, parsed)).then(|| failure(property))
}

/// Upstream `ValidateSeasonAndEpisodeNumbers`.
fn season_and_episode_numbers_match(episodes: &[Episode], parsed: &ParsedEpisodeInfo) -> bool {
    let Some(first) = episodes.first() else {
        return false;
    };
    if !parsed.season_numbers.contains(&first.season_number) {
        return false;
    }

    let mut parsed_numbers = parsed.episode_numbers.clone();
    parsed_numbers.sort_unstable();
    let mut expected: Vec<i32> = episodes.iter().map(|e| e.episode_number).collect();
    expected.sort_unstable();
    parsed_numbers == expected
}
