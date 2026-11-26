//! Quality type definitions ported from upstream `NzbDrone.Core/Qualities`
//! (`Quality.cs`, `QualitySource.cs`, `Revision.cs`, `QualityModel.cs`,
//! `QualityDetectionSource.cs`).
//!
//! These types are shared by the whole workspace; keep ids, names and
//! serialised forms identical to upstream.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Where a quality was sourced from (`QualitySource.cs`).
///
/// Serialised as camelCase strings, matching upstream's embedded-document JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(i32)]
pub enum QualitySource {
    #[default]
    Unknown = 0,
    Television = 1,
    TelevisionRaw = 2,
    Web = 3,
    WebRip = 4,
    #[serde(rename = "dvd")]
    Dvd = 5,
    Bluray = 6,
    BlurayRaw = 7,
}

/// How a part of a [`QualityModel`] was detected (`QualityDetectionSource.cs`).
///
/// Never persisted (upstream marks these `[JsonIgnore]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum QualityDetectionSource {
    #[default]
    Unknown,
    Name,
    Extension,
    MediaInfo,
}

/// A quality (`Quality.cs`).
///
/// Equality and hashing use the id only, as upstream. Serialised as its
/// integer id (upstream `QualityIntConverter`), which is how it appears in
/// the database's embedded JSON documents.
#[derive(Debug, Clone, Copy)]
pub struct Quality {
    pub id: i32,
    pub name: &'static str,
    pub source: QualitySource,
    pub resolution: i32,
}

impl Quality {
    const fn new(id: i32, name: &'static str, source: QualitySource, resolution: i32) -> Self {
        Self {
            id,
            name,
            source,
            resolution,
        }
    }

    pub const UNKNOWN: Quality = Quality::new(0, "Unknown", QualitySource::Unknown, 0);
    pub const SDTV: Quality = Quality::new(1, "SDTV", QualitySource::Television, 480);
    pub const DVD: Quality = Quality::new(2, "DVD", QualitySource::Dvd, 480);
    pub const WEBDL_1080P: Quality = Quality::new(3, "WEBDL-1080p", QualitySource::Web, 1080);
    pub const HDTV_720P: Quality = Quality::new(4, "HDTV-720p", QualitySource::Television, 720);
    pub const WEBDL_720P: Quality = Quality::new(5, "WEBDL-720p", QualitySource::Web, 720);
    pub const BLURAY_720P: Quality = Quality::new(6, "Bluray-720p", QualitySource::Bluray, 720);
    pub const BLURAY_1080P: Quality = Quality::new(7, "Bluray-1080p", QualitySource::Bluray, 1080);
    pub const WEBDL_480P: Quality = Quality::new(8, "WEBDL-480p", QualitySource::Web, 480);
    pub const HDTV_1080P: Quality = Quality::new(9, "HDTV-1080p", QualitySource::Television, 1080);
    pub const RAWHD: Quality = Quality::new(10, "Raw-HD", QualitySource::TelevisionRaw, 1080);
    // Id 11 (HDTV-480p) is unused upstream.
    pub const WEBRIP_480P: Quality = Quality::new(12, "WEBRip-480p", QualitySource::WebRip, 480);
    pub const BLURAY_480P: Quality = Quality::new(13, "Bluray-480p", QualitySource::Bluray, 480);
    pub const WEBRIP_720P: Quality = Quality::new(14, "WEBRip-720p", QualitySource::WebRip, 720);
    pub const WEBRIP_1080P: Quality = Quality::new(15, "WEBRip-1080p", QualitySource::WebRip, 1080);
    pub const HDTV_2160P: Quality = Quality::new(16, "HDTV-2160p", QualitySource::Television, 2160);
    pub const WEBRIP_2160P: Quality = Quality::new(17, "WEBRip-2160p", QualitySource::WebRip, 2160);
    pub const WEBDL_2160P: Quality = Quality::new(18, "WEBDL-2160p", QualitySource::Web, 2160);
    pub const BLURAY_2160P: Quality = Quality::new(19, "Bluray-2160p", QualitySource::Bluray, 2160);
    pub const BLURAY_1080P_REMUX: Quality =
        Quality::new(20, "Bluray-1080p Remux", QualitySource::BlurayRaw, 1080);
    pub const BLURAY_2160P_REMUX: Quality =
        Quality::new(21, "Bluray-2160p Remux", QualitySource::BlurayRaw, 2160);
    pub const BLURAY_576P: Quality = Quality::new(22, "Bluray-576p", QualitySource::Bluray, 576);

    /// All qualities, in upstream's `Quality.All` order.
    pub const ALL: [Quality; 22] = [
        Quality::UNKNOWN,
        Quality::SDTV,
        Quality::DVD,
        Quality::WEBRIP_480P,
        Quality::WEBDL_480P,
        Quality::BLURAY_480P,
        Quality::BLURAY_576P,
        Quality::HDTV_720P,
        Quality::WEBRIP_720P,
        Quality::WEBDL_720P,
        Quality::BLURAY_720P,
        Quality::BLURAY_1080P,
        Quality::HDTV_1080P,
        Quality::WEBRIP_1080P,
        Quality::WEBDL_1080P,
        Quality::RAWHD,
        Quality::HDTV_2160P,
        Quality::WEBRIP_2160P,
        Quality::WEBDL_2160P,
        Quality::BLURAY_2160P,
        Quality::BLURAY_1080P_REMUX,
        Quality::BLURAY_2160P_REMUX,
    ];

    /// All qualities, in upstream's `Quality.All` order.
    pub fn all() -> &'static [Quality] {
        &Self::ALL
    }

    /// Looks up a quality by id (`Quality.FindById`). Returns `None` for an
    /// unknown id (upstream throws).
    pub fn find_by_id(id: i32) -> Option<Quality> {
        Self::ALL.iter().copied().find(|q| q.id == id)
    }
}

impl Default for Quality {
    fn default() -> Self {
        Quality::UNKNOWN
    }
}

impl PartialEq for Quality {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Quality {}

impl std::hash::Hash for Quality {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl fmt::Display for Quality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl Serialize for Quality {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.id)
    }
}

impl<'de> Deserialize<'de> for Quality {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = i32::deserialize(deserializer)?;
        Quality::find_by_id(id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown quality id {id}")))
    }
}

/// Release revision (`Revision.cs`): version (proper/v2) and real count.
///
/// Equality and ordering consider `real` then `version`; `is_repack` is not
/// compared, as upstream.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub version: i32,
    pub real: i32,
    #[serde(default)]
    pub is_repack: bool,
}

impl Revision {
    pub const fn new(version: i32, real: i32, is_repack: bool) -> Self {
        Self {
            version,
            real,
            is_repack,
        }
    }
}

impl Default for Revision {
    fn default() -> Self {
        Self::new(1, 0, false)
    }
}

impl PartialEq for Revision {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version && self.real == other.real
    }
}

impl Eq for Revision {}

impl std::hash::Hash for Revision {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.version.hash(state);
        self.real.hash(state);
    }
}

impl PartialOrd for Revision {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Revision {
    fn cmp(&self, other: &Self) -> Ordering {
        self.real
            .cmp(&other.real)
            .then(self.version.cmp(&other.version))
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}", self.version)?;
        if self.real > 0 {
            write!(f, " Real:{}", self.real)?;
        }
        Ok(())
    }
}

/// A quality plus revision (`QualityModel.cs`).
///
/// Serialises as `{"quality": <id>, "revision": {...}}`, matching upstream's
/// embedded documents. The detection-source fields are not serialised.
///
/// Equality compares quality and revision. Ordering by quality weight needs
/// quality definitions and is therefore not implemented here.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityModel {
    pub quality: Quality,
    #[serde(default)]
    pub revision: Revision,
    #[serde(skip)]
    pub source_detection_source: QualityDetectionSource,
    #[serde(skip)]
    pub resolution_detection_source: QualityDetectionSource,
    #[serde(skip)]
    pub revision_detection_source: QualityDetectionSource,
}

impl QualityModel {
    pub fn new(quality: Quality, revision: Revision) -> Self {
        Self {
            quality,
            revision,
            ..Default::default()
        }
    }
}

impl From<Quality> for QualityModel {
    fn from(quality: Quality) -> Self {
        Self::new(quality, Revision::default())
    }
}

impl PartialEq for QualityModel {
    fn eq(&self, other: &Self) -> bool {
        self.quality == other.quality && self.revision == other.revision
    }
}

impl Eq for QualityModel {}

impl std::hash::Hash for QualityModel {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.quality.hash(state);
        self.revision.hash(state);
    }
}

impl fmt::Display for QualityModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.quality, self.revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_lookup_works() {
        for q in Quality::all() {
            assert_eq!(Quality::find_by_id(q.id), Some(*q));
        }
        let mut ids: Vec<i32> = Quality::all().iter().map(|q| q.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Quality::all().len());
        assert_eq!(Quality::find_by_id(11), None);
        assert_eq!(Quality::find_by_id(7).map(|q| q.name), Some("Bluray-1080p"));
        assert_eq!(Quality::find_by_id(22).map(|q| q.resolution), Some(576));
    }

    #[test]
    fn quality_model_serialises_like_upstream() {
        let model = QualityModel::new(Quality::WEBDL_1080P, Revision::new(2, 0, true));
        let json = serde_json::to_value(model).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"quality": 3, "revision": {"version": 2, "real": 0, "isRepack": true}})
        );
        let back: QualityModel = serde_json::from_value(json).unwrap();
        assert_eq!(back, model);
    }

    #[test]
    fn revision_ordering_prefers_real_then_version() {
        assert!(Revision::new(1, 1, false) > Revision::new(2, 0, false));
        assert!(Revision::new(2, 0, false) > Revision::new(1, 0, false));
        assert_eq!(Revision::new(2, 0, true), Revision::new(2, 0, false));
        assert_eq!(Revision::new(1, 1, false).to_string(), "v1 Real:1");
    }
}
