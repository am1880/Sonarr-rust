//! Mapping between the indexer crate's wire-level types and the domain:
//! `sonarr_indexers::ReleaseInfo` → [`ReleaseInfo`] (languages by name,
//! indexer flags, upstream's `CleanupReleases`), and the decision engine's
//! [`SearchCriteria`] → `sonarr_indexers::SearchCriteria`.

use chrono::NaiveDate;
use serde_json::Value;
use sonarr_indexers as idx;

use crate::decision::{SearchCriteria, SearchKind};
use crate::ids::IndexerId;
use crate::models::{
    DownloadProtocol, Episode, IndexerFlags, Language, ReleaseInfo, SearchMode, Series, SeriesType,
};

fn protocol(p: idx::DownloadProtocol) -> DownloadProtocol {
    match p {
        idx::DownloadProtocol::Unknown => DownloadProtocol::Unknown,
        idx::DownloadProtocol::Usenet => DownloadProtocol::Usenet,
        idx::DownloadProtocol::Torrent => DownloadProtocol::Torrent,
    }
}

/// Upstream `IsoLanguages.FindByName(name)?.Language` for each name the
/// indexer reported; unknown names are dropped.
pub fn languages_by_name(names: &[String]) -> Vec<Language> {
    let mut out: Vec<Language> = Vec::new();
    for name in names {
        if let Some(iso) = sonarr_parser::language::iso::find_by_name(name.trim()) {
            if !out.contains(&iso.language) {
                out.push(iso.language);
            }
        }
    }
    out
}

/// An indexer release as a domain release.
pub fn release_from_indexer(r: idx::ReleaseInfo) -> ReleaseInfo {
    ReleaseInfo {
        languages: languages_by_name(&r.languages),
        guid: r.guid,
        title: r.title,
        size: r.size,
        download_url: r.download_url,
        info_url: r.info_url,
        comment_url: r.comment_url,
        indexer_id: IndexerId::new(r.indexer_id),
        indexer: r.indexer,
        indexer_priority: r.indexer_priority,
        season_search_maximum_single_episode_age: r.season_search_maximum_single_episode_age,
        download_protocol: protocol(r.download_protocol),
        tvdb_id: r.tvdb_id,
        tv_rage_id: r.tv_rage_id,
        imdb_id: r.imdb_id,
        publish_date: r.publish_date,
        origin: r.origin,
        source: r.source,
        container: r.container,
        codec: r.codec,
        resolution: r.resolution,
        indexer_flags: IndexerFlags(r.indexer_flags.bits()),
        magnet_url: r.magnet_url,
        info_hash: r.info_hash,
        seeders: r.seeders,
        peers: r.peers,
    }
}

/// The indexer's `multiLanguages` setting (language ids) from its stored
/// settings document.
pub fn multi_languages(settings: &Value) -> Vec<Language> {
    settings
        .get("multiLanguages")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_i64)
                .filter_map(|v| i32::try_from(v).ok())
                .filter_map(Language::find_by_id)
                .collect()
        })
        .unwrap_or_default()
}

/// Upstream `IndexerBase.CleanupReleases`: releases distinct by guid, and
/// releases without languages get the indexer's `multiLanguages` when the
/// title has a multi-language marker.
pub fn cleanup_releases(releases: Vec<idx::ReleaseInfo>, settings: &Value) -> Vec<ReleaseInfo> {
    let multi = multi_languages(settings);
    let mut seen = std::collections::HashSet::new();
    releases
        .into_iter()
        .filter(|r| seen.insert(r.guid.clone()))
        .map(release_from_indexer)
        .map(|mut r| {
            if r.languages.is_empty()
                && !multi.is_empty()
                && sonarr_parser::title::has_multiple_languages(&r.title)
            {
                r.languages.clone_from(&multi);
            }
            r
        })
        .collect()
}

fn search_mode(m: SearchMode) -> idx::SearchMode {
    match m {
        SearchMode::Default => idx::SearchMode::Default,
        SearchMode::SearchId => idx::SearchMode::SearchId,
        SearchMode::SearchTitle => idx::SearchMode::SearchTitle,
    }
}

fn series_info(s: &Series) -> idx::SeriesSearchInfo {
    idx::SeriesSearchInfo {
        title: s.title.clone(),
        year: s.year,
        series_type: match s.series_type {
            SeriesType::Standard => idx::SeriesType::Standard,
            SeriesType::Daily => idx::SeriesType::Daily,
            SeriesType::Anime => idx::SeriesType::Anime,
        },
        tvdb_id: s.tvdb_id,
        tv_rage_id: s.tv_rage_id,
        tv_maze_id: s.tv_maze_id,
        tmdb_id: s.tmdb_id,
        imdb_id: s.imdb_id.clone().filter(|i| !i.trim().is_empty()),
    }
}

/// `yyyy-MM-dd` air date.
pub fn air_date(e: &Episode) -> Option<NaiveDate> {
    e.air_date
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok())
}

fn episode_info(e: &Episode) -> idx::SearchEpisodeInfo {
    idx::SearchEpisodeInfo {
        season_number: e.season_number,
        episode_number: e.episode_number,
        absolute_episode_number: e.absolute_episode_number,
        scene_season_number: e.scene_season_number,
        scene_episode_number: e.scene_episode_number,
        scene_absolute_episode_number: e.scene_absolute_episode_number,
        title: Some(e.title.clone()).filter(|t| !t.is_empty()),
        air_date: air_date(e),
    }
}

/// The search criteria as the indexers take them.
pub fn criteria_to_indexer(c: &SearchCriteria) -> idx::SearchCriteria {
    let base = idx::SearchCriteriaBase {
        series: series_info(&c.series),
        scene_titles: c.scene_titles.clone(),
        episodes: c.episodes.iter().map(episode_info).collect(),
        search_mode: search_mode(c.search_mode),
        monitored_episodes_only: c.monitored_episodes_only,
        user_invoked_search: c.user_invoked_search,
        interactive_search: c.interactive_search,
    };
    match &c.kind {
        SearchKind::SingleEpisode {
            season_number,
            episode_number,
        } => idx::SearchCriteria::SingleEpisode(idx::SingleEpisodeSearchCriteria {
            base,
            season_number: *season_number,
            episode_number: *episode_number,
        }),
        SearchKind::Season { season_number } => {
            idx::SearchCriteria::Season(idx::SeasonSearchCriteria {
                base,
                season_number: *season_number,
            })
        }
        SearchKind::AnimeEpisode {
            absolute_episode_number,
            season_number,
            episode_number,
            is_season_search,
        } => idx::SearchCriteria::AnimeEpisode(idx::AnimeEpisodeSearchCriteria {
            base,
            absolute_episode_number: *absolute_episode_number,
            episode_number: *episode_number,
            season_number: *season_number,
            is_season_search: *is_season_search,
        }),
        SearchKind::AnimeSeason { season_number } => {
            idx::SearchCriteria::AnimeSeason(idx::AnimeSeasonSearchCriteria {
                base,
                season_number: *season_number,
                season_scene_titles: Vec::new(),
            })
        }
        SearchKind::DailyEpisode { air_date } => {
            idx::SearchCriteria::DailyEpisode(idx::DailyEpisodeSearchCriteria {
                base,
                air_date: *air_date,
            })
        }
        SearchKind::DailySeason { year } => {
            idx::SearchCriteria::DailySeason(idx::DailySeasonSearchCriteria { base, year: *year })
        }
        SearchKind::SpecialEpisode { episode_queries } => {
            idx::SearchCriteria::Special(idx::SpecialEpisodeSearchCriteria {
                base,
                episode_query_titles: episode_queries.clone(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_language_names_and_flags() {
        let r = idx::ReleaseInfo {
            guid: "g".into(),
            title: "Series.S01E01.MULTi.1080p".into(),
            languages: vec!["English".into(), "Klingon".into(), "french".into()],
            indexer_flags: idx::IndexerFlags::FREELEECH | idx::IndexerFlags::INTERNAL,
            indexer_id: 3,
            download_protocol: idx::DownloadProtocol::Torrent,
            ..Default::default()
        };
        let out = release_from_indexer(r);
        assert_eq!(out.languages, vec![Language::ENGLISH, Language::FRENCH]);
        assert_eq!(out.indexer_flags.0, 9);
        assert_eq!(out.indexer_id.get(), 3);
        assert_eq!(out.download_protocol, DownloadProtocol::Torrent);
    }

    #[test]
    fn cleanup_dedupes_and_applies_multi_languages() {
        let a = idx::ReleaseInfo {
            guid: "a".into(),
            title: "Series.S01E01.MULTi.1080p.WEB-GRP".into(),
            ..Default::default()
        };
        let b = idx::ReleaseInfo {
            guid: "a".into(),
            title: "dup".into(),
            ..Default::default()
        };
        let c = idx::ReleaseInfo {
            guid: "c".into(),
            title: "Series.S01E02.1080p.WEB-GRP".into(),
            ..Default::default()
        };
        let settings = serde_json::json!({"multiLanguages": [2, -2]});
        let out = cleanup_releases(vec![a, b, c], &settings);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].languages, vec![Language::FRENCH, Language::ORIGINAL]);
        assert!(out[1].languages.is_empty());
    }
}
