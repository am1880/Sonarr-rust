//! Default quality definitions (upstream `Quality.DefaultQualityDefinitions`
//! in `NzbDrone.Core/Qualities/Quality.cs`, `QualityDefinition.cs` and
//! `QualityDefinitionLimits.cs`).
//!
//! Sizes are in megabytes per minute of runtime, as upstream.

use super::types::Quality;

/// Lower bound for definition sizes (`QualityDefinitionLimits.Min`).
pub const QUALITY_DEFINITION_LIMIT_MIN: i32 = 0;
/// Upper bound for definition sizes (`QualityDefinitionLimits.Max`).
pub const QUALITY_DEFINITION_LIMIT_MAX: i32 = 1000;

/// A quality definition (`QualityDefinition.cs`) without its database id.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityDefinition {
    pub quality: Quality,
    pub title: String,
    pub group_name: Option<String>,
    pub weight: i32,
    pub min_size: Option<f64>,
    pub max_size: Option<f64>,
    pub preferred_size: Option<f64>,
}

impl QualityDefinition {
    /// A definition whose title is the quality's name, other fields empty
    /// (upstream `new QualityDefinition(quality)`).
    pub fn new(quality: Quality) -> Self {
        Self {
            quality,
            title: quality.name.to_owned(),
            group_name: None,
            weight: 0,
            min_size: None,
            max_size: None,
            preferred_size: None,
        }
    }
}

/// One of upstream's built-in default quality definitions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DefaultQualityDefinition {
    pub quality: Quality,
    pub group_name: Option<&'static str>,
    pub weight: i32,
    pub min_size: f64,
    pub max_size: Option<f64>,
    pub preferred_size: f64,
}

impl DefaultQualityDefinition {
    const fn new(
        quality: Quality,
        weight: i32,
        min_size: f64,
        max_size: Option<f64>,
        group_name: Option<&'static str>,
    ) -> Self {
        Self {
            quality,
            group_name,
            weight,
            min_size,
            max_size,
            preferred_size: 95.0,
        }
    }

    /// The default title: the quality's name.
    pub fn title(&self) -> &'static str {
        self.quality.name
    }
}

impl From<&DefaultQualityDefinition> for QualityDefinition {
    fn from(d: &DefaultQualityDefinition) -> Self {
        Self {
            quality: d.quality,
            title: d.quality.name.to_owned(),
            group_name: d.group_name.map(str::to_owned),
            weight: d.weight,
            min_size: Some(d.min_size),
            max_size: d.max_size,
            preferred_size: Some(d.preferred_size),
        }
    }
}

const fn def(
    quality: Quality,
    weight: i32,
    min: f64,
    max: Option<f64>,
) -> DefaultQualityDefinition {
    DefaultQualityDefinition::new(quality, weight, min, max, None)
}

const fn grouped(
    quality: Quality,
    weight: i32,
    min: f64,
    max: Option<f64>,
    group: &'static str,
) -> DefaultQualityDefinition {
    DefaultQualityDefinition::new(quality, weight, min, max, Some(group))
}

/// Upstream's `Quality.DefaultQualityDefinitions`, in declaration order.
pub const DEFAULT_QUALITY_DEFINITIONS: [DefaultQualityDefinition; 22] = [
    def(Quality::UNKNOWN, 1, 1.0, Some(199.9)),
    def(Quality::SDTV, 2, 2.0, Some(100.0)),
    grouped(Quality::WEBRIP_480P, 3, 2.0, Some(100.0), "WEB 480p"),
    grouped(Quality::WEBDL_480P, 3, 2.0, Some(100.0), "WEB 480p"),
    def(Quality::DVD, 4, 2.0, Some(100.0)),
    def(Quality::BLURAY_480P, 5, 2.0, Some(100.0)),
    def(Quality::BLURAY_576P, 6, 2.0, Some(100.0)),
    def(Quality::HDTV_720P, 7, 3.0, Some(125.0)),
    def(Quality::HDTV_1080P, 8, 4.0, Some(125.0)),
    def(Quality::RAWHD, 9, 4.0, None),
    grouped(Quality::WEBRIP_720P, 10, 3.0, Some(130.0), "WEB 720p"),
    grouped(Quality::WEBDL_720P, 10, 3.0, Some(130.0), "WEB 720p"),
    def(Quality::BLURAY_720P, 11, 4.0, Some(130.0)),
    grouped(Quality::WEBRIP_1080P, 12, 4.0, Some(130.0), "WEB 1080p"),
    grouped(Quality::WEBDL_1080P, 12, 4.0, Some(130.0), "WEB 1080p"),
    def(Quality::BLURAY_1080P, 13, 4.0, Some(155.0)),
    def(Quality::BLURAY_1080P_REMUX, 14, 35.0, None),
    def(Quality::HDTV_2160P, 15, 35.0, Some(199.9)),
    grouped(Quality::WEBRIP_2160P, 16, 35.0, None, "WEB 2160p"),
    grouped(Quality::WEBDL_2160P, 16, 35.0, None, "WEB 2160p"),
    def(Quality::BLURAY_2160P, 17, 35.0, None),
    def(Quality::BLURAY_2160P_REMUX, 18, 35.0, None),
];

/// The default definitions as owned [`QualityDefinition`]s.
pub fn default_quality_definitions() -> Vec<QualityDefinition> {
    DEFAULT_QUALITY_DEFINITIONS
        .iter()
        .map(QualityDefinition::from)
        .collect()
}

/// The default definition for a quality.
pub fn default_quality_definition(quality: Quality) -> Option<&'static DefaultQualityDefinition> {
    DEFAULT_QUALITY_DEFINITIONS
        .iter()
        .find(|d| d.quality == quality)
}

/// The default weight of a quality (higher is better), or 0 if unknown.
pub fn default_weight(quality: Quality) -> i32 {
    default_quality_definition(quality).map_or(0, |d| d.weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quality_has_exactly_one_default_definition() {
        for q in Quality::all() {
            let count = DEFAULT_QUALITY_DEFINITIONS
                .iter()
                .filter(|d| d.quality == *q)
                .count();
            assert_eq!(count, 1, "{q}");
        }
    }

    #[test]
    fn defaults_match_upstream_samples() {
        let remux = default_quality_definition(Quality::BLURAY_2160P_REMUX).unwrap();
        assert_eq!(remux.weight, 18);
        assert_eq!(remux.max_size, None);
        assert_eq!(default_weight(Quality::WEBDL_720P), 10);
        let owned = default_quality_definitions();
        assert_eq!(owned[2].title, "WEBRip-480p");
        assert_eq!(owned[2].group_name.as_deref(), Some("WEB 480p"));
        assert_eq!(owned[0].max_size, Some(199.9));
        assert_eq!(owned[0].preferred_size, Some(95.0));
        assert_eq!(QualityDefinition::new(Quality::DVD).title, "DVD");
    }
}
