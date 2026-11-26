//! Release-side augmentation, ported from upstream
//! `Download/Aggregation/RemoteEpisodeAggregationService.cs` and
//! `Aggregators/*` (upstream has one aggregator, `AggregateLanguages`).
//!
//! [`aggregate_languages`] is pure; [`RemoteEpisodeAggregator`] resolves
//! the indexer's multi-language setting through a port and applies it.

use std::sync::Arc;

use sonarr_parser::language::parse_languages;
use sonarr_parser::title::{has_multiple_languages, normalize_episode_title};
use thiserror::Error;
use tracing::{debug, warn};

use super::ports::{IndexerSettingsLookup, PortResult};
use crate::models::{Language, ReleaseInfo, RemoteEpisode};

/// Upstream would throw (`string.Remove` out of range) while removing an
/// episode title from the release tokens.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("Unable to remove episode title '{episode_title}' from release tokens '{release_tokens}'")]
pub struct LanguageAggregationError {
    pub episode_title: String,
    pub release_tokens: String,
}

/// Upstream `(Language)id`: `FindById`, `Unknown` for unknown ids.
fn language_from_id(id: i32) -> Language {
    Language::find_by_id(id).unwrap_or(Language::UNKNOWN)
}

/// `Except`: distinct items of `items` not in `remove`, in order.
fn except(items: &[Language], remove: &[Language]) -> Vec<Language> {
    let mut out: Vec<Language> = Vec::new();
    for language in items {
        if !remove.contains(language) && !out.contains(language) {
            out.push(*language);
        }
    }
    out
}

fn is_unknown_only(languages: &[Language]) -> bool {
    languages.is_empty() || (languages.len() == 1 && languages[0] == Language::UNKNOWN)
}

/// Char-based `string.IndexOf(value, IgnoreCase)`; `Some(0)` for an empty
/// needle, as .NET.
fn index_of_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let haystack: Vec<char> = haystack.chars().flat_map(char::to_lowercase).collect();
    let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle.as_slice())
}

/// Char-based `string.Remove(index, count)`; `None` when out of range.
fn remove_chars(text: &str, index: usize, count: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if index.checked_add(count)? > chars.len() {
        return None;
    }
    Some(
        chars[..index]
            .iter()
            .chain(chars[index + count..].iter())
            .collect(),
    )
}

/// Upstream `AggregateLanguages.Aggregate`: the languages of a release.
///
/// - Indexer-reported release languages win over parsed ones; otherwise
///   languages that only come from an episode title in the release name are
///   dropped.
/// - `indexer_multi_languages` (the indexer's `MultiLanguages` setting) is
///   applied to `MULTi` releases.
/// - Without any language the series' original language is used, and
///   `Original` resolves to it.
///
/// Pass the indexer setting only when the release has a title (upstream
/// does not look the indexer up otherwise); see
/// [`resolve_indexer_multi_languages`].
pub fn aggregate_languages(
    remote_episode: &RemoteEpisode,
    indexer_multi_languages: &[Language],
) -> Result<Vec<Language>, LanguageAggregationError> {
    let parsed = &remote_episode.parsed_episode_info;
    let release = &remote_episode.release;
    let mut languages = parsed.languages.clone();

    let Some(series) = &remote_episode.series else {
        debug!(
            "Unable to aggregate languages, using parsed values: {}",
            join(&languages)
        );
        return Ok(if release.languages.is_empty() {
            languages
        } else {
            release.languages.clone()
        });
    };

    if !release.languages.is_empty() {
        debug!(
            "Languages provided by indexer, using release values: {}",
            join(&release.languages)
        );
        // Use languages from release (given by indexer or user) if available.
        languages = release.languages.clone();
    } else {
        let mut release_tokens = parsed
            .release_tokens
            .clone()
            .unwrap_or_else(|| parsed.release_title.clone());
        let normalized_release_tokens = normalize_episode_title(&release_tokens);
        let mut languages_to_remove: Vec<Language> = Vec::new();

        // Exclude any languages that are part of the episode title, if the episode title is in
        // the release tokens (falls back to release title).
        for episode in &remote_episode.episodes {
            let episode_title_languages = parse_languages(&episode.title);

            if episode_title_languages.contains(&Language::UNKNOWN) {
                continue;
            }

            let normalized_episode_title = normalize_episode_title(&episode.title);
            if let Some(index) =
                index_of_ignore_case(&normalized_release_tokens, &normalized_episode_title)
            {
                // Upstream removes the normalised title's length at the index found in the
                // normalised tokens from the un-normalised tokens.
                release_tokens = remove_chars(
                    &release_tokens,
                    index,
                    normalized_episode_title.chars().count(),
                )
                .ok_or_else(|| LanguageAggregationError {
                    episode_title: episode.title.clone(),
                    release_tokens: release_tokens.clone(),
                })?;
                languages_to_remove.extend(episode_title_languages);
            }
        }

        // Remove any languages still in the title that would normally be removed.
        let languages_to_remove = except(&languages_to_remove, &parse_languages(&release_tokens));

        // Remove all languages that aren't part of the updated release tokens.
        languages = except(&languages, &languages_to_remove);
    }

    if !release.title.trim().is_empty()
        && !indexer_multi_languages.is_empty()
        && has_multiple_languages(&release.title)
    {
        // Use indexer setting for multi-languages.
        if is_unknown_only(&languages) {
            languages = indexer_multi_languages.to_vec();
        } else {
            let added = except(indexer_multi_languages, &languages);
            languages.extend(added);
        }
    }

    // Use series language as fallback if we couldn't parse a language.
    if is_unknown_only(&languages) {
        languages = vec![series.original_language];
        debug!(
            "Language couldn't be parsed from release, fallback to series original language: {}",
            series.original_language.name
        );
    }

    if let Some(index) = languages.iter().position(|l| *l == Language::ORIGINAL) {
        languages.remove(index);

        if languages.contains(&series.original_language) {
            languages.push(Language::UNKNOWN);
        } else {
            languages.push(series.original_language);
        }
    }

    debug!("Selected languages: {}", join(&languages));

    Ok(languages)
}

fn join(languages: &[Language]) -> String {
    languages
        .iter()
        .map(|l| l.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The indexer lookup of `AggregateLanguages`: the release's indexer by id
/// (when set), else by name, and its `MultiLanguages` setting as
/// languages. Empty when the indexer is unknown or has no setting.
pub async fn resolve_indexer_multi_languages(
    release: &ReleaseInfo,
    indexers: &dyn IndexerSettingsLookup,
) -> PortResult<Vec<Language>> {
    let mut indexer = None;

    if release.indexer_id.get() > 0 {
        indexer = indexers.find_indexer(release.indexer_id).await?;
    }

    if indexer.is_none() && !release.indexer.trim().is_empty() {
        indexer = indexers.find_indexer_by_name(&release.indexer).await?;
    }

    Ok(indexer
        .map(|settings| {
            settings
                .multi_languages
                .iter()
                .map(|id| language_from_id(*id))
                .collect()
        })
        .unwrap_or_default())
}

/// Upstream `RemoteEpisodeAggregationService` with its aggregators.
#[derive(Clone)]
pub struct RemoteEpisodeAggregator {
    indexers: Arc<dyn IndexerSettingsLookup>,
}

impl std::fmt::Debug for RemoteEpisodeAggregator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteEpisodeAggregator")
            .finish_non_exhaustive()
    }
}

impl RemoteEpisodeAggregator {
    pub fn new(indexers: Arc<dyn IndexerSettingsLookup>) -> Self {
        Self { indexers }
    }

    /// `AggregateLanguages.Aggregate`, including the indexer lookup.
    pub async fn aggregate_languages(&self, remote_episode: &mut RemoteEpisode) -> PortResult<()> {
        let multi_languages =
            if remote_episode.series.is_some() && !remote_episode.release.title.trim().is_empty() {
                resolve_indexer_multi_languages(&remote_episode.release, self.indexers.as_ref())
                    .await?
            } else {
                Vec::new()
            };

        remote_episode.languages = aggregate_languages(remote_episode, &multi_languages)?;
        Ok(())
    }

    /// Upstream `Augment`: runs every aggregator; a failing aggregator is
    /// logged and skipped, as upstream.
    pub async fn augment(&self, remote_episode: &mut RemoteEpisode) {
        if let Err(e) = self.aggregate_languages(remote_episode).await {
            warn!("{}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_helpers_match_dotnet() {
        assert_eq!(index_of_ignore_case("Abc Def", "def"), Some(4));
        assert_eq!(index_of_ignore_case("abc", ""), Some(0));
        assert_eq!(index_of_ignore_case("abc", "x"), None);
        assert_eq!(remove_chars("abcdef", 1, 2).as_deref(), Some("adef"));
        assert_eq!(remove_chars("abc", 2, 2), None);
    }
}
