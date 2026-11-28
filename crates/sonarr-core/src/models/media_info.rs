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
///
/// Stored in upstream v4's layout (flat `audioFormat`, `audioLanguages`,
/// `subtitles`, ...) as well as the per-stream lists, see [`StoredMediaInfo`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "StoredMediaInfo", into = "StoredMediaInfo")]
pub struct MediaInfo {
    pub raw_stream_data: Option<String>,
    pub schema_revision: i32,
    pub container_format: Option<String>,
    pub video_format: Option<String>,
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
    pub run_time: Duration,
    /// Upstream `decimal`.
    pub video_fps: f64,
    pub audio_streams: Vec<MediaInfoAudioStream>,
    pub subtitle_streams: Vec<MediaInfoSubtitleStream>,
    pub scan_type: Option<String>,
    /// Not persisted (upstream `[JsonIgnore]`).
    pub title: Option<String>,
}

impl MediaInfo {
    /// Upstream `PrimaryAudioStream`.
    pub fn primary_audio_stream(&self) -> Option<&MediaInfoAudioStream> {
        self.audio_streams.first()
    }
}

/// The `EpisodeFiles.MediaInfo` document.
///
/// Upstream v4 (`MediaInfoModel`, schema revision 11) stores the primary
/// audio stream flat (`audioFormat`, `audioCodecID`, `audioChannels`, ...)
/// plus `audioStreamCount`, `audioLanguages` and `subtitles` lists. Our
/// model keeps per-stream lists (`audioStreams`, `subtitleStreams`). Both
/// are written, so the database can still be opened by upstream v4 (which
/// would otherwise read null lists: no audio details, and its episode-file
/// API failing on them); a v4 document without the stream lists is read by
/// rebuilding them from the flat fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StoredMediaInfo {
    raw_stream_data: Option<String>,
    schema_revision: i32,
    container_format: Option<String>,
    video_format: Option<String>,
    #[serde(rename = "videoCodecID")]
    video_codec_id: Option<String>,
    video_profile: Option<String>,
    video_bitrate: i64,
    video_bit_depth: i32,
    video_colour_primaries: Option<String>,
    video_transfer_characteristics: Option<String>,
    video_hdr_format: HdrFormat,
    height: i32,
    width: i32,
    audio_format: Option<String>,
    #[serde(rename = "audioCodecID")]
    audio_codec_id: Option<String>,
    audio_profile: Option<String>,
    audio_bitrate: i64,
    #[serde(with = "crate::serde_helpers::timespan")]
    run_time: Duration,
    audio_stream_count: i32,
    audio_channels: i32,
    audio_channel_positions: Option<String>,
    video_fps: f64,
    audio_languages: Option<Vec<String>>,
    subtitles: Option<Vec<String>>,
    scan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_streams: Option<Vec<MediaInfoAudioStream>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle_streams: Option<Vec<MediaInfoSubtitleStream>>,
}

fn known_language(language: Option<&str>) -> Option<String> {
    language
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
}

impl From<MediaInfo> for StoredMediaInfo {
    fn from(m: MediaInfo) -> Self {
        let primary = m.audio_streams.first().cloned().unwrap_or_default();
        let audio_languages = m
            .audio_streams
            .iter()
            .filter_map(|a| known_language(a.language.as_deref()))
            .collect();
        let subtitles = m
            .subtitle_streams
            .iter()
            .filter_map(|s| known_language(s.language.as_deref()))
            .collect();
        Self {
            raw_stream_data: m.raw_stream_data,
            schema_revision: m.schema_revision,
            container_format: m.container_format,
            video_format: m.video_format,
            video_codec_id: m.video_codec_id,
            video_profile: m.video_profile,
            video_bitrate: m.video_bitrate,
            video_bit_depth: m.video_bit_depth,
            video_colour_primaries: m.video_colour_primaries,
            video_transfer_characteristics: m.video_transfer_characteristics,
            video_hdr_format: m.video_hdr_format,
            height: m.height,
            width: m.width,
            audio_format: primary.format,
            audio_codec_id: primary.codec_id,
            audio_profile: primary.profile,
            audio_bitrate: primary.bitrate,
            run_time: m.run_time,
            audio_stream_count: i32::try_from(m.audio_streams.len()).unwrap_or(i32::MAX),
            audio_channels: primary.channels,
            audio_channel_positions: primary.channel_positions,
            video_fps: m.video_fps,
            audio_languages: Some(audio_languages),
            subtitles: Some(subtitles),
            scan_type: m.scan_type,
            audio_streams: Some(m.audio_streams),
            subtitle_streams: Some(m.subtitle_streams),
        }
    }
}

impl From<StoredMediaInfo> for MediaInfo {
    fn from(s: StoredMediaInfo) -> Self {
        let languages = s.audio_languages.unwrap_or_default();
        let audio_streams = match s.audio_streams {
            Some(streams) => streams,
            None => {
                // An upstream v4 document: only the primary stream's details
                // and the (non-empty) languages of all streams are known.
                let has_primary = s.audio_format.is_some() || s.audio_channels > 0;
                let count = usize::try_from(s.audio_stream_count)
                    .unwrap_or(0)
                    .max(languages.len())
                    .max(usize::from(has_primary));
                (0..count)
                    .map(|i| {
                        let mut stream = MediaInfoAudioStream {
                            language: languages.get(i).cloned(),
                            ..MediaInfoAudioStream::default()
                        };
                        if i == 0 {
                            stream.format = s.audio_format.clone();
                            stream.codec_id = s.audio_codec_id.clone();
                            stream.profile = s.audio_profile.clone();
                            stream.bitrate = s.audio_bitrate;
                            stream.channels = s.audio_channels;
                            stream.channel_positions = s.audio_channel_positions.clone();
                        }
                        stream
                    })
                    .collect()
            }
        };
        let subtitle_streams = match s.subtitle_streams {
            Some(streams) => streams,
            None => s
                .subtitles
                .unwrap_or_default()
                .into_iter()
                .map(|language| MediaInfoSubtitleStream {
                    language: Some(language),
                    ..MediaInfoSubtitleStream::default()
                })
                .collect(),
        };
        Self {
            raw_stream_data: s.raw_stream_data,
            schema_revision: s.schema_revision,
            container_format: s.container_format,
            video_format: s.video_format,
            video_codec_id: s.video_codec_id,
            video_profile: s.video_profile,
            video_bitrate: s.video_bitrate,
            video_bit_depth: s.video_bit_depth,
            video_colour_primaries: s.video_colour_primaries,
            video_transfer_characteristics: s.video_transfer_characteristics,
            video_hdr_format: s.video_hdr_format,
            height: s.height,
            width: s.width,
            run_time: s.run_time,
            video_fps: s.video_fps,
            audio_streams,
            subtitle_streams,
            scan_type: s.scan_type,
            title: None,
        }
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    /// A document written by upstream Sonarr 4.0.20 (schema revision 11).
    const V4_DOC: &str = r#"{"rawStreamData":"{}","schemaRevision":11,"containerFormat":"matroska,webm","videoFormat":"hevc","videoCodecID":"x265","videoProfile":"Main","videoBitrate":0,"videoBitDepth":8,"videoHdrFormat":"none","height":1080,"width":1920,"audioFormat":"flac","audioCodecID":"[0][0][0][0]","audioProfile":null,"audioBitrate":0,"runTime":"00:11:40","audioStreamCount":2,"audioChannels":2,"audioChannelPositions":"stereo","videoFps":1,"audioLanguages":["jpn","eng"],"subtitles":["eng","ger"],"scanType":"Progressive"}"#;

    #[test]
    fn reads_an_upstream_v4_document() {
        let m: MediaInfo = serde_json::from_str(V4_DOC).unwrap();
        assert_eq!(m.audio_streams.len(), 2);
        assert_eq!(m.audio_streams[0].format.as_deref(), Some("flac"));
        assert_eq!(m.audio_streams[0].channels, 2);
        assert_eq!(m.audio_streams[0].language.as_deref(), Some("jpn"));
        assert_eq!(m.audio_streams[1].language.as_deref(), Some("eng"));
        assert_eq!(m.audio_streams[1].format, None);
        let subs: Vec<_> = m
            .subtitle_streams
            .iter()
            .map(|s| s.language.as_deref())
            .collect();
        assert_eq!(subs, vec![Some("eng"), Some("ger")]);
        assert_eq!(m.run_time, Duration::from_secs(700));
        assert_eq!(m.video_codec_id.as_deref(), Some("x265"));
    }

    /// Upstream v4 reads `audioFormat`, `audioLanguages`, `subtitles`, ...
    #[test]
    fn writes_the_fields_upstream_v4_reads() {
        let m = MediaInfo {
            schema_revision: 14,
            audio_streams: vec![
                MediaInfoAudioStream {
                    language: Some("jpn".into()),
                    format: Some("flac".into()),
                    channels: 2,
                    channel_positions: Some("stereo".into()),
                    ..Default::default()
                },
                MediaInfoAudioStream {
                    language: None,
                    format: Some("aac".into()),
                    ..Default::default()
                },
            ],
            subtitle_streams: vec![MediaInfoSubtitleStream {
                language: Some("eng".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::to_value(&m).unwrap();
        assert_eq!(v["audioFormat"], "flac");
        assert_eq!(v["audioChannels"], 2);
        assert_eq!(v["audioChannelPositions"], "stereo");
        assert_eq!(v["audioStreamCount"], 2);
        assert_eq!(v["audioLanguages"], serde_json::json!(["jpn"]));
        assert_eq!(v["subtitles"], serde_json::json!(["eng"]));
        let back: MediaInfo = serde_json::from_value(v).unwrap();
        assert_eq!(back, m);
    }
}
