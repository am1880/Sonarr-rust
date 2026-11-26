//! `Profiles/Delay/DelayProfile.cs` (table `DelayProfiles`).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::release::DownloadProtocol;
use crate::ids::{DelayProfileId, TagId};

/// Per-protocol grab delays.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DelayProfile {
    pub id: DelayProfileId,
    pub enable_usenet: bool,
    pub enable_torrent: bool,
    pub preferred_protocol: DownloadProtocol,
    /// Minutes.
    pub usenet_delay: i32,
    /// Minutes.
    pub torrent_delay: i32,
    pub order: i32,
    pub bypass_if_highest_quality: bool,
    pub bypass_if_above_custom_format_score: bool,
    pub minimum_custom_format_score: i32,
    pub tags: BTreeSet<TagId>,
}

impl DelayProfile {
    /// Upstream `GetProtocolDelay` (minutes).
    pub fn protocol_delay(&self, protocol: DownloadProtocol) -> i32 {
        if protocol == DownloadProtocol::Torrent {
            self.torrent_delay
        } else {
            self.usenet_delay
        }
    }
}
