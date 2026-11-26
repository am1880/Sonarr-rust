//! Series title helpers: upstream `Tv/SeriesTitleNormalizer.cs`.

use sonarr_parser::title::{clean_series_title, normalize_title};

/// Titles whose sort title cannot be derived by the normaliser
/// (upstream `PreComputedTitles`), keyed by TVDB id.
const PRE_COMPUTED_TITLES: &[(i32, &str)] = &[(281588, "a to z")];

/// Upstream `SeriesTitleNormalizer.Normalize`: the series `SortTitle`.
pub fn normalize_sort_title(title: &str, tvdb_id: i32) -> String {
    if let Some((_, title)) = PRE_COMPUTED_TITLES.iter().find(|(id, _)| *id == tvdb_id) {
        return (*title).to_string();
    }

    normalize_title(title).to_lowercase()
}

/// Upstream `Parser.CleanSeriesTitle` (the series `CleanTitle`).
pub fn clean_title(title: &str) -> String {
    clean_series_title(title)
}

/// Upstream `SkyHookProxy.MapSeries`' clean original title: the cleaned
/// title, or `None` when the original title is missing or cleans to
/// nothing.
pub fn clean_original_title(original_title: Option<&str>) -> Option<String> {
    let original = original_title.filter(|t| !t.trim().is_empty())?;
    let clean = clean_series_title(original);

    if clean.trim().is_empty() {
        None
    } else {
        Some(clean)
    }
}
