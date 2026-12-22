//! `Tags` (`Tags/TagRepository.cs`) and the cross-table tag-usage queries
//! upstream's `TagService` builds from every taggable table.
//!
//! # Label case
//!
//! Like upstream, the repository compares labels exactly (SQLite `=` is
//! case-sensitive). Upstream's `TagService.Add`/`Update` lower-case the label
//! before writing, so stored labels are lower-case; that rule belongs to the
//! caller (sonarr-core), not to this crate.
//!
//! # Usage queries
//!
//! Tag sets are JSON int arrays (`HashSet<int>`) in each table's `Tags`
//! column, NULL on some provider tables. The queries read them with SQLite
//! `json_each`, treating NULL or malformed JSON as "no tags", and are
//! read-only over tables owned by other repositories.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::sqlite::SqliteRow;

use super::crud::{col, placeholders, Entity, Repository, SqlValue};
use crate::error::{DbError, DbResult};

/// One `Tags` row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagRow {
    pub id: i32,
    pub label: String,
}

impl TagRow {
    /// A new (not yet inserted) tag.
    pub fn new(label: impl Into<String>) -> Self {
        TagRow {
            id: 0,
            label: label.into(),
        }
    }
}

impl Entity for TagRow {
    const TABLE: &'static str = "Tags";
    const COLUMNS: &'static [&'static str] = &["Label"];

    fn id(&self) -> i32 {
        self.id
    }

    fn set_id(&mut self, id: i32) {
        self.id = id;
    }

    fn to_values(&self) -> DbResult<Vec<SqlValue>> {
        Ok(vec![SqlValue::from(&self.label)])
    }

    fn from_row(row: &SqliteRow) -> DbResult<Self> {
        Ok(TagRow {
            id: col(row, "Id")?,
            label: col(row, "Label")?,
        })
    }
}

/// Repository over `Tags`.
pub type TagRepository = Repository<TagRow>;

/// Where a tag is referenced (upstream `TagDetails` without id/label).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagUsage {
    pub series_ids: Vec<i32>,
    pub notification_ids: Vec<i32>,
    /// Release profiles whose `Tags` contain the tag (upstream's
    /// `RestrictionIds`).
    pub restriction_ids: Vec<i32>,
    pub excluded_release_profile_ids: Vec<i32>,
    pub delay_profile_ids: Vec<i32>,
    pub import_list_ids: Vec<i32>,
    pub indexer_ids: Vec<i32>,
    pub auto_tag_ids: Vec<i32>,
    pub download_client_ids: Vec<i32>,
}

impl TagUsage {
    /// Upstream `TagDetails.InUse`: a tag in use cannot be deleted.
    pub fn in_use(&self) -> bool {
        !(self.series_ids.is_empty()
            && self.notification_ids.is_empty()
            && self.restriction_ids.is_empty()
            && self.excluded_release_profile_ids.is_empty()
            && self.delay_profile_ids.is_empty()
            && self.import_list_ids.is_empty()
            && self.indexer_ids.is_empty()
            && self.auto_tag_ids.is_empty()
            && self.download_client_ids.is_empty())
    }
}

/// A tag with its usage (upstream `TagDetails`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDetailsRow {
    pub tag: TagRow,
    pub usage: TagUsage,
}

/// Which `TagUsage` list a tag column feeds.
#[derive(Debug, Clone, Copy)]
enum UsageField {
    Series,
    Notifications,
    Restrictions,
    ExcludedReleaseProfiles,
    DelayProfiles,
    ImportLists,
    Indexers,
    AutoTags,
    DownloadClients,
}

impl UsageField {
    fn list(self, usage: &mut TagUsage) -> &mut Vec<i32> {
        match self {
            UsageField::Series => &mut usage.series_ids,
            UsageField::Notifications => &mut usage.notification_ids,
            UsageField::Restrictions => &mut usage.restriction_ids,
            UsageField::ExcludedReleaseProfiles => &mut usage.excluded_release_profile_ids,
            UsageField::DelayProfiles => &mut usage.delay_profile_ids,
            UsageField::ImportLists => &mut usage.import_list_ids,
            UsageField::Indexers => &mut usage.indexer_ids,
            UsageField::AutoTags => &mut usage.auto_tag_ids,
            UsageField::DownloadClients => &mut usage.download_client_ids,
        }
    }
}

/// Every `(table, tag column)` upstream's `TagService` inspects.
const TAG_COLUMNS: &[(&str, &str, UsageField)] = &[
    ("Series", "Tags", UsageField::Series),
    ("Notifications", "Tags", UsageField::Notifications),
    ("ReleaseProfiles", "Tags", UsageField::Restrictions),
    (
        "ReleaseProfiles",
        "ExcludedTags",
        UsageField::ExcludedReleaseProfiles,
    ),
    ("DelayProfiles", "Tags", UsageField::DelayProfiles),
    ("ImportLists", "Tags", UsageField::ImportLists),
    ("Indexers", "Tags", UsageField::Indexers),
    ("AutoTagging", "Tags", UsageField::AutoTags),
    ("DownloadClients", "Tags", UsageField::DownloadClients),
];

/// `json_each` over a possibly NULL or malformed JSON column.
fn json_each_of(alias: &str, column: &str) -> String {
    format!(
        "json_each(CASE WHEN json_valid({alias}.\"{column}\") THEN {alias}.\"{column}\" ELSE '[]' END)"
    )
}

/// Auto-tagging rules with a `TagSpecification` whose `value` is a tag id.
fn auto_tag_spec_pairs_sql() -> String {
    format!(
        "SELECT a.\"Id\", json_extract(s.value, '$.body.value') AS v FROM \"AutoTagging\" a, {} s \
         WHERE json_extract(s.value, '$.type') = 'TagSpecification' \
           AND json_type(s.value, '$.body.value') = 'integer'",
        json_each_of("a", "Specifications")
    )
}

impl Repository<TagRow> {
    /// The tag with exactly this label (upstream `FindByLabel`).
    pub async fn find_by_label(&self, label: &str) -> DbResult<Option<TagRow>> {
        let mut rows = self
            .fetch_where("\"Label\" = ?", vec![SqlValue::from(label)])
            .await?;
        Ok(rows.pop())
    }

    /// The tag with exactly this label, or an error (upstream `GetByLabel`).
    pub async fn get_by_label(&self, label: &str) -> DbResult<TagRow> {
        self.find_by_label(label)
            .await?
            .ok_or_else(|| DbError::InvalidValue {
                column: "Label",
                message: format!("didn't find tag with label {label:?}"),
            })
    }

    /// The tags with these ids that exist (upstream `GetTags`; missing ids
    /// are skipped, unlike `get_many`).
    pub async fn get_tags(&self, ids: &BTreeSet<i32>) -> DbResult<Vec<TagRow>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let clause = format!("\"Id\" IN ({}) ORDER BY \"Id\"", placeholders(ids.len()));
        self.fetch_where(&clause, ids.iter().map(|id| SqlValue::from(*id)).collect())
            .await
    }

    /// Every tag ordered by label (upstream `TagService.All`).
    pub async fn all_ordered_by_label(&self) -> DbResult<Vec<TagRow>> {
        self.fetch_where("1 = 1 ORDER BY \"Label\", \"Id\"", Vec::new())
            .await
    }

    /// Where `tag_id` is used, as upstream `TagService.Details(int)`: every
    /// taggable table's tag set. Like upstream's single-tag variant, auto
    /// tagging rules count only through their own `Tags`, not through
    /// `TagSpecification`s (see [`Self::auto_tag_ids_referencing`]).
    pub async fn usage(&self, tag_id: i32) -> DbResult<TagUsage> {
        let mut usage = TagUsage::default();
        for (table, column, field) in TAG_COLUMNS {
            *field.list(&mut usage) = self.ids_with_tag(table, column, tag_id).await?;
        }
        Ok(usage)
    }

    /// Ids of rows of `table` whose JSON tag set `column` contains `tag_id`.
    async fn ids_with_tag(&self, table: &str, column: &str, tag_id: i32) -> DbResult<Vec<i32>> {
        let sql = format!(
            "SELECT t.\"Id\" FROM \"{table}\" t \
             WHERE EXISTS (SELECT 1 FROM {} j WHERE j.value = ?) ORDER BY t.\"Id\"",
            json_each_of("t", column)
        );
        Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(tag_id)
            .fetch_all(self.pool())
            .await?)
    }

    /// Series ids tagged with `tag_id` (upstream `SeriesService.AllForTag`).
    pub async fn series_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("Series", "Tags", tag_id).await
    }

    /// Delay profile ids tagged with `tag_id`.
    pub async fn delay_profile_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("DelayProfiles", "Tags", tag_id).await
    }

    /// Release profile ids whose `Tags` contain `tag_id`.
    pub async fn release_profile_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("ReleaseProfiles", "Tags", tag_id).await
    }

    /// Release profile ids whose `ExcludedTags` contain `tag_id`.
    pub async fn release_profile_ids_excluding_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("ReleaseProfiles", "ExcludedTags", tag_id)
            .await
    }

    /// Import list ids tagged with `tag_id`.
    pub async fn import_list_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("ImportLists", "Tags", tag_id).await
    }

    /// Notification ids tagged with `tag_id`.
    pub async fn notification_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("Notifications", "Tags", tag_id).await
    }

    /// Indexer ids tagged with `tag_id`.
    pub async fn indexer_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("Indexers", "Tags", tag_id).await
    }

    /// Download client ids tagged with `tag_id`.
    pub async fn download_client_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("DownloadClients", "Tags", tag_id).await
    }

    /// Auto-tagging rule ids whose own `Tags` contain `tag_id`
    /// (upstream `AutoTaggingService.AllForTag`).
    pub async fn auto_tag_ids_with_tag(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        self.ids_with_tag("AutoTagging", "Tags", tag_id).await
    }

    /// Auto-tagging rule ids that apply `tag_id` or test for it with a
    /// `TagSpecification` (upstream `TagService.GetAutoTagIds`).
    pub async fn auto_tag_ids_referencing(&self, tag_id: i32) -> DbResult<Vec<i32>> {
        let mut ids: BTreeSet<i32> = self
            .auto_tag_ids_with_tag(tag_id)
            .await?
            .into_iter()
            .collect();
        let sql = format!(
            "SELECT p.\"Id\" FROM ({}) p WHERE p.v = ?",
            auto_tag_spec_pairs_sql()
        );
        let referencing: Vec<i32> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(tag_id)
            .fetch_all(self.pool())
            .await?;
        ids.extend(referencing);
        Ok(ids.into_iter().collect())
    }
    /// Usage of every tag, ordered by label (upstream `TagService.Details()`,
    /// which also counts auto-tagging `TagSpecification`s).
    pub async fn all_details(&self) -> DbResult<Vec<TagDetailsRow>> {
        let tags = self.all_ordered_by_label().await?;
        let mut usage: BTreeMap<i32, TagUsage> =
            tags.iter().map(|t| (t.id, TagUsage::default())).collect();

        for (table, column, field) in TAG_COLUMNS {
            let sql = format!(
                "SELECT t.\"Id\", j.value FROM \"{table}\" t, {} j \
                 WHERE j.type = 'integer' ORDER BY t.\"Id\"",
                json_each_of("t", column)
            );
            let pairs: Vec<(i32, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .fetch_all(self.pool())
                .await?;
            add_pairs(&mut usage, *field, pairs);
        }

        let spec_sql = format!(
            "SELECT p.\"Id\", p.v FROM ({}) p ORDER BY p.\"Id\"",
            auto_tag_spec_pairs_sql()
        );
        let pairs: Vec<(i32, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(spec_sql))
            .fetch_all(self.pool())
            .await?;
        add_pairs(&mut usage, UsageField::AutoTags, pairs);

        Ok(tags
            .into_iter()
            .map(|tag| {
                let mut u = usage.remove(&tag.id).unwrap_or_default();
                dedup_sorted(&mut u);
                TagDetailsRow { tag, usage: u }
            })
            .collect())
    }
}

fn add_pairs(usage: &mut BTreeMap<i32, TagUsage>, field: UsageField, pairs: Vec<(i32, i64)>) {
    for (row_id, tag_id) in pairs {
        let Ok(tag_id) = i32::try_from(tag_id) else {
            continue;
        };
        if let Some(u) = usage.get_mut(&tag_id) {
            field.list(u).push(row_id);
        }
    }
}

fn dedup_sorted(usage: &mut TagUsage) {
    for list in [
        &mut usage.series_ids,
        &mut usage.notification_ids,
        &mut usage.restriction_ids,
        &mut usage.excluded_release_profile_ids,
        &mut usage.delay_profile_ids,
        &mut usage.import_list_ids,
        &mut usage.indexer_ids,
        &mut usage.auto_tag_ids,
        &mut usage.download_client_ids,
    ] {
        list.sort_unstable();
        list.dedup();
    }
}
