//! `CustomFilters/CustomFilterService.cs` over `CustomFilters`.

use sonarr_db::repositories::profiles::{CustomFilterRepository, CustomFilterRow};

use super::{publish, SettingsError, SettingsResult};
use crate::app::{AppContext, ResourceAction};

/// Id of a `CustomFilters` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CustomFilterId(pub i32);

/// A saved UI filter. `filters` is the frontend's filter list (JSON
/// objects), stored as JSON text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomFilter {
    pub id: CustomFilterId,
    pub filter_type: String,
    pub label: String,
    pub filters: Vec<serde_json::Map<String, serde_json::Value>>,
}

fn to_model(row: CustomFilterRow) -> CustomFilter {
    CustomFilter {
        id: CustomFilterId(row.id),
        filter_type: row.filter_type,
        label: row.label,
        // Upstream `STJson.Deserialize`; unreadable text reads as no filters.
        filters: serde_json::from_str(&row.filters).unwrap_or_default(),
    }
}

fn to_row(f: &CustomFilter) -> SettingsResult<CustomFilterRow> {
    Ok(CustomFilterRow {
        id: f.id.0,
        filter_type: f.filter_type.clone(),
        label: f.label.clone(),
        filters: serde_json::to_string(&f.filters)
            .map_err(|e| SettingsError::Invalid(format!("invalid filters: {e}")))?,
    })
}

/// Upstream `CustomFilterService`.
#[derive(Debug, Clone)]
pub struct CustomFilterService {
    ctx: AppContext,
    repo: CustomFilterRepository,
}

impl CustomFilterService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            ctx: ctx.clone(),
            repo: CustomFilterRepository::new(ctx.main_db().pool()),
        }
    }

    pub async fn all(&self) -> SettingsResult<Vec<CustomFilter>> {
        Ok(self.repo.all().await?.into_iter().map(to_model).collect())
    }

    pub async fn get(&self, id: CustomFilterId) -> SettingsResult<CustomFilter> {
        Ok(to_model(self.repo.get(id.0).await?))
    }

    pub async fn add(&self, filter: &CustomFilter) -> SettingsResult<CustomFilter> {
        let mut row = to_row(filter)?;
        row.id = 0;
        let saved = to_model(self.repo.insert(row).await?);
        publish(&self.ctx, "customfilter", ResourceAction::Created, None);
        Ok(saved)
    }

    pub async fn update(&self, filter: &CustomFilter) -> SettingsResult<()> {
        self.repo.update(&to_row(filter)?).await?;
        publish(&self.ctx, "customfilter", ResourceAction::Updated, None);
        Ok(())
    }

    pub async fn delete(&self, id: CustomFilterId) -> SettingsResult<()> {
        self.repo.delete(id.0).await?;
        publish(&self.ctx, "customfilter", ResourceAction::Deleted, None);
        Ok(())
    }
}
