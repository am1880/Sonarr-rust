//! `CustomFormats/CustomFormatInput.cs` and the input-building halves of
//! `CustomFormatCalculationService.ParseCustomFormat(...)` overloads.
//!
//! Each builder is pure: callers load the series / file / release and
//! parse titles themselves, then pass the data in.

use std::borrow::Cow;
use std::collections::HashMap;

use sonarr_parser::{IndexerFlags, Language, ParsedEpisodeInfo, QualityModel, ReleaseType};

use crate::models::{EpisodeFile, LocalEpisode, RemoteEpisode, Series};

/// Everything a specification can look at (`CustomFormatInput`).
#[derive(Debug, Clone, Default)]
pub struct CustomFormatInput<'a> {
    pub episode_info: Option<Cow<'a, ParsedEpisodeInfo>>,
    pub series: Option<&'a Series>,
    /// Bytes.
    pub size: i64,
    pub indexer_flags: IndexerFlags,
    pub languages: Cow<'a, [Language]>,
    /// File name, also matched by release-title specifications.
    pub filename: Option<String>,
    pub release_type: ReleaseType,
}

/// A previously seen release identified by its source title: the shared
/// shape of upstream's `Blocklist` and `EpisodeHistory` overloads.
#[derive(Debug, Clone, Default)]
pub struct SourceTitleRelease<'a> {
    pub source_title: &'a str,
    /// `Parser.ParseTitle(source_title)`, if it parsed.
    pub parsed: Option<&'a ParsedEpisodeInfo>,
    pub quality: QualityModel,
    pub languages: &'a [Language],
    pub size: i64,
    pub indexer_flags: IndexerFlags,
    pub release_type: ReleaseType,
}

/// Upstream `Path.GetFileName`: the part after the last separator.
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl<'a> CustomFormatInput<'a> {
    /// `ParseCustomFormat(RemoteEpisode, long size)`.
    pub fn from_remote_episode(remote: &'a RemoteEpisode, size: i64) -> Self {
        Self {
            episode_info: Some(Cow::Borrowed(&remote.parsed_episode_info)),
            series: remote.series.as_ref(),
            size,
            languages: Cow::Borrowed(&remote.languages),
            indexer_flags: remote.release.indexer_flags,
            release_type: remote.parsed_episode_info.release_type(),
            filename: None,
        }
    }

    /// `ParseCustomFormat(EpisodeFile, Series)`.
    ///
    /// The release title is the scene name, else the original file name,
    /// else the file name of the relative path.
    pub fn from_episode_file(file: &'a EpisodeFile, series: &'a Series) -> Self {
        let release_title = if let Some(scene) = non_blank(file.scene_name.as_deref()) {
            tracing::trace!("Using scene name for release title: {}", scene);
            scene.to_owned()
        } else if let Some(original) = non_blank(file.original_file_path.as_deref()) {
            let name = file_name(original);
            tracing::trace!("Using original file path for release title: {}", name);
            name.to_owned()
        } else if let Some(relative) = non_blank(Some(file.relative_path.as_str())) {
            let name = file_name(relative);
            tracing::trace!("Using relative path for release title: {}", name);
            name.to_owned()
        } else {
            String::new()
        };

        let episode_info = ParsedEpisodeInfo {
            series_title: series.title.clone(),
            release_title,
            quality: file.quality,
            languages: file.languages.clone(),
            release_group: file.release_group.clone(),
            ..Default::default()
        };

        Self {
            episode_info: Some(Cow::Owned(episode_info)),
            series: Some(series),
            size: file.size,
            languages: Cow::Borrowed(&file.languages),
            indexer_flags: file.indexer_flags,
            release_type: file.release_type,
            filename: Some(file_name(&file.relative_path).to_owned()),
        }
    }

    /// `ParseCustomFormat(Blocklist, Series)` and
    /// `ParseCustomFormat(EpisodeHistory, Series)`.
    pub fn from_source_title(release: &SourceTitleRelease<'a>, series: &'a Series) -> Self {
        let episode_info = ParsedEpisodeInfo {
            series_title: series.title.clone(),
            release_title: release
                .parsed
                .map(|p| p.release_title.clone())
                .unwrap_or_else(|| release.source_title.to_owned()),
            quality: release.quality,
            languages: release.languages.to_vec(),
            release_group: release.parsed.and_then(|p| p.release_group.clone()),
            ..Default::default()
        };

        Self {
            episode_info: Some(Cow::Owned(episode_info)),
            series: Some(series),
            size: release.size,
            languages: Cow::Borrowed(release.languages),
            indexer_flags: release.indexer_flags,
            release_type: release.release_type,
            filename: None,
        }
    }

    /// `ParseCustomFormat(LocalEpisode, string fileName)`.
    pub fn from_local_episode(local: &'a LocalEpisode, file_name_for_calc: &str) -> Self {
        let release_title = match non_blank(local.scene_name.as_deref()) {
            Some(scene) => scene.to_owned(),
            None => file_name(&local.path).to_owned(),
        };
        let episode_info = ParsedEpisodeInfo {
            series_title: local
                .series
                .as_ref()
                .map(|s| s.title.clone())
                .unwrap_or_default(),
            release_title,
            quality: local.quality,
            languages: local.languages.clone(),
            release_group: local.release_group.clone(),
            ..Default::default()
        };

        Self {
            episode_info: Some(Cow::Owned(episode_info)),
            series: local.series.as_ref(),
            size: local.size,
            languages: Cow::Borrowed(&local.languages),
            indexer_flags: local.indexer_flags,
            release_type: local.release_type,
            filename: Some(file_name_for_calc.to_owned()),
        }
    }
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.trim().is_empty())
}

/// The `size`, `indexerFlags` and `releaseType` an `EpisodeHistory` row's
/// `Data` dictionary carries, parsed as upstream does (`long.TryParse`,
/// `Enum.TryParse<IndexerFlags>(ignoreCase: true)`,
/// `Enum.TryParse<ReleaseType>`); unparseable values become defaults.
pub fn history_data_values(data: &HashMap<String, String>) -> (i64, IndexerFlags, ReleaseType) {
    let size = data
        .get("size")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let indexer_flags = data
        .get("indexerFlags")
        .and_then(|s| parse_indexer_flags(s))
        .unwrap_or_default();
    let release_type = data
        .get("releaseType")
        .and_then(|s| parse_release_type(s))
        .unwrap_or_default();
    (size, indexer_flags, release_type)
}

/// `Enum.TryParse<IndexerFlags>(value, ignoreCase: true)`: a number or a
/// comma-separated list of flag names (as `IndexerFlags.ToString()` writes).
pub fn parse_indexer_flags(value: &str) -> Option<IndexerFlags> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(n) = value.parse::<i32>() {
        return Some(IndexerFlags(n));
    }
    let mut flags = IndexerFlags::NONE;
    for part in value.split(',') {
        let part = part.trim();
        let (flag, _) = INDEXER_FLAG_NAMES
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(part))?;
        flags.insert(IndexerFlags(*flag));
    }
    Some(flags)
}

/// `Enum.TryParse<ReleaseType>(value)` (case-sensitive): a name or number.
pub fn parse_release_type(value: &str) -> Option<ReleaseType> {
    let value = value.trim();
    if let Ok(n) = value.parse::<i32>() {
        return ReleaseType::from_i32(n);
    }
    RELEASE_TYPE_NAMES
        .iter()
        .find(|(_, name)| *name == value)
        .and_then(|(v, _)| ReleaseType::from_i32(*v))
}

/// Upstream `IndexerFlags` member names and values, in declaration order.
pub(crate) const INDEXER_FLAG_NAMES: [(i32, &str); 9] = [
    (1, "Freeleech"),
    (2, "Halfleech"),
    (4, "DoubleUpload"),
    (8, "Internal"),
    (16, "Scene"),
    (32, "Freeleech75"),
    (64, "Freeleech25"),
    (128, "Nuked"),
    (256, "Subtitles"),
];

/// Upstream `ReleaseType` member names and values, in declaration order.
pub(crate) const RELEASE_TYPE_NAMES: [(i32, &str); 5] = [
    (0, "Unknown"),
    (1, "SingleEpisode"),
    (2, "MultiEpisode"),
    (3, "SeasonPack"),
    (4, "MultiSeasonPack"),
];
