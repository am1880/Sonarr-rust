//! The generic provider factory (upstream `ProviderFactory<TProvider,
//! TProviderDefinition>` and the shared parts of the per-type factories).

use std::marker::PhantomData;

use serde_json::Value;
use sonarr_db::repositories::profiles::ConfigRepository;
use sonarr_db::repositories::providers::Repository;

use super::catalog::ImplementationInfo;
use super::fields::{self, ProviderField, SubmittedField};
use super::kinds::{implementation_info, ProviderKind};
use super::{has_errors, ProviderDefinition, ProviderError, ProviderFailure, ProviderResult};
use crate::app::AppContext;

/// What provider construction needs besides the definition: the context
/// and the instance name from `config.xml` (notifications put it in their
/// messages).
#[derive(Debug, Clone)]
pub struct ProviderEnvironment {
    pub ctx: AppContext,
    pub instance_name: String,
}

impl ProviderEnvironment {
    /// The notification crate's context: instance name plus
    /// `applicationurl` and `plexclientidentifier` from the `Config` table.
    pub async fn notify_context(&self) -> ProviderResult<sonarr_notify::AppContext> {
        let config = ConfigRepository::new(self.ctx.main_db().pool());
        let application_url = config
            .get_value("applicationurl")
            .await?
            .unwrap_or_default();
        let plex_client_identifier = config
            .get_value("plexclientidentifier")
            .await?
            .unwrap_or_default();
        Ok(sonarr_notify::AppContext {
            instance_name: if self.instance_name.is_empty() {
                "Sonarr".to_string()
            } else {
                self.instance_name.clone()
            },
            application_url,
            plex_client_identifier,
        })
    }
}

/// A schema template: the implementation, its default definition and its
/// presets.
pub type DefaultDefinition<X> = (
    ImplementationInfo,
    ProviderDefinition<X>,
    Vec<ProviderDefinition<X>>,
);

/// Upstream `ProviderTestAllResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestAllResult {
    pub id: i32,
    pub validation_failures: Vec<ProviderFailure>,
}

impl TestAllResult {
    pub fn is_valid(&self) -> bool {
        self.validation_failures.is_empty()
    }
}

/// Definitions CRUD, templates, validation and tests for provider kind `K`.
pub struct ProviderService<K: ProviderKind> {
    env: ProviderEnvironment,
    repo: Repository<K::Row>,
    _kind: PhantomData<fn() -> K>,
}

impl<K: ProviderKind> ProviderService<K> {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            env: ProviderEnvironment {
                ctx: ctx.clone(),
                instance_name: String::new(),
            },
            repo: Repository::new(ctx.main_db().pool()),
            _kind: PhantomData,
        }
    }

    /// Sets the instance name (`config.xml` `InstanceName`).
    pub fn with_instance_name(mut self, instance_name: impl Into<String>) -> Self {
        self.env.instance_name = instance_name.into();
        self
    }

    pub fn env(&self) -> &ProviderEnvironment {
        &self.env
    }

    pub fn ctx(&self) -> &AppContext {
        &self.env.ctx
    }

    // ---- catalogue -------------------------------------------------------

    /// Every implementation of this kind.
    pub fn implementations(&self) -> Vec<ImplementationInfo> {
        K::implementations()
    }

    /// The implementation of `definition` (upstream
    /// `SetProviderCharacteristics`); `None` when it is unknown.
    pub fn implementation_info(&self, implementation: &str) -> Option<ImplementationInfo> {
        implementation_info::<K>(implementation)
    }

    /// The settings fields of `definition` with its values, secrets masked
    /// (upstream `SchemaBuilder.ToSchema(definition.Settings)`).
    pub fn fields(&self, definition: &ProviderDefinition<K::Extra>) -> Vec<ProviderField> {
        fields::with_values(K::schema(&definition.implementation), &definition.settings)
    }

    /// Upstream `GetDefaultDefinitions` (one schema template per
    /// implementation, ordered by implementation name) with each one's
    /// presets.
    pub fn default_definitions(&self) -> Vec<DefaultDefinition<K::Extra>> {
        let mut infos = K::implementations();
        // `OrderBy(p => p.ImplementationName)` uses .NET's culture-aware
        // comparer, which ignores case at the first level ("ntfy.sh"
        // between "Notifiarr" and "Plex", "qBittorrent" before "rTorrent").
        infos.sort_by_cached_key(|info| info.name.to_lowercase());
        infos
            .into_iter()
            .map(|info| {
                let template = K::default_definition(&info);
                let presets = K::presets(&info);
                (info, template, presets)
            })
            .collect()
    }

    /// Settings built from submitted fields (upstream
    /// `SchemaBuilder.ReadFromSchema`): the implementation's defaults
    /// overwritten with each schema field; `********` keeps the value in
    /// `existing`.
    pub fn read_settings(
        &self,
        implementation: &str,
        submitted: &[SubmittedField],
        existing: Option<&ProviderDefinition<K::Extra>>,
    ) -> Value {
        let schema = K::schema(implementation);
        let defaults = K::default_settings(implementation);
        // Secrets are only carried over from a definition of the same
        // implementation.
        let existing = existing
            .filter(|e| e.implementation.eq_ignore_ascii_case(implementation))
            .map(|e| &e.settings);
        fields::read_from_schema(&schema, defaults.as_ref(), submitted, existing)
    }

    /// Whether saving `updated` over `existing` changes anything (upstream
    /// `UpdateProvider`'s `hasDefinitionChanged`: the definitions compared
    /// as objects, settings memberwise after deserialisation). Settings are
    /// compared as a save would rebuild them, so a row upstream wrote
    /// (nulls omitted, computed `isValid`) is unchanged when the user saved
    /// it without edits; an unchanged save is neither tested nor written.
    pub fn has_changed(
        &self,
        updated: &ProviderDefinition<K::Extra>,
        existing: &ProviderDefinition<K::Extra>,
    ) -> bool {
        let same_shell = updated.id == existing.id
            && updated.name == existing.name
            && updated.implementation == existing.implementation
            && updated.config_contract == existing.config_contract
            && updated.tags == existing.tags
            && updated.extra == existing.extra;
        if !same_shell {
            return true;
        }
        if updated.settings == existing.settings {
            return false;
        }
        let schema = K::schema(&updated.implementation);
        let defaults = K::default_settings(&updated.implementation);
        fields::normalized_settings(&schema, defaults.as_ref(), &updated.settings)
            != fields::normalized_settings(&schema, defaults.as_ref(), &existing.settings)
    }

    /// Upstream `ProviderDefinition.Enable`.
    pub fn is_enabled(definition: &ProviderDefinition<K::Extra>) -> bool {
        K::enable(&definition.extra)
    }

    // ---- CRUD ------------------------------------------------------------
    //
    // Rows whose `Implementation` is not known here (a provider upstream
    // has and we do not, or one a newer upstream added) are invisible to
    // every method below: upstream never lists such a row either, because
    // its `RemoveMissingImplementations` deletes it at start-up. We do not
    // delete it (that would lose the user's settings on a swap and on the
    // way back to upstream); we leave the row exactly as stored, never
    // update or delete it, and never hand it to the API, where a save
    // through a schema-less resource would wipe its settings.

    fn is_known(&self, implementation: &str) -> bool {
        implementation_info::<K>(implementation).is_some()
    }

    /// Every definition of a known implementation, by id (upstream `All`
    /// after `RemoveMissingImplementations`).
    pub async fn all(&self) -> ProviderResult<Vec<ProviderDefinition<K::Extra>>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(K::from_row)
            .filter(|d| self.is_known(&d.implementation))
            .collect())
    }

    /// The stored definitions whose implementation is not known here (left
    /// untouched; see the note above).
    pub async fn unknown(&self) -> ProviderResult<Vec<ProviderDefinition<K::Extra>>> {
        Ok(self
            .repo
            .all()
            .await?
            .into_iter()
            .map(K::from_row)
            .filter(|d| !self.is_known(&d.implementation))
            .collect())
    }

    /// Upstream `Find`; `None` for a row of an unknown implementation.
    pub async fn find(&self, id: i32) -> ProviderResult<Option<ProviderDefinition<K::Extra>>> {
        Ok(self
            .repo
            .find(id)
            .await?
            .map(K::from_row)
            .filter(|d| self.is_known(&d.implementation)))
    }

    /// Upstream `Get`: [`ProviderError::NotFound`] if missing.
    pub async fn get(&self, id: i32) -> ProviderResult<ProviderDefinition<K::Extra>> {
        self.find(id).await?.ok_or(ProviderError::NotFound {
            kind: K::DISPLAY,
            id,
        })
    }

    /// Upstream `Get(ids)`: every id must exist.
    pub async fn get_many(&self, ids: &[i32]) -> ProviderResult<Vec<ProviderDefinition<K::Extra>>> {
        let definitions: Vec<_> = self
            .repo
            .find_many(ids)
            .await?
            .into_iter()
            .map(K::from_row)
            .filter(|d| self.is_known(&d.implementation))
            .collect();
        if let Some(missing) = ids
            .iter()
            .find(|id| !definitions.iter().any(|d| d.id == **id))
        {
            return Err(ProviderError::NotFound {
                kind: K::DISPLAY,
                id: *missing,
            });
        }
        Ok(definitions)
    }

    /// Upstream `Exists`.
    pub async fn exists(&self, id: i32) -> ProviderResult<bool> {
        Ok(self.find(id).await?.is_some())
    }

    /// The ids in `ids` that belong to a stored row of an unknown
    /// implementation (which must not be deleted).
    async fn unknown_ids(&self, ids: &[i32]) -> ProviderResult<Vec<i32>> {
        Ok(self
            .repo
            .find_many(ids)
            .await?
            .into_iter()
            .map(K::from_row)
            .filter(|d| !self.is_known(&d.implementation))
            .map(|d| d.id)
            .collect())
    }

    /// Upstream `Create`: inserts and returns the definition with its id.
    pub async fn create(
        &self,
        mut definition: ProviderDefinition<K::Extra>,
    ) -> ProviderResult<ProviderDefinition<K::Extra>> {
        definition.id = 0;
        let mut row = K::to_row(&definition);
        definition.id = self.repo.insert(&mut row).await?;
        Ok(definition)
    }

    /// Upstream `Update`. A row stored for an unknown implementation is
    /// never overwritten.
    pub async fn update(&self, definition: &ProviderDefinition<K::Extra>) -> ProviderResult<()> {
        self.update_many(std::slice::from_ref(definition)).await
    }

    /// Upstream `Update(definitions)`.
    pub async fn update_many(
        &self,
        definitions: &[ProviderDefinition<K::Extra>],
    ) -> ProviderResult<()> {
        let ids: Vec<i32> = definitions.iter().map(|d| d.id).collect();
        let unknown = self.unknown_ids(&ids).await?;
        if let Some(d) = definitions
            .iter()
            .find(|d| unknown.contains(&d.id) || !self.is_known(&d.implementation))
        {
            return Err(ProviderError::UnknownImplementation {
                kind: K::DISPLAY,
                implementation: d.implementation.clone(),
            });
        }
        let rows: Vec<K::Row> = definitions.iter().map(K::to_row).collect();
        self.repo.update_many(&rows).await?;
        for d in definitions {
            K::invalidate(&self.env, d.id);
        }
        Ok(())
    }

    /// Upstream `Delete`, plus its status row and cached instance. A row
    /// stored for an unknown implementation is left in place.
    pub async fn delete(&self, id: i32) -> ProviderResult<()> {
        self.delete_many(&[id]).await
    }

    /// Upstream `Delete(ids)`.
    pub async fn delete_many(&self, ids: &[i32]) -> ProviderResult<()> {
        let unknown = self.unknown_ids(ids).await?;
        let ids: Vec<i32> = ids
            .iter()
            .copied()
            .filter(|id| !unknown.contains(id))
            .collect();
        if !unknown.is_empty() {
            tracing::warn!(
                "Not deleting {} definition(s) {:?} of an implementation this version does not know",
                K::DISPLAY,
                unknown
            );
        }
        if ids.is_empty() {
            return Ok(());
        }
        self.repo.delete_many(&ids).await?;
        for id in &ids {
            K::on_deleted(&self.env, *id).await?;
        }
        Ok(())
    }

    /// Upstream `AllForTag`.
    pub async fn all_for_tag(
        &self,
        tag_id: i32,
    ) -> ProviderResult<Vec<ProviderDefinition<K::Extra>>> {
        Ok(self
            .all()
            .await?
            .into_iter()
            .filter(|d| d.tags.contains(&tag_id))
            .collect())
    }

    // ---- validation and tests ------------------------------------------

    /// Upstream `definition.Settings.Validate()`.
    pub async fn validate_settings(
        &self,
        definition: &ProviderDefinition<K::Extra>,
    ) -> Vec<ProviderFailure> {
        if self
            .implementation_info(&definition.implementation)
            .is_none()
        {
            return Vec::new();
        }
        K::validate_settings(&self.env, definition).await
    }

    /// Upstream factory `Test`: runs the provider's test and, for saved
    /// definitions, records success or failure in the status table.
    pub async fn test(
        &self,
        definition: &ProviderDefinition<K::Extra>,
    ) -> ProviderResult<Vec<ProviderFailure>> {
        if self
            .implementation_info(&definition.implementation)
            .is_none()
        {
            return Err(ProviderError::UnknownImplementation {
                kind: K::DISPLAY,
                implementation: definition.implementation.clone(),
            });
        }
        let failures = K::test(&self.env, definition).await?;
        if definition.id > 0 {
            K::record_test_result(&self.env, definition.id, !has_errors(&failures)).await?;
        }
        Ok(failures)
    }

    /// Upstream `ProviderControllerBase.TestAll`: every enabled definition
    /// whose settings are valid, with its settings failures and test
    /// errors.
    pub async fn test_all(&self) -> ProviderResult<Vec<TestAllResult>> {
        let mut results = Vec::new();
        for definition in self.all().await? {
            if !Self::is_enabled(&definition)
                || self
                    .implementation_info(&definition.implementation)
                    .is_none()
            {
                continue;
            }
            let settings = self.validate_settings(&definition).await;
            if has_errors(&settings) {
                continue;
            }
            let mut failures: Vec<ProviderFailure> =
                settings.into_iter().filter(|f| !f.is_warning).collect();
            match self.test(&definition).await {
                Ok(test) => failures.extend(test.into_iter().filter(|f| !f.is_warning)),
                Err(e) => failures.push(ProviderFailure::error("", e.to_string())),
            }
            results.push(TestAllResult {
                id: definition.id,
                validation_failures: failures,
            });
        }
        Ok(results)
    }

    /// Upstream `RequestAction`; `None` for an action the provider does not
    /// know.
    pub async fn request_action(
        &self,
        definition: &ProviderDefinition<K::Extra>,
        action: &str,
        query: &[(String, String)],
    ) -> ProviderResult<Option<Value>> {
        K::request_action(&self.env, definition, action, query).await
    }
}

impl ProviderService<super::MetadataKind> {
    /// Upstream `MetadataFactory.InitializeProviders`: a disabled
    /// definition for every consumer that has none yet.
    pub async fn initialize_defaults(&self) -> ProviderResult<()> {
        let current = self.all().await?;
        for info in super::MetadataKind::implementations() {
            if current
                .iter()
                .any(|c| c.implementation == info.implementation)
            {
                continue;
            }
            let definition = ProviderDefinition {
                name: info.name.clone(),
                implementation: info.implementation.clone(),
                config_contract: info.config_contract.clone(),
                settings: super::MetadataKind::default_settings(&info.implementation)
                    .unwrap_or(Value::Object(Default::default())),
                ..Default::default()
            };
            self.create(definition).await?;
        }
        Ok(())
    }
}
