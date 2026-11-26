//! Custom formats: specification types and matching, to be ported from
//! upstream `NzbDrone.Core/CustomFormats` (`CustomFormatCalculationService`,
//! `Specifications/*`, `CustomFormatInput`).
//!
//! Owner: the custom-formats module. [`Specification`] is a placeholder the
//! owner may replace (e.g. with a typed enum) as long as it stays usable as
//! `crate::models::CustomFormat::specifications` and keeps upstream's stored
//! JSON shape.

use serde::{Deserialize, Serialize};

/// One custom format specification, in upstream's stored form: the
/// `SpecificationWrapper` `{"type": "<SpecificationClassName>", "body": {...}}`
/// written by `CustomFormatSpecificationListConverter`.
///
/// Placeholder: the body is kept as raw JSON until typed specifications are
/// implemented.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Specification {
    /// Upstream class name, e.g. `"ReleaseTitleSpecification"`.
    #[serde(rename = "type")]
    pub type_name: String,
    /// The specification's camelCase JSON body (`name`, `negate`,
    /// `required`, `value`, ...).
    pub body: serde_json::Value,
}
