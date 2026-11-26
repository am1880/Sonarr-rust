//! `MediaFiles/MediaInfo/MediaInfoModel.cs` and its stream models, stored
//! as an embedded JSON document in `EpisodeFiles.MediaInfo`.

use std::time::Duration;

use serde::{Deserialize, Serialize};

int_enum! {
    /// `HdrFormat`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum HdrFormat {
        #[default]
        None = 0,
        UnknownHdr = 1,
        Pq10 = 2,
        Hdr10 = 3,
        Hdr10Plus = 4,
        Hlg10 = 5,
        DolbyVision = 6,
        DolbyVisionHdr10 = 7,
        DolbyVisionSdr = 8,
        DolbyVisionHlg = 9,
        DolbyVisionHdr10Plus = 10,
    }
}

/// `MediaInfoAudioStreamModel`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaInfoAudioStream {
    pub language: Option<String>,
    pub format: Option<String>,
    pub codec_id: Option<String>,
    pub profile: Option<String>,
    pub bitrate: i64,
    pub channels: i32,
    pub channel_positions: Option<String>,
    pub title: Option<String>,
}

/// `MediaInfoSubtitleStreamModel`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaInfoSubtitleStream {
    pub language: Option<String>,
    pub format: Option<String>,
    pub title: Option<String>,
    pub forced: Option<bool>,
    pub hearing_impaired: Option<bool>,
}

/// `MediaInfoModel`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaInfo {
    pub raw_stream_data: Option<String>,
    pub schema_revision: i32,
    pub container_format: Option<String>,
    pub video_format: Option<String>,
    #[serde(rename = "videoCodecID")]
    pub video_codec_id: Option<String>,
    pub video_profile: Option<String>,
    pub video_bitrate: i64,
    pub video_bit_depth: i32,
    pub video_colour_primaries: Option<String>,
    pub video_transfer_characteristics: Option<String>,
    pub video_hdr_format: HdrFormat,
    pub height: i32,
    pub width: i32,
    /// .NET `TimeSpan` string in storage.
    #[serde(with = "crate::serde_helpers::timespan")]
    pub run_time: Duration,
    /// Upstream `decimal`.
    pub video_fps: f64,
    pub audio_streams: Vec<MediaInfoAudioStream>,
    pub subtitle_streams: Vec<MediaInfoSubtitleStream>,
    pub scan_type: Option<String>,
    /// Not persisted (upstream `[JsonIgnore]`).
    #[serde(skip)]
    pub title: Option<String>,
}

impl MediaInfo {
    /// Upstream `PrimaryAudioStream`.
    pub fn primary_audio_stream(&self) -> Option<&MediaInfoAudioStream> {
        self.audio_streams.first()
    }
}
