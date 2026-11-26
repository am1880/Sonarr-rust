//! Every download specification from upstream
//! `DecisionEngine/Specifications/**`, one unit struct each.

use std::sync::Arc;

use super::specification::{DecisionError, DownloadSpecification};
use super::types::{DownloadRejectionReason, DownloadSpecDecision};
use crate::models::{Quality, QualityProfile, QualityProfileQualityItem};

mod profile;
mod release;
mod rss_sync;
mod search;
mod size;
mod upgrade;

pub use profile::{
    AirDateSpecification, CustomFormatAllowedByProfileSpecification, FullSeasonSpecification,
    QualityAllowedByProfileSpecification, ReleaseRestrictionsSpecification,
};
pub use release::{
    BlockedIndexerSpecification, BlocklistSpecification, MinimumAgeSpecification,
    MultiSeasonSpecification, ProtocolSpecification, RawDiskSpecification, RetentionSpecification,
    SceneMappingSpecification, SeasonPackOnlySpecification, SplitEpisodeSpecification,
    TorrentSeedingSpecification,
};
pub use rss_sync::{
    DelaySpecification, DeletedEpisodeFileSpecification, HistorySpecification,
    IndexerTagSpecification, MonitoredEpisodeSpecification, PendingSpecification,
    ProperSpecification,
};
pub use search::{
    EpisodeRequestedSpecification, SeasonMatchSpecification, SeriesSpecification,
    SingleEpisodeSearchMatchSpecification,
};
pub use size::{
    AcceptableSizeSpecification, FreeSpaceSpecification, MaximumSizeSpecification,
    NotSampleSpecification,
};
pub use upgrade::{
    same_episodes_satisfied, AlreadyImportedSpecification, AnimeVersionUpgradeSpecification,
    QueueSpecification, RepackSpecification, SameEpisodesGrabSpecification,
    UpgradeAllowedSpecification, UpgradeDiskSpecification,
};

/// What a specification returns.
pub type SpecResult = Result<DownloadSpecDecision, DecisionError>;

pub(crate) fn accept() -> SpecResult {
    Ok(DownloadSpecDecision::Accept)
}

pub(crate) fn reject(reason: DownloadRejectionReason, message: impl Into<String>) -> SpecResult {
    Ok(DownloadSpecDecision::reject(reason, message))
}

/// The profile item (single quality or group member) holding a quality's
/// size limits: upstream `GetIndex(quality, true)` then
/// `qualityOrGroup.Quality == null ? qualityOrGroup.Items[GroupIndex] : qualityOrGroup`.
pub(crate) fn profile_quality_item(
    profile: &QualityProfile,
    quality: Quality,
) -> Result<&QualityProfileQualityItem, DecisionError> {
    let index = profile.get_index(quality.id, true);
    let quality_or_group = profile.items.get(index.index).ok_or_else(|| {
        DecisionError::InvalidData(format!("Quality profile '{}' has no items", profile.name))
    })?;

    if quality_or_group.quality.is_some() {
        return Ok(quality_or_group);
    }

    quality_or_group
        .items
        .get(index.group_index)
        .ok_or_else(|| {
            DecisionError::InvalidData(format!(
                "Quality group '{}' has no qualities",
                quality_or_group.name.as_deref().unwrap_or_default()
            ))
        })
}

/// Every specification upstream registers, in upstream's file order. The
/// decision maker groups them by priority.
pub fn all_specifications() -> Vec<Arc<dyn DownloadSpecification>> {
    vec![
        Arc::new(AcceptableSizeSpecification),
        Arc::new(AirDateSpecification),
        Arc::new(AlreadyImportedSpecification),
        Arc::new(AnimeVersionUpgradeSpecification),
        Arc::new(BlockedIndexerSpecification),
        Arc::new(BlocklistSpecification),
        Arc::new(CustomFormatAllowedByProfileSpecification),
        Arc::new(FreeSpaceSpecification),
        Arc::new(FullSeasonSpecification),
        Arc::new(MaximumSizeSpecification),
        Arc::new(MinimumAgeSpecification),
        Arc::new(MultiSeasonSpecification),
        Arc::new(NotSampleSpecification),
        Arc::new(ProtocolSpecification),
        Arc::new(QualityAllowedByProfileSpecification),
        Arc::new(QueueSpecification),
        Arc::new(RawDiskSpecification),
        Arc::new(ReleaseRestrictionsSpecification),
        Arc::new(RepackSpecification),
        Arc::new(RetentionSpecification),
        Arc::new(SameEpisodesGrabSpecification),
        Arc::new(SceneMappingSpecification),
        Arc::new(SeasonPackOnlySpecification),
        Arc::new(SplitEpisodeSpecification),
        Arc::new(TorrentSeedingSpecification),
        Arc::new(UpgradeAllowedSpecification),
        Arc::new(UpgradeDiskSpecification),
        Arc::new(DelaySpecification),
        Arc::new(DeletedEpisodeFileSpecification),
        Arc::new(HistorySpecification),
        Arc::new(IndexerTagSpecification),
        Arc::new(MonitoredEpisodeSpecification),
        Arc::new(PendingSpecification),
        Arc::new(ProperSpecification),
        Arc::new(EpisodeRequestedSpecification),
        Arc::new(SeasonMatchSpecification),
        Arc::new(SeriesSpecification),
        Arc::new(SingleEpisodeSearchMatchSpecification),
    ]
}
