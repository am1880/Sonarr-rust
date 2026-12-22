//! `ImportLists/Exclusions/ImportListExclusionService.cs` over
//! `ImportListExclusions`.

use sonarr_db::repositories::profiles::{ImportListExclusionRepository, ImportListExclusionRow};

use super::{publish, SettingsResult};
use crate::app::{AppContext, ResourceAction};

/// Id of an `ImportListExclusions` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ImportListExclusionId(pub i32);

/// A series excluded from import lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportListExclusion {
    pub id: ImportListExclusionId,
    pub tvdb_id: i32,
    pub title: String,
}

/// Sort keys of the paged listing (upstream allows `id`, `title`, `tvdbId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExclusionSortKey {
    Id,
    Title,
    TvdbId,
}

impl ExclusionSortKey {
    /// The key for an API sort key (case-insensitive), if allowed.
    pub fn parse(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().as_str() {
            "id" => Some(Self::Id),
            "title" => Some(Self::Title),
            "tvdbid" => Some(Self::TvdbId),
            _ => None,
        }
    }

    fn column(self) -> &'static str {
        match self {
            Self::Id => "\"Id\"",
            Self::Title => "\"Title\"",
            Self::TvdbId => "\"TvdbId\"",
        }
    }
}

fn to_model(row: ImportListExclusionRow) -> ImportListExclusion {
    ImportListExclusion {
        id: ImportListExclusionId(row.id),
        tvdb_id: row.tvdb_id,
        title: row.title,
    }
}

fn to_row(e: &ImportListExclusion) -> ImportListExclusionRow {
    ImportListExclusionRow {
        id: e.id.0,
        tvdb_id: e.tvdb_id,
        title: e.title.clone(),
    }
}

/// Upstream `ImportListExclusionService`.
#[derive(Debug, Clone)]
pub struct ImportListExclusionService {
    ctx: AppContext,
    repo: ImportListExclusionRepository,
}

impl ImportListExclusionService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: ImportListExclusionRepository::new(ctx.main_db().pool()),
        }
    }

    pub async fn all(&self) -> SettingsResult<Vec<ImportListExclusion>> {
        Ok(self.repo.all().await?.into_iter().map(to_model).collect())
    }

    pub async fn get(&self, id: ImportListExclusionId) -> SettingsResult<ImportListExclusion> {
        Ok(to_model(self.repo.get(id.0).await?))
    }

    pub async fn find_by_tvdb_id(
        &self,
        tvdb_id: i32,
    ) -> SettingsResult<Option<ImportListExclusion>> {
        Ok(self.repo.find_by_tvdb_id(tvdb_id).await?.map(to_model))
    }

    /// One page ordered by `sort` (ties by id), with the total count.
    pub async fn paged(
        &self,
        sort: ExclusionSortKey,
        ascending: bool,
        page: i32,
        page_size: i32,
    ) -> SettingsResult<(Vec<ImportListExclusion>, i64)> {
        let total = self.repo.count().await?;
        let dir = if ascending { "ASC" } else { "DESC" };
        let sql = format!(
            "SELECT \"Id\", \"TvdbId\", \"Title\" FROM \"ImportListExclusions\" \
             ORDER BY {} {dir}, \"Id\" {dir} LIMIT ? OFFSET ?",
            sort.column()
        );
        let page_size = i64::from(page_size.max(0));
        let offset = (i64::from(page.max(1)) - 1) * page_size;
        let rows: Vec<(i32, i32, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(page_size)
            .bind(offset)
            .fetch_all(self.ctx.main_db().pool())
            .await?;
        Ok((
            rows.into_iter()
                .map(|(id, tvdb_id, title)| ImportListExclusion {
                    id: ImportListExclusionId(id),
                    tvdb_id,
                    title,
                })
                .collect(),
            total,
        ))
    }

    pub async fn add(
        &self,
        exclusion: &ImportListExclusion,
    ) -> SettingsResult<ImportListExclusion> {
        let mut row = to_row(exclusion);
        row.id = 0;
        let saved = to_model(self.repo.insert(row).await?);
        publish(
            &self.ctx,
            "importlistexclusion",
            ResourceAction::Created,
            None,
        );
        Ok(saved)
    }

    pub async fn update(&self, exclusion: &ImportListExclusion) -> SettingsResult<()> {
        self.repo.update(&to_row(exclusion)).await?;
        publish(
            &self.ctx,
            "importlistexclusion",
            ResourceAction::Updated,
            None,
        );
        Ok(())
    }

    pub async fn delete(&self, id: ImportListExclusionId) -> SettingsResult<()> {
        self.repo.delete(id.0).await?;
        publish(
            &self.ctx,
            "importlistexclusion",
            ResourceAction::Deleted,
            None,
        );
        Ok(())
    }

    pub async fn delete_many(&self, ids: &[ImportListExclusionId]) -> SettingsResult<()> {
        let ids: Vec<i32> = ids.iter().map(|i| i.0).collect();
        self.repo.delete_many(&ids).await?;
        publish(
            &self.ctx,
            "importlistexclusion",
            ResourceAction::Deleted,
            None,
        );
        Ok(())
    }
}
