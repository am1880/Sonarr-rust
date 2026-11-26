//! The configured indexer (the parts of upstream `IndexerDefinition` an
//! indexer needs) and `IndexerBase.CleanupReleases`.

use std::collections::HashSet;

use crate::{DownloadProtocol, ReleaseInfo};

/// Upstream `IndexerDefinition.Priority` default.
pub const DEFAULT_PRIORITY: i32 = 25;

/// Identity and priority of a configured indexer, as stored in upstream's
/// `Indexers` table, copied onto every release it returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerDefinition {
    /// `Indexers.Id` (0 for an indexer that has not been saved yet).
    pub id: i32,
    /// `Indexers.Name`, the user's name for the indexer.
    pub name: String,
    /// `Indexers.Priority` (1 = highest, default 25).
    pub priority: i32,
    /// `Indexers.SeasonSearchMaximumSingleEpisodeAge` (days, 0 = off).
    pub season_search_maximum_single_episode_age: i32,
}

impl Default for IndexerDefinition {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            priority: DEFAULT_PRIORITY,
            season_search_maximum_single_episode_age: 0,
        }
    }
}

impl IndexerDefinition {
    pub fn new(id: i32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            ..Self::default()
        }
    }

    /// Upstream `IndexerBase.CleanupReleases`: de-duplicates by guid (first
    /// wins) and stamps the indexer identity, priority and protocol.
    ///
    /// Upstream also applies the indexer's `MultiLanguages` setting to
    /// releases without languages whose title has a multi-language marker;
    /// that needs the release-name parser and is left to the caller.
    pub fn cleanup_releases(
        &self,
        releases: Vec<ReleaseInfo>,
        protocol: DownloadProtocol,
    ) -> Vec<ReleaseInfo> {
        let mut seen = HashSet::new();
        releases
            .into_iter()
            .filter(|r| seen.insert(r.guid.clone()))
            .map(|mut r| {
                r.indexer_id = self.id;
                r.indexer = self.name.clone();
                r.download_protocol = protocol;
                r.indexer_priority = self.priority;
                r.season_search_maximum_single_episode_age =
                    self.season_search_maximum_single_episode_age;
                r
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_dedupes_and_stamps() {
        let def = IndexerDefinition {
            id: 3,
            name: "Geek".into(),
            priority: 10,
            season_search_maximum_single_episode_age: 7,
        };
        let r = |guid: &str, title: &str| ReleaseInfo {
            guid: guid.into(),
            title: title.into(),
            ..Default::default()
        };
        let out = def.cleanup_releases(
            vec![r("a", "first"), r("b", "x"), r("a", "dupe")],
            DownloadProtocol::Usenet,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].title, "first");
        assert!(out.iter().all(|r| r.indexer_id == 3
            && r.indexer == "Geek"
            && r.indexer_priority == 10
            && r.season_search_maximum_single_episode_age == 7
            && r.download_protocol == DownloadProtocol::Usenet));
        assert_eq!(IndexerDefinition::new(1, "x").priority, 25);
    }
}
