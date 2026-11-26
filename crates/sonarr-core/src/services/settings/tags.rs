//! `Tags/TagService.cs` over `Tags`, with usage across every taggable
//! table.

use sonarr_db::repositories::profiles::{TagRepository, TagRow, TagUsage};

use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};
use crate::ids::TagId;

/// A tag (`Tags/Tag.cs`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tag {
    pub id: TagId,
    pub label: String,
}

/// Upstream `TagDetails`: a tag and where it is used.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagDetails {
    pub tag: Tag,
    pub usage: TagUsage,
}

impl TagDetails {
    /// Upstream `InUse`.
    pub fn in_use(&self) -> bool {
        self.usage.in_use()
    }
}

fn to_model(row: TagRow) -> Tag {
    Tag {
        id: TagId::new(row.id),
        label: row.label,
    }
}

/// Upstream `TagService`.
#[derive(Debug, Clone)]
pub struct TagService {
    ctx: AppContext,
    repo: TagRepository,
}

impl TagService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: TagRepository::new(ctx.main_db().pool()),
        }
    }

    /// Every tag ordered by label.
    pub async fn all(&self) -> SettingsResult<Vec<Tag>> {
        Ok(self
            .repo
            .all_ordered_by_label()
            .await?
            .into_iter()
            .map(to_model)
            .collect())
    }

    /// Upstream `GetTag(int)`.
    pub async fn get(&self, id: TagId) -> SettingsResult<Tag> {
        Ok(to_model(self.repo.get(id.get()).await?))
    }

    /// Upstream `GetTag(string)`: an all-digit text is an id, else a label.
    pub async fn get_by_id_or_label(&self, tag: &str) -> SettingsResult<Tag> {
        if !tag.is_empty() && tag.chars().all(|c| c.is_ascii_digit()) {
            let id = tag
                .parse::<i32>()
                .map_err(|_| SettingsError::Invalid(format!("invalid tag id {tag}")))?;
            return self.get(TagId::new(id)).await;
        }
        self.repo
            .find_by_label(tag)
            .await?
            .map(to_model)
            .ok_or_else(|| {
                SettingsError::InvalidOperation(format!("Didn't find tag with label {tag}"))
            })
    }

    /// Upstream `Add`: an existing tag with the same label is returned
    /// as-is; otherwise the label is stored lower-cased.
    pub async fn add(&self, label: &str) -> SettingsResult<Tag> {
        if let Some(existing) = self.repo.find_by_label(label).await? {
            return Ok(to_model(existing));
        }
        let lower = label.to_lowercase();
        if let Some(existing) = self.repo.find_by_label(&lower).await? {
            return Ok(to_model(existing));
        }
        let tag = to_model(self.repo.insert(TagRow::new(lower)).await?);
        publish(&self.ctx, "tag", ResourceAction::Sync, None);
        Ok(tag)
    }

    /// Upstream `Update` (label lower-cased).
    pub async fn update(&self, tag: &Tag) -> SettingsResult<Tag> {
        let row = TagRow {
            id: tag.id.get(),
            label: tag.label.to_lowercase(),
        };
        self.repo.update(&row).await?;
        publish(&self.ctx, "tag", ResourceAction::Sync, None);
        Ok(to_model(row))
    }

    /// Upstream `Details(int)`.
    pub async fn details(&self, id: TagId) -> SettingsResult<TagDetails> {
        let tag = self.get(id).await?;
        let usage = self.repo.usage(id.get()).await?;
        Ok(TagDetails { tag, usage })
    }

    /// Upstream `Details()`.
    pub async fn all_details(&self) -> SettingsResult<Vec<TagDetails>> {
        Ok(self
            .repo
            .all_details()
            .await?
            .into_iter()
            .map(|d| TagDetails {
                tag: to_model(d.tag),
                usage: d.usage,
            })
            .collect())
    }

    /// Upstream `Delete`: refused (409) while the tag is in use.
    pub async fn delete(&self, id: TagId) -> SettingsResult<()> {
        let details = self.details(id).await?;
        if details.in_use() {
            return Err(SettingsError::Conflict(format!(
                "Tag with ID {} '{}' cannot be deleted since it's still in use",
                id.get(),
                details.tag.label
            )));
        }
        self.repo.delete(id.get()).await?;
        publish(&self.ctx, "tag", ResourceAction::Sync, None);
        Ok(())
    }
}
