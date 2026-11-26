//! Upstream `Organizer/FileNameBuilder.cs`: builds episode file names,
//! file paths and series/season folder names from a [`NamingConfig`].

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::languages::two_letter_code;
use super::media_info_format::{
    format_audio_channels, format_audio_codec, format_video_codec, format_video_dynamic_range,
    format_video_dynamic_range_type,
};
use super::patterns::{
    absolute_episode_formats, has_episode_identifier, season_episode_formats,
    ABSOLUTE_EPISODE_REGEX, EPISODE_REGEX, SEASON_REGEX,
};
use super::titles::{
    clean_title, clean_title_the, clean_title_the_year, title_first_character, title_the,
    title_without_year, title_year,
};
use super::tokens::{
    byte_count, clean_file_name, clean_folder_name, collapse_repeated_separators, format_number,
    max_length_from_formatter, replace_reserved_device_names, replace_tokens, simplify_token,
    token_matches, trim_trailing_separators, truncate, truncate_bytes, TokenHandlers, TITLE_REGEX,
};
use super::NamingError;
use crate::models::{
    CustomFormat, Episode, EpisodeFile, MediaInfo, MultiEpisodeStyle, NamingConfig,
    QualityDefinition, QualityModel, Series, SeriesType,
};

/// Characters trimmed from the end of episode titles
/// (upstream `EpisodeTitleTrimCharacters`).
const EPISODE_TITLE_TRIM_CHARACTERS: [char; 3] = [' ', '.', '?'];

/// Minimum media-info schema revisions some tokens need (upstream
/// `MinimumMediaInfoSchemaRevisions`), keyed by simplified token.
const MINIMUM_MEDIA_INFO_SCHEMA_REVISIONS: [(&str, i32); 2] = [
    ("mediainfovideodynamicrange", 5),
    ("mediainfovideodynamicrangetype", 11),
];

// Static pattern (upstream `MultiPartCleanupRegex`), verified by tests.
static MULTI_PART_CLEANUP_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?::?\s?(?:\(\d+\)|(Part|Pt\.?)\s?\d+))$").expect("valid multi-part regex")
});

/// File-system length limits (upstream `LongPathSupport`), in UTF-8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathLimits {
    /// Maximum length of a whole path (`MAX_PATH`).
    pub max_path: i64,
    /// Maximum length of one path segment (`MAX_NAME`).
    pub max_file_name: i64,
}

impl Default for PathLimits {
    /// Upstream's Linux defaults: 4096-byte paths, 255-byte names.
    fn default() -> Self {
        Self {
            max_path: 4096,
            max_file_name: 255,
        }
    }
}

impl PathLimits {
    /// The defaults, overridden by the `MAX_PATH` / `MAX_NAME` environment
    /// variables as upstream does.
    pub fn from_env() -> Self {
        let read = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<i64>().ok())
        };
        let defaults = Self::default();
        Self {
            max_path: read("MAX_PATH").unwrap_or(defaults.max_path),
            max_file_name: read("MAX_NAME").unwrap_or(defaults.max_file_name),
        }
    }
}

/// Re-reads media info for a file whose stored media info is too old for a
/// token in the format (upstream `IUpdateMediaInfo.Update`). Returns the
/// refreshed media info, or `None` to keep the current one.
pub type MediaInfoUpdater<'a> = &'a dyn Fn(&EpisodeFile, &Series) -> Option<MediaInfo>;

/// Builds file and folder names from naming settings (upstream
/// `FileNameBuilder`). Pure: everything upstream fetches from services
/// (naming config, quality definitions, custom formats, media-info
/// refreshes) is passed in.
#[derive(Clone, Copy)]
pub struct FileNameBuilder<'a> {
    config: &'a NamingConfig,
    quality_definitions: &'a [QualityDefinition],
    media_info_updater: Option<MediaInfoUpdater<'a>>,
    limits: PathLimits,
}

impl std::fmt::Debug for FileNameBuilder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileNameBuilder")
            .field("config", self.config)
            .field("quality_definitions", &self.quality_definitions.len())
            .field("media_info_updater", &self.media_info_updater.is_some())
            .field("limits", &self.limits)
            .finish()
    }
}

impl<'a> FileNameBuilder<'a> {
    /// A builder for `config`, using quality names as quality titles and
    /// the default path limits.
    pub fn new(config: &'a NamingConfig) -> Self {
        Self {
            config,
            quality_definitions: &[],
            media_info_updater: None,
            limits: PathLimits::default(),
        }
    }

    /// Uses these definitions' titles for `{Quality Title}`; qualities
    /// without a definition fall back to their name.
    pub fn with_quality_definitions(mut self, definitions: &'a [QualityDefinition]) -> Self {
        self.quality_definitions = definitions;
        self
    }

    /// Sets the hook that refreshes outdated media info.
    pub fn with_media_info_updater(mut self, updater: MediaInfoUpdater<'a>) -> Self {
        self.media_info_updater = Some(updater);
        self
    }

    /// Sets the file-system length limits.
    pub fn with_path_limits(mut self, limits: PathLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The naming settings in use.
    pub fn config(&self) -> &'a NamingConfig {
        self.config
    }

    /// Upstream `BuildFileName`: the file name (with `extension`, which may
    /// be empty) for `episodes` of `series` stored in `episode_file`.
    /// `custom_formats` are the formats matching the file.
    pub fn build_file_name(
        &self,
        episodes: &[Episode],
        series: &Series,
        episode_file: &EpisodeFile,
        extension: &str,
        custom_formats: &[CustomFormat],
    ) -> Result<String, NamingError> {
        self.build_file_name_with_max_path(
            episodes,
            series,
            episode_file,
            extension,
            self.limits.max_path,
            custom_formats,
        )
    }

    /// Upstream `BuildFilePath`: the full path (series folder, season
    /// folder when enabled, file name) for the file.
    pub fn build_file_path(
        &self,
        episodes: &[Episode],
        series: &Series,
        episode_file: &EpisodeFile,
        extension: &str,
        custom_formats: &[CustomFormat],
    ) -> Result<String, NamingError> {
        if extension.trim().is_empty() {
            return Err(NamingError::EmptyExtension);
        }
        let first = episodes.first().ok_or(NamingError::NoEpisodes)?;

        let season_path = self.build_season_path(series, first.season_number);
        let remaining = self.limits.max_path - byte_count(&season_path) - 1;
        let file_name = self.build_file_name_with_max_path(
            episodes,
            series,
            episode_file,
            extension,
            remaining,
            custom_formats,
        )?;

        Ok(join_path(&season_path, &file_name))
    }

    /// Upstream `BuildSeasonPath`: the series path plus the season folder
    /// when the series uses season folders.
    pub fn build_season_path(&self, series: &Series, season_number: i32) -> String {
        if series.season_folder {
            let season_folder = clean_file_name(&self.get_season_folder(series, season_number));
            join_path(&series.path, &season_folder)
        } else {
            series.path.clone()
        }
    }

    /// Upstream `GetSeriesFolder(series)`.
    pub fn get_series_folder(&self, series: &Series) -> String {
        self.get_series_folder_with_title(series, &series.title)
    }

    /// Upstream `GetSeriesFolder(series, title)`: the series folder name
    /// using `title` in place of the series title.
    pub fn get_series_folder_with_title(&self, series: &Series, title: &str) -> String {
        let mut handlers = TokenHandlers::new();
        add_series_tokens(&mut handlers, series, title);
        add_id_tokens(&mut handlers, series);

        let folder = replace_tokens(
            &self.config.series_folder_format,
            &handlers,
            self.config,
            false,
        );
        let folder = clean_folder_name(&folder);
        let folder = replace_reserved_device_names(&folder);
        folder.replace("{ellipsis}", "...")
    }

    /// Upstream `GetSeasonFolder`: the season (or, for season 0, specials)
    /// folder name.
    pub fn get_season_folder(&self, series: &Series, season_number: i32) -> String {
        let season_title = series
            .season(season_number)
            .and_then(|s| s.title.clone())
            .unwrap_or_default();

        let mut handlers = TokenHandlers::new();
        add_series_tokens(&mut handlers, series, &series.title);
        add_id_tokens(&mut handlers, series);
        add_season_number_token(&mut handlers, season_number);
        add_season_title_tokens(&mut handlers, &season_title);

        let format = if season_number == 0 {
            &self.config.specials_folder_format
        } else {
            &self.config.season_folder_format
        };

        let folder = replace_tokens(format, &handlers, self.config, false);
        let folder = clean_folder_name(&folder)
            .trim_matches([' ', '.', '-', '_'])
            .to_string();
        let folder = replace_reserved_device_names(&folder);
        folder.replace("{ellipsis}", "...")
    }

    /// Upstream `RequiresEpisodeTitle`: whether the format that would be
    /// used for these episodes contains an episode title token.
    pub fn requires_episode_title(&self, series: &Series, episodes: &[Episode]) -> bool {
        let config = self.config;
        if !config.rename_episodes {
            return false;
        }

        let mut pattern = &config.standard_episode_format;
        if series.series_type == SeriesType::Daily {
            pattern = &config.daily_episode_format;
        }
        if series.series_type == SeriesType::Anime
            && episodes.iter().all(|e| e.absolute_episode_number.is_some())
        {
            pattern = &config.anime_episode_format;
        }

        let episode_title = simplify_token("{Episode Title}");
        let episode_clean_title = simplify_token("{Episode CleanTitle}");
        token_matches(pattern).iter().any(|m| {
            let token = simplify_token(&m.token);
            token == episode_title || token == episode_clean_title
        })
    }

    /// Upstream `RequiresAbsoluteEpisodeNumber`: whether the anime format
    /// contains an absolute episode number.
    pub fn requires_absolute_episode_number(&self) -> bool {
        ABSOLUTE_EPISODE_REGEX.is_match(&self.config.anime_episode_format)
    }

    fn build_file_name_with_max_path(
        &self,
        episodes: &[Episode],
        series: &Series,
        episode_file: &EpisodeFile,
        extension: &str,
        max_path: i64,
        custom_formats: &[CustomFormat],
    ) -> Result<String, NamingError> {
        let config = self.config;

        if !config.rename_episodes {
            return Ok(format!(
                "{}{}",
                original_title(episode_file, true),
                extension
            ));
        }

        let empty_format =
            |format: &str, kind: SeriesType| format.trim().is_empty() && series.series_type == kind;
        if empty_format(&config.standard_episode_format, SeriesType::Standard) {
            return Err(NamingError::Format(
                "Standard episode format cannot be empty".into(),
            ));
        }
        if empty_format(&config.daily_episode_format, SeriesType::Daily) {
            return Err(NamingError::Format(
                "Daily episode format cannot be empty".into(),
            ));
        }
        if empty_format(&config.anime_episode_format, SeriesType::Anime) {
            return Err(NamingError::Format(
                "Anime episode format cannot be empty".into(),
            ));
        }

        let mut sorted: Vec<&Episode> = episodes.iter().collect();
        sorted.sort_by_key(|e| (e.season_number, e.episode_number));
        let first = *sorted.first().ok_or(NamingError::NoEpisodes)?;

        let mut pattern = &config.standard_episode_format;
        if series.series_type == SeriesType::Daily && first.season_number > 0 {
            pattern = &config.daily_episode_format;
        }
        if series.series_type == SeriesType::Anime
            && (sorted.iter().all(|e| e.absolute_episode_number.is_some())
                || !self.requires_absolute_episode_number())
        {
            pattern = &config.anime_episode_format;
        }

        let split_patterns: Vec<&str> = pattern
            .split(['\\', '/'])
            .filter(|s| !s.is_empty())
            .collect();

        let mut media_info = episode_file.media_info.clone();
        let mut components = Vec::with_capacity(split_patterns.len());

        for (i, split_pattern) in split_patterns.iter().enumerate() {
            let pattern_has_episode_identifier = has_episode_identifier(split_pattern);

            let mut numbering = TokenHandlers::new();
            let split_pattern =
                add_season_episode_numbering_tokens(split_pattern, &mut numbering, &sorted, config);
            let split_pattern = add_absolute_numbering_tokens(
                &split_pattern,
                &mut numbering,
                series,
                &sorted,
                config,
            );
            let split_pattern = split_pattern.replace("...", "{{ellipsis}}");

            self.update_media_info_if_needed(&split_pattern, episode_file, series, &mut media_info);

            let mut handlers = numbering;
            add_series_tokens(&mut handlers, series, &series.title);
            add_id_tokens(&mut handlers, series);
            add_episode_tokens(&mut handlers, first);
            add_episode_title_placeholder_tokens(&mut handlers);
            add_episode_file_tokens(
                &mut handlers,
                episode_file,
                !pattern_has_episode_identifier || episode_file.id.get() == 0,
            );
            self.add_quality_tokens(&mut handlers, series, &episode_file.quality);
            if let Some(info) = media_info.as_ref() {
                add_media_info_tokens(&mut handlers, episode_file, info);
            }
            add_custom_format_tokens(&mut handlers, custom_formats);

            let component = replace_tokens(&split_pattern, &handlers, config, true)
                .trim()
                .to_string();

            let mut max_segment_length = self.limits.max_file_name.min(max_path);
            if i == split_patterns.len() - 1 {
                max_segment_length -= byte_count(extension);
            }
            let max_episode_title_length =
                max_segment_length - length_without_episode_title(&component, config);

            add_episode_title_tokens(&mut handlers, &sorted, max_episode_title_length);
            let component = replace_tokens(&component, &handlers, config, false)
                .trim()
                .to_string();

            let component = collapse_repeated_separators(&component);
            let component = trim_trailing_separators(&component);
            let component = component.replace("{ellipsis}", "...");
            let component = replace_reserved_device_names(&component);

            components.push(component);
        }

        Ok(format!("{}{}", components.join("/"), extension))
    }

    /// Upstream `UpdateMediaInfoIfNeeded`.
    fn update_media_info_if_needed(
        &self,
        pattern: &str,
        episode_file: &EpisodeFile,
        series: &Series,
        media_info: &mut Option<MediaInfo>,
    ) {
        if series.path.trim().is_empty() {
            return;
        }

        let schema_revision = media_info.as_ref().map_or(0, |m| m.schema_revision);
        let should_update = TITLE_REGEX.find_iter(pattern).any(|m| {
            let key = simplify_token(m.as_str());
            MINIMUM_MEDIA_INFO_SCHEMA_REVISIONS
                .iter()
                .any(|(token, revision)| *token == key && schema_revision < *revision)
        });

        if !should_update {
            return;
        }

        if let Some(updater) = self.media_info_updater {
            let mut current = episode_file.clone();
            current.media_info = media_info.clone();
            if let Some(updated) = updater(&current, series) {
                *media_info = Some(updated);
            }
        }
    }

    /// Upstream `AddQualityTokens`.
    fn add_quality_tokens(
        &self,
        handlers: &mut TokenHandlers<'_>,
        series: &Series,
        quality: &QualityModel,
    ) {
        let quality_title = self
            .quality_definitions
            .iter()
            .find(|d| d.quality == quality.quality)
            .map_or_else(|| quality.quality.name.to_string(), |d| d.title.clone());

        let proper = if quality.revision.version > 1 {
            if series.series_type == SeriesType::Anime {
                format!("v{}", quality.revision.version)
            } else {
                "Proper".to_string()
            }
        } else {
            String::new()
        };
        let real = if quality.revision.real > 0 {
            "REAL".to_string()
        } else {
            String::new()
        };

        let full = format!("{quality_title} {proper} {real}");
        handlers.set("{Quality Full}", move |_| full.clone());
        let title = quality_title.clone();
        handlers.set("{Quality Title}", move |_| title.clone());
        handlers.set("{Quality Proper}", move |_| proper.clone());
        handlers.set("{Quality Real}", move |_| real.clone());
    }
}

/// `Path.Combine` for the result paths (Unix separators).
fn join_path(base: &str, child: &str) -> String {
    Path::new(base).join(child).to_string_lossy().into_owned()
}

/// Upstream `AddSeriesTokens`.
fn add_series_tokens<'h>(handlers: &mut TokenHandlers<'h>, series: &'h Series, title: &'h str) {
    let year = series.year;
    handlers.set("{Series Title}", move |m| {
        truncate(title, m.custom_format.as_deref())
    });
    handlers.set("{Series CleanTitle}", move |m| {
        truncate(&clean_title(title), m.custom_format.as_deref())
    });
    handlers.set("{Series TitleYear}", move |m| {
        truncate(&title_year(title, year), m.custom_format.as_deref())
    });
    handlers.set("{Series CleanTitleYear}", move |m| {
        truncate(
            &clean_title(&title_year(title, year)),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series TitleWithoutYear}", move |m| {
        truncate(&title_without_year(title), m.custom_format.as_deref())
    });
    handlers.set("{Series CleanTitleWithoutYear}", move |m| {
        truncate(
            &clean_title(&title_without_year(title)),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series TitleThe}", move |m| {
        truncate(&title_the(title), m.custom_format.as_deref())
    });
    handlers.set("{Series CleanTitleThe}", move |m| {
        truncate(&clean_title_the(title), m.custom_format.as_deref())
    });
    handlers.set("{Series TitleTheYear}", move |m| {
        truncate(
            &title_year(&title_the(title), year),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series CleanTitleTheYear}", move |m| {
        truncate(
            &clean_title_the_year(title, year),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series TitleTheWithoutYear}", move |m| {
        truncate(
            &title_without_year(&title_the(title)),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series CleanTitleTheWithoutYear}", move |m| {
        truncate(
            &clean_title_the(&title_without_year(title)),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series TitleFirstCharacter}", move |m| {
        truncate(
            &title_first_character(&title_the(title)),
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Series Year}", move |_| year.to_string());
}

/// Upstream `AddIdTokens`.
fn add_id_tokens<'h>(handlers: &mut TokenHandlers<'h>, series: &'h Series) {
    handlers.set("{ImdbId}", move |_| {
        series.imdb_id.clone().unwrap_or_default()
    });
    handlers.set("{TvdbId}", move |_| series.tvdb_id.to_string());
    handlers.set("{TvMazeId}", move |_| {
        if series.tv_maze_id > 0 {
            series.tv_maze_id.to_string()
        } else {
            String::new()
        }
    });
    handlers.set("{TmdbId}", move |_| {
        if series.tmdb_id > 0 {
            series.tmdb_id.to_string()
        } else {
            String::new()
        }
    });
}

/// Upstream `AddSeasonNumberToken`.
fn add_season_number_token(handlers: &mut TokenHandlers<'_>, season_number: i32) {
    handlers.set("{Season}", move |m| {
        format_number(season_number, m.custom_format.as_deref())
    });
}

/// Upstream `AddSeasonTitleToken`.
fn add_season_title_tokens<'h>(handlers: &mut TokenHandlers<'h>, title: &'h str) {
    handlers.set("{Season Title}", move |m| {
        if title.trim().is_empty() {
            String::new()
        } else {
            truncate(title, m.custom_format.as_deref())
        }
    });
    handlers.set("{Season CleanTitle}", move |m| {
        if title.trim().is_empty() {
            String::new()
        } else {
            truncate(&clean_title(title), m.custom_format.as_deref())
        }
    });
}

/// Upstream `AddSeasonEpisodeNumberingTokens`: replaces each season/episode
/// pattern with a `{Season Episode<n>}` token rendering the multi-episode
/// style, and registers `{Season}` / `{Episode}`.
fn add_season_episode_numbering_tokens<'h>(
    pattern: &str,
    handlers: &mut TokenHandlers<'h>,
    episodes: &'h [&'h Episode],
    config: &NamingConfig,
) -> String {
    let mut formats = season_episode_formats(pattern);
    let mut seen = std::collections::HashSet::new();
    formats.retain(|f| seen.insert(f.season_episode_pattern.clone()));

    let mut pattern = pattern.to_string();

    for (index, format) in formats.iter().enumerate() {
        let base = &format.season_episode_pattern;
        let rendered = match config.multi_episode_style {
            MultiEpisodeStyle::Duplicate => {
                format_number_tokens(base, &format!("{}{}", format.separator, base), episodes)
            }
            MultiEpisodeStyle::Repeat => format_number_tokens(
                base,
                &format!("{}{}", format.episode_separator, format.episode_pattern),
                episodes,
            ),
            MultiEpisodeStyle::Scene => format_number_tokens(
                base,
                &format!("-{}{}", format.episode_separator, format.episode_pattern),
                episodes,
            ),
            MultiEpisodeStyle::Range => {
                format_range_number_tokens(base, &format!("-{}", format.episode_pattern), episodes)
            }
            MultiEpisodeStyle::PrefixedRange => format_range_number_tokens(
                base,
                &format!("-{}{}", format.episode_separator, format.episode_pattern),
                episodes,
            ),
            MultiEpisodeStyle::Extend => {
                format_number_tokens(base, &format!("-{}", format.episode_pattern), episodes)
            }
        };

        let token = format!("{{Season Episode{}}}", index + 1);
        pattern = pattern.replace(base.as_str(), &token);
        handlers.set(&token, move |_| rendered.clone());
    }

    let first = episodes.first().copied();
    let last = episodes.last().copied();
    add_season_number_token(handlers, first.map_or(0, |e| e.season_number));

    let multiple = episodes.len() > 1;
    handlers.set("{Episode}", move |m| {
        let cf = m.custom_format.as_deref();
        let first = first.map_or(0, |e| e.episode_number);
        if multiple {
            let last = last.map_or(0, |e| e.episode_number);
            format!("{}-{}", format_number(first, cf), format_number(last, cf))
        } else {
            format_number(first, cf)
        }
    });

    pattern
}

/// Upstream `AddAbsoluteNumberingTokens`.
fn add_absolute_numbering_tokens(
    pattern: &str,
    handlers: &mut TokenHandlers<'_>,
    series: &Series,
    episodes: &[&Episode],
    config: &NamingConfig,
) -> String {
    let mut formats = absolute_episode_formats(pattern);
    let mut seen = std::collections::HashSet::new();
    formats.retain(|f| seen.insert(f.absolute_episode_pattern.clone()));

    let mut pattern = pattern.to_string();
    let mut index = 1;

    for format in &formats {
        let base = &format.absolute_episode_pattern;

        if series.series_type != SeriesType::Anime
            || episodes.iter().any(|e| e.absolute_episode_number.is_none())
        {
            pattern = pattern.replace(base.as_str(), "");
            continue;
        }

        let rendered = match config.multi_episode_style {
            MultiEpisodeStyle::Duplicate => format_absolute_number_tokens(
                base,
                &format!("{}{}", format.separator, base),
                episodes,
            ),
            MultiEpisodeStyle::Repeat => {
                let trimmed = format.separator.trim();
                let separator = if trimmed.is_empty() { " " } else { trimmed };
                format_absolute_number_tokens(base, &format!("{separator}{base}"), episodes)
            }
            MultiEpisodeStyle::Range | MultiEpisodeStyle::PrefixedRange => {
                let range = first_and_last(episodes);
                format_absolute_number_tokens(base, &format!("-{base}"), &range)
            }
            MultiEpisodeStyle::Scene | MultiEpisodeStyle::Extend => {
                format_absolute_number_tokens(base, &format!("-{base}"), episodes)
            }
        };

        let token = format!("{{Absolute Pattern{index}}}");
        index += 1;
        pattern = pattern.replace(base.as_str(), &token);
        handlers.set(&token, move |_| rendered.clone());
    }

    pattern
}

fn first_and_last<'e>(episodes: &[&'e Episode]) -> Vec<&'e Episode> {
    let mut eps: Vec<&Episode> = episodes.first().copied().into_iter().collect();
    if episodes.len() > 1 {
        eps.extend(episodes.last().copied());
    }
    eps
}

/// Upstream `ReplaceNumberToken`: `{episode:00}` → value formatted `00`.
fn replace_number_token(token: &str, value: i32) -> String {
    let inner = token.trim_matches(['{', '}']);
    match inner.split(':').nth(1) {
        Some(format) => format_number(value, Some(format)),
        None => format_number(value, Some("0")),
    }
}

/// Upstream `ReplaceSeasonTokens`.
fn replace_season_tokens(pattern: &str, season_number: i32) -> String {
    SEASON_REGEX
        .replace_all(pattern, |caps: &regex::Captures<'_>| {
            replace_number_token(&caps["season"], season_number)
        })
        .into_owned()
}

/// Upstream `FormatNumberTokens`.
fn format_number_tokens(base: &str, format: &str, episodes: &[&Episode]) -> String {
    let mut pattern = String::new();
    for (i, episode) in episodes.iter().enumerate() {
        let to_replace = if i == 0 { base } else { format };
        pattern.push_str(
            &EPISODE_REGEX.replace_all(to_replace, |caps: &regex::Captures<'_>| {
                replace_number_token(&caps["episode"], episode.episode_number)
            }),
        );
    }
    replace_season_tokens(&pattern, episodes.first().map_or(0, |e| e.season_number))
}

/// Upstream `FormatAbsoluteNumberTokens`.
fn format_absolute_number_tokens(base: &str, format: &str, episodes: &[&Episode]) -> String {
    let mut pattern = String::new();
    for (i, episode) in episodes.iter().enumerate() {
        let to_replace = if i == 0 { base } else { format };
        let absolute = episode.absolute_episode_number.unwrap_or(0);
        pattern.push_str(
            &ABSOLUTE_EPISODE_REGEX.replace_all(to_replace, |caps: &regex::Captures<'_>| {
                replace_number_token(&caps["absolute"], absolute)
            }),
        );
    }
    replace_season_tokens(&pattern, episodes.first().map_or(0, |e| e.season_number))
}

/// Upstream `FormatRangeNumberTokens`.
fn format_range_number_tokens(base: &str, format: &str, episodes: &[&Episode]) -> String {
    format_number_tokens(base, format, &first_and_last(episodes))
}

/// Upstream `AddEpisodeTokens`.
fn add_episode_tokens<'h>(handlers: &mut TokenHandlers<'h>, first: &'h Episode) {
    handlers.set("{Air Date}", move |_| match first.air_date.as_deref() {
        Some(date) if !date.trim().is_empty() => date.replace('-', " "),
        _ => "Unknown".to_string(),
    });
}

/// Upstream `AddEpisodeTitlePlaceholderTokens`: keeps episode-title tokens
/// in the first pass so their length can be fitted afterwards.
fn add_episode_title_placeholder_tokens(handlers: &mut TokenHandlers<'_>) {
    handlers.set_opt("{Episode Title}", |_| None);
    handlers.set_opt("{Episode CleanTitle}", |_| None);
}

/// Upstream `AddEpisodeTitleTokens`.
fn add_episode_title_tokens<'h>(
    handlers: &mut TokenHandlers<'h>,
    episodes: &'h [&'h Episode],
    max_length: i64,
) {
    handlers.set("{Episode Title}", move |m| {
        episode_title(
            &episode_titles(episodes),
            "+",
            max_length,
            m.custom_format.as_deref(),
        )
    });
    handlers.set("{Episode CleanTitle}", move |m| {
        let titles: Vec<String> = episode_titles(episodes)
            .iter()
            .map(|t| clean_title(t))
            .collect();
        episode_title(&titles, "and", max_length, m.custom_format.as_deref())
    });
}

/// Upstream `AddEpisodeFileTokens`.
fn add_episode_file_tokens<'h>(
    handlers: &mut TokenHandlers<'h>,
    episode_file: &'h EpisodeFile,
    use_current_filename_as_fallback: bool,
) {
    handlers.set("{Original Title}", move |_| {
        original_title(episode_file, use_current_filename_as_fallback)
    });
    handlers.set("{Original Filename}", move |_| {
        original_file_name(episode_file, use_current_filename_as_fallback)
    });
    handlers.set("{Release Group}", move |m| {
        match episode_file
            .release_group
            .as_deref()
            .filter(|g| !g.trim().is_empty())
        {
            Some(group) => truncate(group, m.custom_format.as_deref()),
            None => m.default_value("Sonarr"),
        }
    });
    handlers.set("{Release Hash}", move |_| {
        episode_file.release_hash.clone().unwrap_or_default()
    });
}

/// Upstream `AddMediaInfoTokens`.
fn add_media_info_tokens<'h>(
    handlers: &mut TokenHandlers<'h>,
    episode_file: &EpisodeFile,
    media_info: &'h MediaInfo,
) {
    let scene_name = episode_file.scene_or_file_name();
    let primary_audio = media_info.primary_audio_stream();

    let video_codec = format_video_codec(Some(media_info), Some(&scene_name));
    let audio_codec = format_audio_codec(primary_audio, &scene_name);
    let audio_channels = format_audio_channels(primary_audio);
    let audio_languages: Vec<Option<String>> = media_info
        .audio_streams
        .iter()
        .map(|s| s.language.clone())
        .collect();
    let subtitles: Vec<Option<String>> = media_info
        .subtitle_streams
        .iter()
        .map(|s| s.language.clone())
        .collect();

    let video_bit_depth = if media_info.video_bit_depth > 0 {
        media_info.video_bit_depth.to_string()
    } else {
        "8".to_string()
    };
    let audio_channels_formatted = if audio_channels > 0.0 {
        format!("{audio_channels:.1}")
    } else {
        String::new()
    };

    let vc = video_codec.clone();
    handlers.set("{MediaInfo Video}", move |_| vc.clone());
    let vc = video_codec.clone();
    handlers.set("{MediaInfo VideoCodec}", move |_| vc.clone());
    handlers.set("{MediaInfo VideoBitDepth}", move |_| {
        video_bit_depth.clone()
    });

    let ac = audio_codec.clone();
    handlers.set("{MediaInfo Audio}", move |_| ac.clone());
    let ac = audio_codec.clone();
    handlers.set("{MediaInfo AudioCodec}", move |_| ac.clone());
    handlers.set("{MediaInfo AudioChannels}", move |_| {
        audio_channels_formatted.clone()
    });

    let al = audio_languages.clone();
    handlers.set("{MediaInfo AudioLanguages}", move |m| {
        languages_token(&al, m.custom_format.as_deref(), true, true)
    });
    let al = audio_languages.clone();
    handlers.set("{MediaInfo AudioLanguagesAll}", move |m| {
        languages_token(&al, m.custom_format.as_deref(), false, true)
    });

    let st = subtitles.clone();
    handlers.set("{MediaInfo SubtitleLanguages}", move |m| {
        languages_token(&st, m.custom_format.as_deref(), false, true)
    });
    let st = subtitles.clone();
    handlers.set("{MediaInfo SubtitleLanguagesAll}", move |m| {
        languages_token(&st, m.custom_format.as_deref(), false, true)
    });

    let (vc, ac) = (video_codec.clone(), audio_codec.clone());
    handlers.set("{MediaInfo Simple}", move |_| format!("{vc} {ac}"));

    handlers.set("{MediaInfo Full}", move |m| {
        let cf = m.custom_format.as_deref();
        format!(
            "{} {}{} {}",
            video_codec,
            audio_codec,
            languages_token(&audio_languages, cf, true, true),
            languages_token(&subtitles, cf, false, true)
        )
    });

    handlers.set("{MediaInfo VideoDynamicRange}", move |_| {
        format_video_dynamic_range(media_info)
    });
    handlers.set("{MediaInfo VideoDynamicRangeType}", move |_| {
        format_video_dynamic_range_type(media_info)
    });
}

/// Upstream `AddCustomFormats`.
fn add_custom_format_tokens<'h>(
    handlers: &mut TokenHandlers<'h>,
    custom_formats: &'h [CustomFormat],
) {
    handlers.set("{Custom Formats}", move |m| {
        custom_formats_token(custom_formats, m.custom_format.as_deref())
    });
    handlers.set("{Custom Format}", move |m| {
        let Some(name) = m.custom_format.as_deref().filter(|n| !n.trim().is_empty()) else {
            return String::new();
        };
        custom_formats
            .iter()
            .find(|c| c.include_custom_format_when_renaming && c.name == name)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    });
}

/// Upstream `GetCustomFormatsToken`.
fn custom_formats_token(custom_formats: &[CustomFormat], filter: Option<&str>) -> String {
    let included = custom_formats
        .iter()
        .filter(|c| c.include_custom_format_when_renaming);

    let names: Vec<&str> = match filter.filter(|f| !f.trim().is_empty()) {
        Some(filter) => {
            if let Some(excluded) = filter.strip_prefix('-') {
                let excluded: Vec<&str> = excluded.split(',').collect();
                included
                    .filter(|c| !excluded.contains(&c.name.as_str()))
                    .map(|c| c.name.as_str())
                    .collect()
            } else {
                let wanted: Vec<&str> = filter.split(',').collect();
                included
                    .filter(|c| wanted.contains(&c.name.as_str()))
                    .map(|c| c.name.as_str())
                    .collect()
            }
        }
        None => included.map(|c| c.name.as_str()).collect(),
    };

    names.join(" ")
}

fn distinct(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Upstream `GetLanguagesToken`.
fn languages_token(
    languages: &[Option<String>],
    filter: Option<&str>,
    skip_english_only: bool,
    quoted: bool,
) -> String {
    let tokens: Vec<String> = languages
        .iter()
        .flatten()
        .filter(|l| !l.trim().is_empty() && l.as_str() != "und")
        .map(|l| {
            let trimmed = l.trim();
            two_letter_code(trimmed).unwrap_or_else(|| trimmed.to_string())
        })
        .collect();
    let tokens = distinct(tokens);

    let filter = filter.filter(|f| !f.trim().is_empty());
    let mut filtered = match filter {
        Some(f) if f.starts_with('-') => {
            let excluded: Vec<&str> = f.split('-').collect();
            distinct(
                tokens
                    .iter()
                    .filter(|t| !excluded.contains(&t.as_str()))
                    .cloned()
                    .collect(),
            )
        }
        Some(f) => distinct(
            f.split('+')
                .filter(|wanted| tokens.iter().any(|t| t == wanted))
                .map(str::to_string)
                .collect(),
        ),
        None => tokens.clone(),
    };

    if filter.is_some_and(|f| f.ends_with('+')) && filtered.len() != tokens.len() {
        filtered.push("--".to_string());
    }

    if skip_english_only && filtered.len() == 1 && filtered[0] == "EN" {
        return String::new();
    }

    let response = filtered.join("+");
    if quoted && !response.trim().is_empty() {
        format!("[{response}]")
    } else {
        response
    }
}

/// Upstream `GetEpisodeTitles`.
fn episode_titles(episodes: &[&Episode]) -> Vec<String> {
    let trimmed = |e: &&Episode| {
        e.title
            .trim_end_matches(EPISODE_TITLE_TRIM_CHARACTERS)
            .to_string()
    };

    if episodes.len() == 1 {
        return episodes.iter().map(trimmed).collect();
    }

    let titles = distinct(
        episodes
            .iter()
            .map(trimmed)
            .map(|t| cleanup_episode_title(&t))
            .collect(),
    );

    if titles.iter().all(|t| t.trim().is_empty()) {
        return distinct(episodes.iter().map(trimmed).collect());
    }

    titles
}

/// Upstream `CleanupEpisodeTitle`: removes `(1)`, `Part 1`, ... suffixes of
/// multi-part episodes.
fn cleanup_episode_title(title: &str) -> String {
    MULTI_PART_CLEANUP_REGEX
        .replace(title, "")
        .trim()
        .to_string()
}

/// Upstream `GetEpisodeTitle`: joins the titles, shortening with an
/// `{ellipsis}` to fit `max_length` bytes (or the `{Episode Title:N}`
/// length).
fn episode_title(
    titles: &[String],
    separator: &str,
    max_length: i64,
    formatter: Option<&str>,
) -> String {
    let mut max_length = max_length;
    let max_formatter_length = max_length_from_formatter(formatter);
    if max_formatter_length > 0 {
        max_length = max_length.min(max_formatter_length);
    }

    let separator = format!(" {} ", separator.trim());
    let joined = titles.join(&separator);
    if byte_count(&joined) <= max_length {
        return joined;
    }

    let Some(first) = titles.first() else {
        return String::new();
    };
    let first_length = byte_count(first);

    if titles.len() >= 2 {
        if let Some(last) = titles.last() {
            if first_length + byte_count(last) + 3 <= max_length {
                return format!("{}{{ellipsis}}{}", first.trim_end_matches([' ', '.']), last);
            }
        }
    }

    if titles.len() > 1 && first_length + 3 <= max_length {
        return format!("{}{{ellipsis}}", first.trim_end_matches([' ', '.']));
    }

    if titles.len() == 1 && first_length <= max_length {
        return first.clone();
    }

    format!(
        "{}{{ellipsis}}",
        truncate_bytes(first, max_length - 3).trim_end_matches([' ', '.'])
    )
}

/// Upstream `GetOriginalTitle`.
fn original_title(episode_file: &EpisodeFile, use_current_filename_as_fallback: bool) -> String {
    match episode_file
        .scene_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(scene_name) => clean_file_name(scene_name),
        None => clean_file_name(&original_file_name(
            episode_file,
            use_current_filename_as_fallback,
        )),
    }
}

/// Upstream `GetOriginalFileName`.
fn original_file_name(
    episode_file: &EpisodeFile,
    use_current_filename_as_fallback: bool,
) -> String {
    if !use_current_filename_as_fallback {
        return String::new();
    }

    if episode_file.relative_path.trim().is_empty() {
        return file_name_without_extension(episode_file.path.as_deref().unwrap_or(""));
    }

    file_name_without_extension(&episode_file.relative_path)
}

/// .NET `Path.GetFileNameWithoutExtension` (Unix separators).
fn file_name_without_extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) => name[..dot].to_string(),
        None => name.to_string(),
    }
}

/// Upstream `GetLengthWithoutEpisodeTitle`.
fn length_without_episode_title(pattern: &str, config: &NamingConfig) -> i64 {
    let mut handlers = TokenHandlers::new();
    handlers.set("{Episode Title}", |_| String::new());
    handlers.set("{Episode CleanTitle}", |_| String::new());
    handlers.set("{ellipsis}", |_| "...".to_string());

    byte_count(&replace_tokens(pattern, &handlers, config, false))
}
