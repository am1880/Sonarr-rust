//! `Qualities/QualityDefinition.cs` (table `QualityDefinitions`).

use serde::{Deserialize, Serialize};
use sonarr_parser::Quality;

use crate::ids::QualityDefinitionId;

/// Size limits and weight for a quality.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityDefinition {
    pub id: QualityDefinitionId,
    pub quality: Quality,
    pub title: String,
    pub group_name: Option<String>,
    pub weight: i32,
    /// MB per minute.
    pub min_size: Option<f64>,
    /// MB per minute; `None` means unlimited.
    pub max_size: Option<f64>,
    /// MB per minute.
    pub preferred_size: Option<f64>,
}

impl QualityDefinition {
    /// A definition for `quality` titled with its name.
    pub fn new(quality: Quality) -> Self {
        Self {
            quality,
            title: quality.name.to_string(),
            ..Default::default()
        }
    }
}
