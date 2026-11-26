//! `CustomFormats/CustomFormat.cs` (table `CustomFormats`).

use serde::{Deserialize, Serialize};

use crate::custom_formats::Specification;
use crate::ids::CustomFormatId;

/// A custom format definition. Matching logic lives in
/// [`crate::custom_formats`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomFormat {
    pub id: CustomFormatId,
    pub name: String,
    pub include_custom_format_when_renaming: bool,
    pub specifications: Vec<Specification>,
}

impl std::fmt::Display for CustomFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}
