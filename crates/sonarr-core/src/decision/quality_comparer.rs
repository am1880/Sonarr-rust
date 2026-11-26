//! Upstream `Qualities/QualityModelComparer.cs`: orders qualities by their
//! position in a quality profile.

use std::cmp::Ordering;

use crate::models::{Quality, QualityModel, QualityProfile};

/// Compares qualities by profile position (`QualityModelComparer`).
#[derive(Debug, Clone, Copy)]
pub struct QualityModelComparer<'a> {
    profile: &'a QualityProfile,
}

impl<'a> QualityModelComparer<'a> {
    pub fn new(profile: &'a QualityProfile) -> Self {
        Self { profile }
    }

    /// Upstream `Compare(int left, int right, respectGroupOrder)`: compares
    /// quality or group ids.
    pub fn compare_ids(&self, left: i32, right: i32, respect_group_order: bool) -> Ordering {
        // Upstream looks both ids up without respecting group order.
        let left = self.profile.get_index(left, false);
        let right = self.profile.get_index(right, false);
        left.compare(&right, respect_group_order)
    }

    /// Upstream `Compare(Quality, Quality, respectGroupOrder)`.
    pub fn compare_quality(
        &self,
        left: Quality,
        right: Quality,
        respect_group_order: bool,
    ) -> Ordering {
        let left = self.profile.get_index(left.id, respect_group_order);
        let right = self.profile.get_index(right.id, respect_group_order);
        left.compare(&right, respect_group_order)
    }

    /// Upstream `Compare(QualityModel, QualityModel, respectGroupOrder)`:
    /// quality first, then revision.
    pub fn compare_model(
        &self,
        left: &QualityModel,
        right: &QualityModel,
        respect_group_order: bool,
    ) -> Ordering {
        self.compare_quality(left.quality, right.quality, respect_group_order)
            .then_with(|| left.revision.cmp(&right.revision))
    }

    /// Upstream `Compare(QualityModel, QualityModel)`.
    pub fn compare(&self, left: &QualityModel, right: &QualityModel) -> Ordering {
        self.compare_model(left, right, false)
    }
}
