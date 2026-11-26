//! Upstream `AutoTaggingService.GetTagChanges` and the specifications'
//! `IsSatisfiedBy`: evaluates the auto-tagging rules the settings area
//! stores against a series.

use std::collections::BTreeMap;

use async_trait::async_trait;

use super::stores::DbRootFolders;
use crate::app::AppContext;
use crate::disk::path_ext::path_equals;
use crate::models::Series;
use crate::services::settings::{
    AutoTag, AutoTagSpecification, AutoTaggingService, AutoTaggingSpecificationKind,
};
use crate::tv::ports::{AutoTagger, RootFolderLookup, TagChanges};
use crate::tv::{TvError, TvResult};

/// `IsSatisfiedByWithoutNegate` of one specification. Unknown types never
/// match.
fn satisfied_without_negate(kind: &AutoTaggingSpecificationKind, series: &Series) -> bool {
    use AutoTaggingSpecificationKind as K;
    match kind {
        K::Genre { value } => series
            .genres
            .iter()
            .any(|g| value.iter().any(|v| v.eq_ignore_ascii_case(g))),
        K::Monitored => series.monitored,
        K::OriginalLanguage { value } => *value == series.original_language.id,
        K::QualityProfile { value } => *value == series.quality_profile_id.get(),
        K::RootFolder { value } => series
            .root_folder_path
            .as_deref()
            .is_some_and(|r| path_equals(r, value)),
        K::SeriesType { value } => *value == series.series_type.as_i32(),
        K::Status { status } => *status == series.status.as_i32(),
        K::Tag { value } => series.tags.iter().any(|t| t.get() == *value),
        K::Year { min, max } => series.year >= *min && series.year <= *max,
        K::Unknown { .. } => false,
    }
}

/// Upstream `IsSatisfiedBy` (with `Negate`).
pub fn specification_matches(spec: &AutoTagSpecification, series: &Series) -> bool {
    satisfied_without_negate(&spec.kind, series) != spec.negate
}

/// Upstream `SpecificationMatchesGroup.DidMatch` over the specifications
/// grouped by type: every group matches unless a required one failed or
/// none matched.
pub fn rule_matches(tag: &AutoTag, series: &Series) -> bool {
    let mut groups: BTreeMap<&str, Vec<(bool, bool)>> = BTreeMap::new();
    for spec in &tag.specifications {
        groups
            .entry(spec.kind.type_name())
            .or_default()
            .push((spec.required, specification_matches(spec, series)));
    }
    groups.values().all(|group| {
        !(group
            .iter()
            .any(|(required, matched)| *required && !matched)
            || group.iter().all(|(_, matched)| !matched))
    })
}

/// Upstream `GetTagChanges`, given the rules and a series whose
/// `root_folder_path` is already set to its best root folder.
pub fn tag_changes(rules: &[AutoTag], series: &Series) -> TagChanges {
    let mut changes = TagChanges::default();
    for rule in rules {
        if rule_matches(rule, series) {
            for tag in &rule.tags {
                if !series.tags.contains(tag) {
                    changes.tags_to_add.insert(*tag);
                }
            }
            continue;
        }
        if rule.remove_tags_automatically {
            changes.tags_to_remove.extend(rule.tags.iter().copied());
        }
    }
    changes
}

/// [`AutoTagger`] over the stored `AutoTagging` rules.
#[derive(Clone)]
pub struct DbAutoTagger {
    ctx: AppContext,
}

impl DbAutoTagger {
    pub fn new(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }
}

#[async_trait]
impl AutoTagger for DbAutoTagger {
    async fn tag_changes(&self, series: &Series) -> TvResult<TagChanges> {
        let rules = AutoTaggingService::new(&self.ctx)
            .all()
            .await
            .map_err(|e| TvError::Port(e.to_string()))?;
        if rules.is_empty() {
            return Ok(TagChanges::default());
        }
        // Upstream sets the root folder path on the series first.
        let mut series = series.clone();
        series.root_folder_path = DbRootFolders::new(self.ctx.main_db().pool())
            .best_root_folder_path(&series.path)
            .await?;
        Ok(tag_changes(&rules, &series))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::ids::TagId;

    fn spec(
        kind: AutoTaggingSpecificationKind,
        negate: bool,
        required: bool,
    ) -> AutoTagSpecification {
        AutoTagSpecification {
            name: "x".into(),
            negate,
            required,
            kind,
        }
    }

    #[test]
    fn groups_by_type_and_honours_required_and_negate() {
        let series = Series {
            genres: vec!["Comedy".into()],
            year: 2000,
            monitored: true,
            tags: BTreeSet::from([TagId::new(9)]),
            ..Default::default()
        };
        let mut rule = AutoTag {
            tags: BTreeSet::from([TagId::new(1), TagId::new(9)]),
            specifications: vec![
                spec(
                    AutoTaggingSpecificationKind::Genre {
                        value: vec!["comedy".into()],
                    },
                    false,
                    false,
                ),
                spec(
                    AutoTaggingSpecificationKind::Genre {
                        value: vec!["drama".into()],
                    },
                    false,
                    false,
                ),
                spec(
                    AutoTaggingSpecificationKind::Year {
                        min: 1990,
                        max: 2005,
                    },
                    false,
                    false,
                ),
            ],
            ..Default::default()
        };
        let changes = tag_changes(std::slice::from_ref(&rule), &series);
        assert_eq!(changes.tags_to_add, BTreeSet::from([TagId::new(1)]));

        // A required drama genre fails the genre group.
        rule.specifications[1].required = true;
        rule.remove_tags_automatically = true;
        let changes = tag_changes(std::slice::from_ref(&rule), &series);
        assert!(changes.tags_to_add.is_empty());
        assert_eq!(changes.tags_to_remove.len(), 2);

        // Negated monitored on a monitored series fails.
        let negated = AutoTag {
            tags: BTreeSet::from([TagId::new(3)]),
            specifications: vec![spec(AutoTaggingSpecificationKind::Monitored, true, false)],
            ..Default::default()
        };
        assert!(!rule_matches(&negated, &series));
    }
}
