//! Quality profiles, ported from upstream `Profiles/Qualities/QualityProfile.cs`,
//! `QualityProfileQualityItem.cs`, `QualityIndex.cs` and
//! `Profiles/ProfileFormatItem.cs` (table `QualityProfiles`).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use sonarr_parser::Quality;

use crate::ids::{CustomFormatId, QualityProfileId};

/// A quality or a group of qualities in a profile
/// (`QualityProfileQualityItem`, embedded in `QualityProfiles.Items`).
///
/// A single quality has `quality: Some(..)` and no `items`; a group has
/// `id > 0`, a `name`, `quality: None` and its member `items`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityProfileQualityItem {
    /// Group id (upstream omits it when 0).
    #[serde(skip_serializing_if = "is_zero")]
    pub id: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub quality: Option<Quality>,
    pub items: Vec<QualityProfileQualityItem>,
    pub allowed: bool,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
    pub preferred_size: Option<f64>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

impl QualityProfileQualityItem {
    /// Upstream `GetQualities`: the item's quality, or the group members'.
    pub fn qualities(&self) -> Vec<Quality> {
        match self.quality {
            Some(q) => vec![q],
            None => self.items.iter().filter_map(|i| i.quality).collect(),
        }
    }
}

/// A custom format score in a profile (`ProfileFormatItem`; stored with the
/// format as its id via upstream `CustomFormatIntConverter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfileFormatItem {
    pub format: CustomFormatId,
    pub score: i32,
}

/// Position of a quality within a profile (`QualityIndex`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct QualityIndex {
    pub index: usize,
    pub group_index: usize,
}

impl QualityIndex {
    /// Upstream `CompareTo(right, respectGroupOrder)`.
    pub fn compare(&self, other: &QualityIndex, respect_group_order: bool) -> Ordering {
        let ord = self.index.cmp(&other.index);
        if respect_group_order && ord == Ordering::Equal {
            self.group_index.cmp(&other.group_index)
        } else {
            ord
        }
    }
}

/// A quality profile (`QualityProfile`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityProfile {
    pub id: QualityProfileId,
    pub name: String,
    pub upgrade_allowed: bool,
    /// Id of the cutoff quality or quality group.
    pub cutoff: i32,
    pub min_format_score: i32,
    pub cutoff_format_score: i32,
    pub min_upgrade_format_score: i32,
    pub format_items: Vec<ProfileFormatItem>,
    /// Ordered lowest to highest preference.
    pub items: Vec<QualityProfileQualityItem>,
}

impl QualityProfile {
    /// Upstream `FirststAllowedQuality`.
    pub fn first_allowed_quality(&self) -> Option<Quality> {
        let item = self.items.iter().find(|i| i.allowed)?;
        item.quality
            .or_else(|| item.items.first().and_then(|i| i.quality))
    }

    /// Upstream `LastAllowedQuality`.
    pub fn last_allowed_quality(&self) -> Option<Quality> {
        let item = self.items.iter().rev().find(|i| i.allowed)?;
        item.quality
            .or_else(|| item.items.last().and_then(|i| i.quality))
    }

    /// Upstream `GetIndex(id, respectGroupOrder)`; `id` is a quality id or a
    /// group id. Returns index 0 when not found, as upstream.
    pub fn get_index(&self, id: i32, respect_group_order: bool) -> QualityIndex {
        for (i, item) in self.items.iter().enumerate() {
            if item.quality.is_some_and(|q| q.id == id) || (item.id > 0 && item.id == id) {
                return QualityIndex {
                    index: i,
                    group_index: 0,
                };
            }
            for (g, group_item) in item.items.iter().enumerate() {
                if group_item.quality.is_some_and(|q| q.id == id) {
                    return QualityIndex {
                        index: i,
                        group_index: if respect_group_order { g } else { 0 },
                    };
                }
            }
        }
        QualityIndex::default()
    }

    /// Upstream `CalculateCustomFormatScore`.
    pub fn calculate_custom_format_score(&self, formats: &[CustomFormatId]) -> i32 {
        self.format_items
            .iter()
            .filter(|f| formats.contains(&f.format))
            .map(|f| f.score)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single(q: Quality, allowed: bool) -> QualityProfileQualityItem {
        QualityProfileQualityItem {
            quality: Some(q),
            allowed,
            ..Default::default()
        }
    }

    #[test]
    fn index_and_allowed_lookup() {
        let profile = QualityProfile {
            items: vec![
                single(Quality::SDTV, false),
                QualityProfileQualityItem {
                    id: 1000,
                    name: Some("WEB 1080p".into()),
                    items: vec![
                        single(Quality::WEBRIP_1080P, true),
                        single(Quality::WEBDL_1080P, true),
                    ],
                    allowed: true,
                    ..Default::default()
                },
                single(Quality::BLURAY_1080P, false),
            ],
            ..Default::default()
        };
        assert_eq!(profile.first_allowed_quality(), Some(Quality::WEBRIP_1080P));
        assert_eq!(profile.last_allowed_quality(), Some(Quality::WEBDL_1080P));
        assert_eq!(
            profile.get_index(Quality::WEBDL_1080P.id, true).group_index,
            1
        );
        assert_eq!(profile.get_index(1000, false).index, 1);
        assert_eq!(profile.get_index(Quality::BLURAY_1080P.id, false).index, 2);
    }

    #[test]
    fn items_serialise_like_upstream() {
        let json = serde_json::to_value(single(Quality::HDTV_720P, true)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"quality": 4, "items": [], "allowed": true,
                "minSize": null, "maxSize": null, "preferredSize": null})
        );
    }
}
