//! The `ImportListItems` table (upstream
//! `ImportListItems/ImportListItemService.cs`).

use sonarr_db::repositories::providers::{ImportListItemRepository, ImportListItemRow};

use super::model::ImportListItem;
use crate::app::AppContext;
use crate::services::providers::ProviderResult;

/// Upstream `ImportListItemService`.
pub struct ImportListItemService {
    repo: ImportListItemRepository,
}

impl ImportListItemService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: ImportListItemRepository::new(ctx.main_db().pool()),
        }
    }

    /// Every stored item.
    pub async fn all(&self) -> ProviderResult<Vec<ImportListItem>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(ImportListItem::from_row)
            .collect())
    }

    /// Upstream `GetAllForLists`.
    pub async fn get_all_for_lists(&self, list_ids: &[i32]) -> ProviderResult<Vec<ImportListItem>> {
        Ok(self
            .repo
            .get_all_for_lists(list_ids)
            .await?
            .into_iter()
            .map(ImportListItem::from_row)
            .collect())
    }

    /// Upstream `SyncSeriesForList`: inserts new items, updates matching
    /// ones and deletes the rest of the list's stored items. Returns the
    /// number removed.
    pub async fn sync_series_for_list(
        &self,
        list_series: &[ImportListItem],
        list_id: i32,
    ) -> ProviderResult<usize> {
        let mut existing = self.get_all_for_lists(&[list_id]).await?;
        let mut to_add: Vec<ImportListItemRow> = Vec::new();
        let mut to_update: Vec<ImportListItemRow> = Vec::new();
        for item in list_series {
            let Some(pos) = existing.iter().position(|e| same_item(e, item)) else {
                let mut row = item.to_row();
                row.id = 0;
                row.import_list_id = list_id;
                to_add.push(row);
                continue;
            };
            let mut found = existing.remove(pos);
            found.title = item.title.clone();
            found.year = item.year;
            found.tvdb_id = item.tvdb_id;
            found.imdb_id = item.imdb_id.clone();
            found.tmdb_id = item.tmdb_id;
            found.mal_id = item.mal_id;
            found.ani_list_id = item.ani_list_id;
            found.release_date = item.release_date;
            to_update.push(found.to_row());
        }
        if !to_add.is_empty() {
            self.repo.insert_many(&mut to_add).await?;
        }
        if !to_update.is_empty() {
            self.repo.update_many(&to_update).await?;
        }
        let removed: Vec<i32> = existing.iter().map(|e| e.id).collect();
        if !removed.is_empty() {
            self.repo.delete_many(&removed).await?;
        }
        Ok(removed.len())
    }

    /// Upstream `HandleAsync(ProviderDeletedEvent)`.
    pub async fn delete_for_list(&self, list_id: i32) -> ProviderResult<()> {
        self.repo.delete_for_lists(&[list_id]).await?;
        Ok(())
    }
}

/// Upstream `FindItem`: the same series by any id both sides have.
fn same_item(e: &ImportListItem, item: &ImportListItem) -> bool {
    (e.tvdb_id > 0 && item.tvdb_id > 0 && e.tvdb_id == item.tvdb_id)
        || matches!((e.imdb(), item.imdb()), (Some(a), Some(b)) if a == b)
        || (e.tmdb_id > 0 && item.tmdb_id > 0 && e.tmdb_id == item.tmdb_id)
        || (e.mal_id > 0 && item.mal_id > 0 && e.mal_id == item.mal_id)
        || (e.ani_list_id > 0 && item.ani_list_id > 0 && e.ani_list_id == item.ani_list_id)
}
