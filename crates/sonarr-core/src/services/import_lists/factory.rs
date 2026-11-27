//! Upstream `ImportListFactory` specifics on top of the generic provider
//! service: live instances, `AutomaticAddEnabled`, blocked lists and
//! storing renewed tokens.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use sonarr_db::repositories::profiles::ConfigRepository;
use sonarr_db::repositories::providers::ImportListRepository;

use super::model::{ImportListError, ImportListType};
use super::provider::{self, endpoints, ImportList, ImportListDef, ListEnv};
use crate::app::AppContext;
use crate::services::providers::{
    ImportListDefinition, ImportListKind, ImportListService, ProviderError, ProviderFailure,
    ProviderKind, ProviderResult, ProviderStatusService,
};

/// A configured import list with its live instance.
#[derive(Clone)]
pub struct LiveImportList {
    pub definition: ImportListDefinition,
    pub def: &'static ImportListDef,
    pub list: Arc<dyn ImportList>,
}

impl std::fmt::Debug for LiveImportList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveImportList")
            .field("id", &self.definition.id)
            .field("name", &self.definition.name)
            .field("implementation", &self.def.implementation)
            .finish_non_exhaustive()
    }
}

impl LiveImportList {
    pub fn list_type(&self) -> ImportListType {
        self.def.list_type
    }
}

/// Upstream `ConfigService.PlexClientIdentifier`: created on first use.
pub async fn plex_client_identifier(ctx: &AppContext) -> ProviderResult<String> {
    let config = ConfigRepository::new(ctx.main_db().pool());
    if let Some(current) = config
        .get_value("plexclientidentifier")
        .await?
        .filter(|v| !v.trim().is_empty())
    {
        return Ok(current);
    }
    let id = uuid::Uuid::new_v4().to_string();
    config.upsert_value("plexclientidentifier", &id).await?;
    Ok(id)
}

/// What a list of `definition` is built with.
pub async fn list_env(
    ctx: &AppContext,
    definition: &ImportListDefinition,
) -> ProviderResult<ListEnv> {
    Ok(ListEnv {
        http: ctx.http().clone(),
        endpoints: endpoints(ctx),
        plex_client_identifier: plex_client_identifier(ctx).await?,
        services: ctx.cloud_urls().services.clone(),
        definition_id: definition.id,
        definition_name: definition.name.clone(),
    })
}

pub(crate) fn list_error(e: ImportListError) -> ProviderError {
    match e {
        ImportListError::Validation(failures) => ProviderError::Invalid(
            failures
                .iter()
                .map(|f| f.error_message.clone())
                .collect::<Vec<_>>()
                .join("; "),
        ),
        ImportListError::BadRequest(m) => ProviderError::Invalid(m),
        other => ProviderError::Unavailable(other.to_string()),
    }
}

/// Builds the live instance of `definition`.
pub async fn instance(
    ctx: &AppContext,
    definition: &ImportListDefinition,
) -> ProviderResult<(&'static ImportListDef, Arc<dyn ImportList>)> {
    let def = provider::find(&definition.implementation).ok_or_else(|| {
        ProviderError::UnknownImplementation {
            kind: ImportListKind::DISPLAY,
            implementation: definition.implementation.clone(),
        }
    })?;
    let env = list_env(ctx, definition).await?;
    let list = (def.build)(env, &definition.settings).map_err(list_error)?;
    Ok((def, list))
}

/// Validation of a settings document without building the environment
/// (no I/O).
pub fn validate_settings(definition: &ImportListDefinition) -> Vec<ProviderFailure> {
    let Some(def) = provider::find(&definition.implementation) else {
        return Vec::new();
    };
    let env = ListEnv {
        http: reqwest::Client::new(),
        endpoints: Arc::new(Default::default()),
        plex_client_identifier: String::new(),
        services: reqwest::Url::parse("https://services.sonarr.tv/v1/")
            .unwrap_or_else(|_| unreachable!("constant URL")),
        definition_id: definition.id,
        definition_name: definition.name.clone(),
    };
    match (def.build)(env, &definition.settings) {
        Ok(list) => list.validate(),
        Err(e) => vec![ProviderFailure::error("", e.to_string())],
    }
}

impl ImportListService {
    /// Upstream `GetInstance(definition)`.
    pub async fn instance(
        &self,
        definition: &ImportListDefinition,
    ) -> ProviderResult<LiveImportList> {
        let (def, list) = instance(self.ctx(), definition).await?;
        Ok(LiveImportList {
            definition: definition.clone(),
            def,
            list,
        })
    }

    /// Upstream `AutomaticAddEnabled(filterBlockedImportLists)`: lists with
    /// automatic add on and valid settings, optionally without blocked
    /// ones.
    pub async fn automatic_add_enabled(
        &self,
        filter_blocked: bool,
    ) -> ProviderResult<Vec<LiveImportList>> {
        let blocked: HashMap<i32, Option<chrono::DateTime<chrono::Utc>>> = if filter_blocked {
            ProviderStatusService::import_lists(self.ctx())
                .blocked_providers()
                .await?
                .into_iter()
                .map(|s| (s.provider_id, s.disabled_till))
                .collect()
        } else {
            HashMap::new()
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for d in self.all().await? {
            if !d.extra.enable_automatic_add || !seen.insert(d.id) {
                continue;
            }
            let live = match self.instance(&d).await {
                Ok(live) => live,
                Err(e) => {
                    tracing::debug!(list = %d.name, "skipping import list: {e}");
                    continue;
                }
            };
            if !live.list.validate().is_empty() {
                continue;
            }
            if let Some(till) = blocked.get(&d.id) {
                tracing::debug!(
                    "Temporarily ignoring import list {} till {:?} due to recent failures.",
                    d.name,
                    till
                );
                continue;
            }
            out.push(live);
        }
        Ok(out)
    }

    /// Stores settings a list changed itself (renewed OAuth tokens;
    /// upstream `ImportListRepository.UpdateSettings`).
    pub async fn store_updated_settings(&self, live: &LiveImportList) -> ProviderResult<()> {
        let Some(settings) = live.list.updated_settings() else {
            return Ok(());
        };
        store_settings(self.ctx(), &live.definition, settings).await
    }
}

pub(crate) async fn store_settings(
    ctx: &AppContext,
    definition: &ImportListDefinition,
    settings: Value,
) -> ProviderResult<()> {
    if definition.id <= 0 {
        return Ok(());
    }
    let mut d = definition.clone();
    d.settings = settings;
    let row = <ImportListKind as ProviderKind>::to_row(&d);
    ImportListRepository::new(ctx.main_db().pool())
        .update_settings(&row)
        .await?;
    Ok(())
}
