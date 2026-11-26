//! `Profiles/Releases/ReleaseProfile.cs` (table `ReleaseProfiles`).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::{IndexerId, ReleaseProfileId, TagId};

/// Required / ignored terms for releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReleaseProfile {
    pub id: ReleaseProfileId,
    pub name: Option<String>,
    pub enabled: bool,
    /// Terms (or `/regex/i`) of which at least one must match.
    pub required: Vec<String>,
    /// Terms (or `/regex/i`) none of which may match.
    pub ignored: Vec<String>,
    pub air_date_restriction: bool,
    /// Days.
    pub air_date_grace_period: i32,
    pub allow_season_pack_without_all_episodes_aired: bool,
    /// Empty means all indexers.
    pub indexer_ids: Vec<IndexerId>,
    pub tags: BTreeSet<TagId>,
    pub excluded_tags: BTreeSet<TagId>,
}

impl Default for ReleaseProfile {
    fn default() -> Self {
        Self {
            id: ReleaseProfileId::default(),
            name: None,
            enabled: true,
            required: Vec::new(),
            ignored: Vec::new(),
            air_date_restriction: false,
            air_date_grace_period: 0,
            allow_season_pack_without_all_episodes_aired: false,
            indexer_ids: Vec::new(),
            tags: BTreeSet::new(),
            excluded_tags: BTreeSet::new(),
        }
    }
}
