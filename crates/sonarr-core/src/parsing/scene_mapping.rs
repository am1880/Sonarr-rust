//! Scene-mapping lookups, ported from the query side of upstream
//! `DataAugmentation/Scene/SceneMappingService.cs` as pure functions over a
//! slice of [`SceneMapping`]s (upstream reads them from an in-memory cache
//! of the `SceneMappings` table, keyed by `ParseTerm` and by TVDB id).
//!
//! Fetching mappings from providers and storing them is not here.

use std::collections::BTreeMap;

use async_trait::async_trait;
use fancy_regex::Regex;
use sonarr_parser::title::{clean_series_title, simplify_title};
use thiserror::Error;
use tracing::{debug, warn};

use super::ports::{PortResult, SceneMappingSource};
use crate::models::SceneMapping;

/// Upstream `InvalidSceneMappingException`: a title maps to more than one
/// series.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "Scene Mappings contains a conflict for tvdbids {}. Please notify Sonarr developers. ({release_title})",
    tvdb_ids.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
)]
pub struct InvalidSceneMapping {
    pub tvdb_ids: Vec<i32>,
    pub release_title: String,
}

/// Upstream `LevenshteinDistance(text, other, costInsert, costDelete,
/// costSubstitute)` (`NzbDrone.Common/Extensions/LevenstheinExtensions.cs`),
/// ported as written.
pub fn levenshtein_distance(
    text: &str,
    other: &str,
    cost_insert: usize,
    cost_delete: usize,
    cost_substitute: usize,
) -> usize {
    if text == other {
        return 0;
    }
    let text: Vec<char> = text.chars().collect();
    let other: Vec<char> = other.chars().collect();
    if text.is_empty() {
        return other.len() * cost_insert;
    }
    if other.is_empty() {
        return text.len() * cost_delete;
    }

    let mut matrix: Vec<usize> = (0..=other.len()).map(|i| i * cost_insert).collect();

    for &t in &text {
        let mut top_left = matrix[0];
        matrix[0] += cost_delete;

        for (j, &o) in other.iter().enumerate() {
            let top = matrix[j];
            let left = matrix[j + 1];

            let sum_ins = top + cost_insert;
            let sum_del = left + cost_delete;
            let sum_sub = top_left + if t == o { 0 } else { cost_substitute };

            top_left = matrix[j + 1];
            matrix[j + 1] = sum_ins.min(sum_del).min(sum_sub);
        }
    }

    matrix[other.len()]
}

fn is_blank(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim().is_empty())
}

/// Upstream `FilterSceneMappings(candidates, releaseTitle)`: mappings with
/// a `FilterRegex` apply only to release titles they match; when any match
/// they win over the unfiltered ones.
fn filter_by_release_title<'a>(
    candidates: Vec<&'a SceneMapping>,
    release_title: &str,
) -> Vec<&'a SceneMapping> {
    let (filtered, normal): (Vec<&SceneMapping>, Vec<&SceneMapping>) = candidates
        .into_iter()
        .partition(|m| !is_blank(m.filter_regex.as_deref()));

    if release_title.trim().is_empty() {
        return normal;
    }

    let simple_title = simplify_title(release_title);
    let filtered: Vec<&SceneMapping> = filtered
        .into_iter()
        .filter(|m| {
            let pattern = m.filter_regex.as_deref().unwrap_or_default();
            match Regex::new(pattern).map(|re| re.is_match(&simple_title)) {
                Ok(Ok(matched)) => matched,
                Ok(Err(e)) => {
                    warn!("Scene mapping filter '{}' failed to match: {}", pattern, e);
                    false
                }
                Err(e) => {
                    warn!("Invalid scene mapping filter '{}': {}", pattern, e);
                    false
                }
            }
        })
        .collect();

    if filtered.is_empty() {
        normal
    } else {
        filtered
    }
}

/// Upstream `FilterSceneMappings(candidates, sceneSeasonNumber)`: mappings
/// restricted to a season (both season numbers set) apply from their scene
/// season onwards; the latest applicable one per title wins. Without a
/// season (`-1`) only unrestricted mappings apply.
fn filter_by_season(
    candidates: Vec<&SceneMapping>,
    scene_season_number: i32,
) -> Vec<&SceneMapping> {
    let (filtered, normal): (Vec<&SceneMapping>, Vec<&SceneMapping>) =
        candidates.into_iter().partition(|m| {
            m.scene_season_number.unwrap_or(-1) != -1 && m.season_number.unwrap_or(-1) != -1
        });

    if scene_season_number == -1 {
        return normal;
    }

    if filtered.is_empty() {
        return normal;
    }

    // GroupBy(Title) keeps the order of first appearance.
    let mut groups: Vec<(&str, Vec<&SceneMapping>)> = Vec::new();
    for mapping in filtered.into_iter().filter(|m| {
        m.scene_season_number
            .is_some_and(|s| s <= scene_season_number)
    }) {
        match groups.iter_mut().find(|(title, _)| *title == mapping.title) {
            Some((_, group)) => group.push(mapping),
            None => groups.push((&mapping.title, vec![mapping])),
        }
    }

    groups
        .into_iter()
        .filter_map(|(_, mut group)| {
            // Stable sort: OrderByDescending(SceneSeasonNumber).ThenByDescending(SeasonNumber).
            group.sort_by(|a, b| {
                b.scene_season_number
                    .cmp(&a.scene_season_number)
                    .then(b.season_number.cmp(&a.season_number))
            });
            group.first().copied()
        })
        .collect()
}

/// Upstream `FindMappings(seriesTitle, releaseTitle)`: mappings whose parse
/// term is the clean series title, narrowed by filter regex and, when still
/// ambiguous, to the exact or closest title.
pub fn find_mappings<'a>(
    mappings: &'a [SceneMapping],
    series_title: &str,
    release_title: &str,
) -> Vec<&'a SceneMapping> {
    let parse_term = clean_series_title(series_title);
    let candidates: Vec<&SceneMapping> = mappings
        .iter()
        .filter(|m| m.parse_term == parse_term)
        .collect();

    if candidates.is_empty() {
        return candidates;
    }

    let candidates = filter_by_release_title(candidates, release_title);

    if candidates.len() <= 1 {
        return candidates;
    }

    let mut exact: Vec<&SceneMapping> = candidates
        .iter()
        .copied()
        .filter(|m| m.title == series_title)
        .collect();
    exact.sort_by_key(|m| std::cmp::Reverse(m.season_number));

    if !exact.is_empty() {
        return exact;
    }

    let mut ranked: Vec<(usize, &SceneMapping)> = candidates
        .iter()
        .map(|m| (levenshtein_distance(series_title, &m.title, 10, 1, 10), *m))
        .collect();
    ranked.sort_by(|(da, a), (db, b)| da.cmp(db).then(b.season_number.cmp(&a.season_number)));

    match ranked.first() {
        Some((_, closest)) => {
            let closest_title = closest.title.clone();
            candidates
                .into_iter()
                .filter(|m| m.title == closest_title)
                .collect()
        }
        None => Vec::new(),
    }
}

/// Upstream `FindSceneMapping(seriesTitle, releaseTitle, sceneSeasonNumber)`
/// (`-1` for no season).
pub fn find_scene_mapping<'a>(
    mappings: &'a [SceneMapping],
    series_title: &str,
    release_title: &str,
    scene_season_number: i32,
) -> Result<Option<&'a SceneMapping>, InvalidSceneMapping> {
    if series_title.trim().is_empty() {
        return Ok(None);
    }

    let candidates = find_mappings(mappings, series_title, release_title);
    let candidates = filter_by_season(candidates, scene_season_number);

    let mut distinct: Vec<&SceneMapping> = Vec::new();
    for mapping in &candidates {
        if !distinct.iter().any(|d| d.tvdb_id == mapping.tvdb_id) {
            distinct.push(mapping);
        }
    }

    match distinct.as_slice() {
        [] => Ok(None),
        [single] => {
            debug!(
                "Found scene mapping for: {}. TVDB ID for mapping: {}",
                series_title, single.tvdb_id
            );
            Ok(Some(single))
        }
        _ => Err(InvalidSceneMapping {
            tvdb_ids: candidates.iter().map(|m| m.tvdb_id).collect(),
            release_title: release_title.to_string(),
        }),
    }
}

/// Upstream `FindSceneMappings(seriesTitle, releaseTitle, tvdbId,
/// sceneSeasonNumbers)`: the mapping for the series applying to each scene
/// season.
pub fn find_scene_mappings<'a>(
    mappings: &'a [SceneMapping],
    series_title: &str,
    release_title: &str,
    tvdb_id: i32,
    scene_season_numbers: &[i32],
) -> BTreeMap<i32, &'a SceneMapping> {
    let mut result = BTreeMap::new();

    if series_title.trim().is_empty() {
        return result;
    }

    let candidates: Vec<&SceneMapping> = find_mappings(mappings, series_title, release_title)
        .into_iter()
        .filter(|m| m.tvdb_id == tvdb_id)
        .collect();

    if candidates.is_empty() {
        return result;
    }

    for &season in scene_season_numbers {
        if let Some(mapping) = filter_by_season(candidates.clone(), season).first() {
            result.insert(season, *mapping);
        }
    }

    result
}

/// Upstream `FindTvdbId(seriesTitle, releaseTitle, sceneSeasonNumber)`.
pub fn find_tvdb_id(
    mappings: &[SceneMapping],
    series_title: &str,
    release_title: &str,
    scene_season_number: i32,
) -> Result<Option<i32>, InvalidSceneMapping> {
    Ok(
        find_scene_mapping(mappings, series_title, release_title, scene_season_number)?
            .map(|m| m.tvdb_id),
    )
}

/// Upstream `GetSceneSeasonNumber(seriesTitle, releaseTitle)`.
pub fn get_scene_season_number(
    mappings: &[SceneMapping],
    series_title: &str,
    release_title: &str,
) -> Result<Option<i32>, InvalidSceneMapping> {
    Ok(
        find_scene_mapping(mappings, series_title, release_title, -1)?
            .and_then(|m| m.scene_season_number),
    )
}

/// Upstream `FindByTvdbId`.
pub fn find_by_tvdb_id(mappings: &[SceneMapping], tvdb_id: i32) -> Vec<&SceneMapping> {
    mappings.iter().filter(|m| m.tvdb_id == tvdb_id).collect()
}

/// Upstream `GetSceneNames(tvdbId, seasonNumbers, sceneSeasonNumbers)`: the
/// search terms of the series' mappings that apply to any of the seasons
/// (or to every season), distinct ignoring case.
pub fn get_scene_names(
    mappings: &[SceneMapping],
    tvdb_id: i32,
    season_numbers: &[i32],
    scene_season_numbers: &[i32],
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();

    for mapping in find_by_tvdb_id(mappings, tvdb_id) {
        let season = mapping.season_number.unwrap_or(-1);
        let scene_season = mapping.scene_season_number.unwrap_or(-1);
        let applies = season_numbers.contains(&season)
            || scene_season_numbers.contains(&scene_season)
            || (season == -1
                && scene_season == -1
                && mapping.scene_origin.as_deref() != Some("tvdb"));

        if !applies {
            continue;
        }

        if let Some(term) = mapping.search_term.as_deref() {
            let lowered = term.to_lowercase();
            if !names.iter().any(|n| n.to_lowercase() == lowered) {
                names.push(term.to_string());
            }
        }
    }

    names
}

/// A loaded set of scene mappings answering lookups with upstream's rules
/// (upstream `SceneMappingService`'s cache).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InMemorySceneMappings {
    mappings: Vec<SceneMapping>,
}

impl InMemorySceneMappings {
    pub fn new(mappings: Vec<SceneMapping>) -> Self {
        Self { mappings }
    }

    /// The loaded mappings.
    pub fn mappings(&self) -> &[SceneMapping] {
        &self.mappings
    }

    /// Upstream `FindByTvdbId`.
    pub fn find_by_tvdb_id(&self, tvdb_id: i32) -> Vec<&SceneMapping> {
        find_by_tvdb_id(&self.mappings, tvdb_id)
    }

    /// Upstream `GetSceneNames`.
    pub fn get_scene_names(
        &self,
        tvdb_id: i32,
        season_numbers: &[i32],
        scene_season_numbers: &[i32],
    ) -> Vec<String> {
        get_scene_names(
            &self.mappings,
            tvdb_id,
            season_numbers,
            scene_season_numbers,
        )
    }
}

#[async_trait]
impl SceneMappingSource for InMemorySceneMappings {
    async fn find_scene_mapping(
        &self,
        series_title: &str,
        release_title: &str,
        scene_season_number: i32,
    ) -> PortResult<Option<SceneMapping>> {
        Ok(find_scene_mapping(
            &self.mappings,
            series_title,
            release_title,
            scene_season_number,
        )?
        .cloned())
    }

    async fn find_scene_mappings(
        &self,
        series_title: &str,
        release_title: &str,
        tvdb_id: i32,
        scene_season_numbers: &[i32],
    ) -> PortResult<BTreeMap<i32, SceneMapping>> {
        Ok(find_scene_mappings(
            &self.mappings,
            series_title,
            release_title,
            tvdb_id,
            scene_season_numbers,
        )
        .into_iter()
        .map(|(season, mapping)| (season, mapping.clone()))
        .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_matches_upstream_examples() {
        assert_eq!(levenshtein_distance("", "", 1, 1, 1), 0);
        assert_eq!(levenshtein_distance("abc", "", 1, 1, 1), 3);
        assert_eq!(levenshtein_distance("", "abc", 1, 1, 1), 3);
        assert_eq!(levenshtein_distance("kitten", "sitting", 1, 1, 1), 3);
    }
}
