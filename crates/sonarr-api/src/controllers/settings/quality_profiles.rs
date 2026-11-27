//! `Profiles/Quality/QualityProfileController.cs` (+ `QualityCutoffValidator`,
//! `QualityItemsValidator`) and `QualityProfileSchemaController.cs`.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use sonarr_core::ids::{CustomFormatId, QualityProfileId};
use sonarr_core::models::{QualityProfile, QualityProfileQualityItem};
use sonarr_core::services::settings::{CustomFormatService, QualityProfileService};
use sonarr_core::Quality;

use super::{accepted, created, empty_ok, get_error, put_id, service_error, Validation};
use crate::error::ApiResult;
use crate::extract::{validate_id, ApiJsonBody, IdPath};
use crate::json::ApiJson;
use crate::resources::mappers::{quality_profile_from_resource, quality_profile_resource};
use crate::resources::{QualityProfileQualityItemResource, QualityProfileResource};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/qualityprofile", get(list).post(create))
        .route("/qualityprofile/schema", get(schema))
        .route(
            "/qualityprofile/{id}",
            get(get_by_id).put(update).delete(delete),
        )
}

async fn format_names(state: &AppState) -> ApiResult<BTreeMap<CustomFormatId, String>> {
    Ok(CustomFormatService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?
        .into_iter()
        .map(|f| (f.id, f.name))
        .collect())
}

async fn to_resources(
    state: &AppState,
    profiles: &[QualityProfile],
) -> ApiResult<Vec<QualityProfileResource>> {
    let names = format_names(state).await?;
    Ok(profiles
        .iter()
        .map(|p| quality_profile_resource(p, |id| names.get(&id).cloned()))
        .collect())
}

async fn resource_for(state: &AppState, id: i32) -> ApiResult<QualityProfileResource> {
    let profile = QualityProfileService::new(state.core()?)
        .get(QualityProfileId::new(id))
        .await
        .map_err(get_error)?;
    Ok(to_resources(state, &[profile]).await?.remove(0))
}

async fn list(State(state): State<AppState>) -> ApiResult<ApiJson<Vec<QualityProfileResource>>> {
    let all = QualityProfileService::new(state.core()?)
        .all()
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(to_resources(&state, &all).await?))
}

async fn get_by_id(
    State(state): State<AppState>,
    IdPath(id): IdPath,
) -> ApiResult<ApiJson<QualityProfileResource>> {
    Ok(ApiJson::typed(resource_for(&state, id).await?))
}

/// `GET /qualityprofile/schema`: the default profile with an empty name.
async fn schema(State(state): State<AppState>) -> ApiResult<ApiJson<QualityProfileResource>> {
    let profile = QualityProfileService::new(state.core()?)
        .default_profile("", None, &[])
        .await
        .map_err(service_error)?;
    Ok(ApiJson::ok(
        to_resources(&state, &[profile]).await?.remove(0),
    ))
}

fn item_quality_ids(item: &QualityProfileQualityItemResource) -> Vec<Option<i32>> {
    if item.id > 0 {
        item.items
            .iter()
            .flatten()
            .map(|q| q.quality.as_ref().map(|q| q.id))
            .collect()
    } else {
        vec![item.quality.as_ref().map(|q| q.id)]
    }
}

/// `QualityItemsValidator.ValidItems` (every rule reports on `Items`).
fn validate_items(items: Option<&Vec<QualityProfileQualityItemResource>>, v: &mut Validation) {
    let mut fail = |message: &str, code: &str| {
        v.fail("Items", message, code, serde_json::Value::Null);
    };
    let Some(items) = items else {
        fail("'Items' must not be empty.", "NotEmptyValidator");
        for (m, c) in [
            (
                "Must contain at least one allowed quality",
                "AllowedValidator`1",
            ),
            (
                "Individual qualities should not be named",
                "QualityNameValidator`1",
            ),
            (
                "Groups must contain multiple qualities",
                "GroupItemValidator`1",
            ),
            ("Groups must have an ID", "ItemGroupIdValidator`1"),
            ("Groups must have a unique ID", "UniqueIdValidator`1"),
            (
                "Qualities can only be used once",
                "UniqueQualityIdValidator`1",
            ),
            ("Must contain all qualities", "AllQualitiesValidator`1"),
            ("Groups must have a name", "ItemGroupNameValidator`1"),
        ] {
            fail(m, c);
        }
        return;
    };
    let named = |i: &QualityProfileQualityItemResource| {
        i.name.as_deref().is_some_and(|n| !n.trim().is_empty())
    };
    if items.is_empty() {
        fail("'Items' must not be empty.", "NotEmptyValidator");
    }
    if !items.iter().any(|i| i.allowed) {
        fail(
            "Must contain at least one allowed quality",
            "AllowedValidator`1",
        );
    }
    if items.iter().any(|i| named(i) && i.quality.is_some()) {
        fail(
            "Individual qualities should not be named",
            "QualityNameValidator`1",
        );
    }
    if items
        .iter()
        .any(|i| named(i) && i.items.as_ref().map_or(0, Vec::len) <= 1)
    {
        fail(
            "Groups must contain multiple qualities",
            "GroupItemValidator`1",
        );
    }
    if items.iter().any(|i| i.quality.is_none() && i.id == 0) {
        fail("Groups must have an ID", "ItemGroupIdValidator`1");
    }
    let mut group_ids = HashSet::new();
    if !items
        .iter()
        .filter(|i| i.id > 0)
        .all(|i| group_ids.insert(i.id))
    {
        fail("Groups must have a unique ID", "UniqueIdValidator`1");
    }
    let mut seen = HashSet::new();
    let mut unique = true;
    for id in items.iter().flat_map(item_quality_ids) {
        if !seen.insert(id) {
            unique = false;
        }
    }
    if !unique {
        fail(
            "Qualities can only be used once",
            "UniqueQualityIdValidator`1",
        );
    }
    if !Quality::all().iter().all(|q| seen.contains(&Some(q.id))) {
        fail("Must contain all qualities", "AllQualitiesValidator`1");
    }
    if items.iter().any(|i| i.quality.is_none() && !named(i)) {
        fail("Groups must have a name", "ItemGroupNameValidator`1");
    }
}

/// The controller's `SharedValidator`.
async fn validate(
    state: &AppState,
    r: &QualityProfileResource,
    v: &mut Validation,
) -> ApiResult<()> {
    v.not_empty_str("Name", "Name", r.name.as_deref());
    v.at_least(
        "MinUpgradeFormatScore",
        "Min Upgrade Format Score",
        r.min_upgrade_format_score.into(),
        1,
    );

    let cutoff_ok = r.items.as_ref().is_some_and(|items| {
        let matches: Vec<_> = items
            .iter()
            .filter(|i| {
                (i.quality.is_none() && i.id == r.cutoff)
                    || i.quality.as_ref().is_some_and(|q| q.id == r.cutoff)
            })
            .collect();
        matches.len() == 1 && matches[0].allowed
    });
    if !cutoff_ok {
        v.fail(
            "Cutoff",
            "Cutoff must be an allowed quality or group",
            "ValidCutoffValidator`1",
            r.cutoff,
        );
    }
    validate_items(r.items.as_ref(), v);

    let format_ids: HashSet<i32> = r.format_items.iter().flatten().map(|f| f.format).collect();
    let all = format_names(state).await?;
    if all.keys().any(|id| !format_ids.contains(&id.get())) {
        v.fail(
            "FormatItems",
            "All Custom Formats and no extra ones need to be present inside your Profile! Try refreshing your browser.",
            "PredicateValidator",
            serde_json::Value::Null,
        );
    }

    let scores: Vec<i32> = r.format_items.iter().flatten().map(|f| f.score).collect();
    let positive: i64 = scores
        .iter()
        .filter(|s| **s > 0)
        .map(|s| i64::from(*s))
        .sum();
    let min = i64::from(r.min_format_score);
    if positive < min && scores.iter().max().is_none_or(|m| i64::from(*m) < min) {
        v.custom("Minimum Custom Format Score can never be satisfied");
    }
    Ok(())
}

/// Sizes of an item: `(min, max, preferred)`.
type Sizes = (Option<f64>, Option<f64>, Option<f64>);

/// Item sizes keyed by `(group id, quality id)`.
fn collect_sizes(items: &[QualityProfileQualityItem], out: &mut HashMap<(i32, i32), Sizes>) {
    for i in items {
        let key = (i.id, i.quality.map_or(0, |q| q.id));
        out.insert(key, (i.min_size, i.max_size, i.preferred_size));
        collect_sizes(&i.items, out);
    }
}

fn apply_sizes(items: &mut [QualityProfileQualityItem], sizes: &HashMap<(i32, i32), Sizes>) {
    for i in items {
        if i.min_size.is_none() && i.max_size.is_none() && i.preferred_size.is_none() {
            let key = (i.id, i.quality.map_or(0, |q| q.id));
            if let Some((min, max, preferred)) = sizes.get(&key) {
                i.min_size = *min;
                i.max_size = *max;
                i.preferred_size = *preferred;
            }
        }
        apply_sizes(&mut i.items, sizes);
    }
}

/// The resource leaves out the per-item sizes (v4 has none), so a PUT or
/// POST from a v4 client carries none either: keep the sizes of
/// `reference` (the stored profile, or the default profile for a new one)
/// for items that come without any.
fn keep_sizes(model: &mut QualityProfile, reference: &QualityProfile) {
    let mut sizes = HashMap::new();
    collect_sizes(&reference.items, &mut sizes);
    apply_sizes(&mut model.items, &sizes);
}

async fn create(
    State(state): State<AppState>,
    ApiJsonBody(r): ApiJsonBody<QualityProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    let mut model = quality_profile_from_resource(&r)?;
    let service = QualityProfileService::new(state.core()?);
    let reference = service
        .default_profile("", None, &[])
        .await
        .map_err(service_error)?;
    keep_sizes(&mut model, &reference);
    let saved = service.add(&model).await.map_err(service_error)?;
    let id = saved.id.get();
    Ok(created(
        "qualityprofile",
        id,
        resource_for(&state, id).await?,
    ))
}

async fn update(
    State(state): State<AppState>,
    IdPath(id): IdPath,
    ApiJsonBody(mut r): ApiJsonBody<QualityProfileResource>,
) -> ApiResult<Response> {
    let mut v = Validation::new();
    put_id(&mut r.id, id, &mut v);
    validate(&state, &r, &mut v).await?;
    v.finish()?;
    validate_id(id)?;
    let mut model = quality_profile_from_resource(&r)?;
    let service = QualityProfileService::new(state.core()?);
    let stored = service
        .get(QualityProfileId::new(id))
        .await
        .map_err(get_error)?;
    keep_sizes(&mut model, &stored);
    service.update(&model).await.map_err(service_error)?;
    Ok(accepted(
        "qualityprofile",
        r.id,
        resource_for(&state, r.id).await?,
    ))
}

async fn delete(State(state): State<AppState>, IdPath(id): IdPath) -> ApiResult<Response> {
    validate_id(id)?;
    QualityProfileService::new(state.core()?)
        .delete(QualityProfileId::new(id))
        .await
        .map_err(service_error)?;
    Ok(empty_ok())
}
