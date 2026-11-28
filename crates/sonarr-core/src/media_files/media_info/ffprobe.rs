//! ffprobe JSON output (as FFMpegCore exposes it to upstream
//! `VideoFileInfoReader`) and its conversion to [`MediaInfo`].

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

use crate::models::{MediaInfo, MediaInfoAudioStream, MediaInfoSubtitleStream};

use super::hdr::{get_hdr_format, PQ_TRANSFER_FUNCTIONS};
use super::pix_fmt::PixelFormats;
use super::CURRENT_MEDIA_INFO_SCHEMA_REVISION;

/// Side data entry (`side_data_list` item).
pub type SideData = Map<String, Value>;

/// Accepts a JSON string or number as a string.
fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    })
}

/// Accepts a JSON number or numeric string as an integer.
fn lenient_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

/// String-valued tags; non-string values are stringified.
fn lenient_tags<'de, D: Deserializer<'de>>(d: D) -> Result<HashMap<String, String>, D::Error> {
    let map = Option::<Map<String, Value>>::deserialize(d)?.unwrap_or_default();
    Ok(map
        .into_iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k, s)),
            Value::Number(n) => Some((k, n.to_string())),
            Value::Bool(b) => Some((k, b.to_string())),
            _ => None,
        })
        .collect())
}

fn lenient_disposition<'de, D: Deserializer<'de>>(d: D) -> Result<HashMap<String, i64>, D::Error> {
    let map = Option::<Map<String, Value>>::deserialize(d)?.unwrap_or_default();
    Ok(map
        .into_iter()
        .filter_map(|(k, v)| v.as_i64().map(|n| (k, n)))
        .collect())
}

fn lenient_side_data<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SideData>, D::Error> {
    let list = Option::<Vec<Value>>::deserialize(d)?.unwrap_or_default();
    Ok(list
        .into_iter()
        .filter_map(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .collect())
}

/// One `streams[]` entry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FfprobeStream {
    #[serde(deserialize_with = "lenient_i64")]
    pub index: Option<i64>,
    pub codec_name: Option<String>,
    pub codec_tag_string: Option<String>,
    pub codec_type: Option<String>,
    #[serde(deserialize_with = "lenient_string")]
    pub profile: Option<String>,
    #[serde(deserialize_with = "lenient_i64")]
    pub width: Option<i64>,
    #[serde(deserialize_with = "lenient_i64")]
    pub height: Option<i64>,
    pub pix_fmt: Option<String>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    pub field_order: Option<String>,
    pub r_frame_rate: Option<String>,
    #[serde(deserialize_with = "lenient_string")]
    pub duration: Option<String>,
    #[serde(deserialize_with = "lenient_string")]
    pub bit_rate: Option<String>,
    #[serde(deserialize_with = "lenient_i64")]
    pub channels: Option<i64>,
    pub channel_layout: Option<String>,
    #[serde(deserialize_with = "lenient_tags")]
    pub tags: HashMap<String, String>,
    #[serde(deserialize_with = "lenient_disposition")]
    pub disposition: HashMap<String, i64>,
    #[serde(deserialize_with = "lenient_side_data")]
    pub side_data_list: Vec<SideData>,
}

impl FfprobeStream {
    fn index(&self) -> i64 {
        self.index.unwrap_or(0)
    }

    fn is_type(&self, kind: &str) -> bool {
        self.codec_type.as_deref() == Some(kind)
    }

    /// FFMpegCore `Language` (the `language` tag).
    pub fn language(&self) -> Option<&str> {
        self.tags.get("language").map(String::as_str)
    }

    fn tag(&self, key: &str) -> Option<&str> {
        self.tags
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    }

    /// Upstream `GetBitrate`: `bit_rate`, else the Matroska `BPS` tag.
    pub fn bitrate(&self) -> i64 {
        if let Some(rate) = self
            .bit_rate
            .as_deref()
            .and_then(|b| b.trim().parse::<i64>().ok())
            .filter(|b| *b > 0)
        {
            return rate;
        }

        self.tag("BPS")
            .and_then(|b| b.trim().parse::<i64>().ok())
            .unwrap_or(0)
    }

    /// FFMpegCore `Duration`.
    pub fn duration(&self) -> Duration {
        self.duration
            .as_deref()
            .map(parse_duration)
            .unwrap_or_default()
    }

    /// FFMpegCore `RealFrameRate`: `r_frame_rate` as a number rounded to 3
    /// decimals; `0` when unknown.
    pub fn real_frame_rate(&self) -> f64 {
        self.r_frame_rate.as_deref().map(parse_ratio).unwrap_or(0.0)
    }

    /// Title from the `title` tag, else the `name` tag, trimmed.
    fn title(&self) -> Option<String> {
        self.tag("title")
            .or_else(|| self.tag("name"))
            .map(|t| t.trim().to_string())
    }

    fn disposition_flag(&self, key: &str) -> Option<bool> {
        self.disposition.get(key).map(|v| *v == 1)
    }
}

/// The `format` object.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FfprobeFormat {
    pub format_name: Option<String>,
    #[serde(deserialize_with = "lenient_string")]
    pub duration: Option<String>,
    #[serde(deserialize_with = "lenient_tags")]
    pub tags: HashMap<String, String>,
}

/// `ffprobe -show_format -show_streams` output.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FfprobeOutput {
    pub streams: Vec<FfprobeStream>,
    pub format: FfprobeFormat,
}

/// One `frames[]` entry of `ffprobe -show_frames`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FfprobeFrame {
    #[serde(deserialize_with = "lenient_side_data")]
    pub side_data_list: Vec<SideData>,
}

/// `ffprobe -show_frames` output.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FfprobeFrames {
    pub frames: Vec<FfprobeFrame>,
}

impl FfprobeOutput {
    /// Parses ffprobe's JSON.
    pub fn parse(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json)
    }

    /// Video streams in output order.
    pub fn video_streams(&self) -> impl Iterator<Item = &FfprobeStream> {
        self.streams.iter().filter(|s| s.is_type("video"))
    }

    /// Audio streams in output order.
    pub fn audio_streams(&self) -> impl Iterator<Item = &FfprobeStream> {
        self.streams.iter().filter(|s| s.is_type("audio"))
    }

    /// Subtitle streams in output order.
    pub fn subtitle_streams(&self) -> impl Iterator<Item = &FfprobeStream> {
        self.streams.iter().filter(|s| s.is_type("subtitle"))
    }

    /// FFMpegCore `PrimaryVideoStream`: the lowest-index video stream.
    pub fn primary_video_stream(&self) -> Option<&FfprobeStream> {
        self.video_streams().min_by_key(|s| s.index())
    }

    /// FFMpegCore `PrimaryAudioStream`: the lowest-index audio stream.
    pub fn primary_audio_stream(&self) -> Option<&FfprobeStream> {
        self.audio_streams().min_by_key(|s| s.index())
    }

    /// Upstream `GetPrimaryVideoStream`: skips leading cover-art streams
    /// (`mjpeg`, `png`) when there are several video streams.
    pub fn main_video_stream(&self) -> Option<&FfprobeStream> {
        if self.video_streams().count() <= 1 {
            return self.primary_video_stream();
        }

        self.video_streams()
            .find(|s| !matches!(s.codec_name.as_deref(), Some("mjpeg") | Some("png")))
            .or_else(|| self.primary_video_stream())
    }

    /// Whether the main video stream looks like PQ HDR, which needs a
    /// frame analysis to tell HDR10 / HDR10+ / Dolby Vision apart. Returns
    /// the stream's position among the video streams (for
    /// `-select_streams v:N`).
    pub fn frame_analysis_video_index(&self) -> Option<usize> {
        let main = self.main_video_stream()?;
        let transfer = main.color_transfer.as_deref()?;
        if !PQ_TRANSFER_FUNCTIONS.contains(&transfer) {
            return None;
        }
        Some(
            self.video_streams()
                .position(|s| s.index() == main.index())
                .unwrap_or(0),
        )
    }

    /// Whether the primary audio stream lacks a channel layout (upstream
    /// then probes again with a larger probe size).
    pub fn needs_deeper_probe(&self) -> bool {
        self.primary_audio_stream()
            .and_then(|s| s.channel_layout.as_deref())
            .is_none_or(|l| l.trim().is_empty())
    }
}

/// FFMpegCore `MediaAnalysisUtils.ParseDuration`: `h:mm:ss.fff`
/// (sexagesimal, as requested from ffprobe). Plain seconds are accepted
/// too; anything else is zero.
pub fn parse_duration(text: &str) -> Duration {
    let text = text.trim();
    if text.is_empty() || text == "N/A" {
        return Duration::ZERO;
    }

    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() == 3 {
        let (Ok(hours), Ok(minutes)) = (parts[0].parse::<u64>(), parts[1].parse::<u64>()) else {
            return Duration::ZERO;
        };
        let (secs, frac) = parts[2].split_once('.').unwrap_or((parts[2], ""));
        let Ok(seconds) = secs.parse::<u64>() else {
            return Duration::ZERO;
        };
        // FFMpegCore keeps milliseconds only.
        let mut millis: String = frac.chars().take(3).collect();
        while millis.len() < 3 {
            millis.push('0');
        }
        let millis = millis.parse::<u64>().unwrap_or(0);
        return Duration::from_secs(hours * 3600 + minutes * 60 + seconds)
            + Duration::from_millis(millis);
    }

    match text.parse::<f64>() {
        Ok(secs) if secs.is_finite() && secs >= 0.0 => {
            Duration::from_millis((secs * 1000.0).trunc() as u64)
        }
        _ => Duration::ZERO,
    }
}

/// FFMpegCore `DivideRatio(ParseRatioDouble(..))`, rounded to 3 decimals.
fn parse_ratio(text: &str) -> f64 {
    let (num, den) = text.split_once('/').unwrap_or((text, "1"));
    let (Ok(num), Ok(den)) = (num.trim().parse::<f64>(), den.trim().parse::<f64>()) else {
        return 0.0;
    };
    let value = num / den;
    if !value.is_finite() {
        return 0.0;
    }
    (value * 1000.0).round() / 1000.0
}

/// Upstream `GetBestRuntime`: video, else audio, else container duration.
fn best_runtime(audio: Option<Duration>, video: Option<Duration>, general: Duration) -> Duration {
    match (video, audio) {
        (Some(v), _) if !v.is_zero() => v,
        (_, Some(a)) if !a.is_zero() => a,
        _ => general,
    }
}

/// Builds the media info model from an analysis (upstream body of
/// `GetMediaInfo`). `raw_json` is stored as `RawStreamData`;
/// `frame_side_data` is the first frame's side data from a frame analysis
/// (empty when none was done).
pub fn media_info_from_analysis(
    analysis: &FfprobeOutput,
    raw_json: &str,
    pixel_formats: &PixelFormats,
    frame_side_data: &[SideData],
) -> MediaInfo {
    let video = analysis.main_video_stream();
    let primary_audio = analysis.primary_audio_stream();

    let video_bit_depth = video
        .and_then(|v| v.pix_fmt.as_deref())
        .filter(|f| !f.trim().is_empty())
        .and_then(|f| pixel_formats.min_bit_depth(f))
        .unwrap_or(8);

    let mut audio: Vec<&FfprobeStream> = analysis.audio_streams().collect();
    audio.sort_by_key(|s| s.index());
    let audio_streams = audio
        .into_iter()
        .map(|stream| MediaInfoAudioStream {
            // Upstream v4 keeps only the languages ffprobe reports
            // (`AudioLanguages.Where(IsNotNullOrWhiteSpace)`); no `und`
            // placeholder for an untagged stream.
            language: stream
                .language()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string),
            format: stream.codec_name.clone(),
            codec_id: stream.codec_tag_string.clone(),
            profile: stream.profile.clone(),
            bitrate: stream.bitrate(),
            channels: stream.channels.unwrap_or(0) as i32,
            channel_positions: stream.channel_layout.clone(),
            title: stream.title(),
        })
        .collect();

    let mut subtitles: Vec<&FfprobeStream> = analysis
        .subtitle_streams()
        .filter(|s| s.language().is_some_and(|l| !l.trim().is_empty()))
        .collect();
    subtitles.sort_by_key(|s| s.index());
    let subtitle_streams = subtitles
        .into_iter()
        .map(|stream| MediaInfoSubtitleStream {
            language: stream.language().map(str::to_string),
            format: stream.codec_name.clone(),
            title: stream.title(),
            forced: stream.disposition_flag("forced"),
            hearing_impaired: stream.disposition_flag("hearing_impaired"),
        })
        .collect();

    let scan_type = match video.and_then(|v| v.field_order.as_deref()) {
        Some("tt" | "bb" | "tb" | "bt") => "Interlaced",
        _ => "Progressive",
    };

    let mut side_data: Vec<SideData> = video.map(|v| v.side_data_list.clone()).unwrap_or_default();
    side_data.extend(frame_side_data.iter().cloned());

    let video_colour_primaries = video.and_then(|v| v.color_primaries.clone());
    let video_transfer_characteristics = video.and_then(|v| v.color_transfer.clone());

    let video_hdr_format = get_hdr_format(
        video_bit_depth,
        video_colour_primaries.as_deref(),
        video_transfer_characteristics.as_deref(),
        &side_data,
    );

    MediaInfo {
        raw_stream_data: Some(raw_json.to_string()),
        schema_revision: CURRENT_MEDIA_INFO_SCHEMA_REVISION,
        container_format: analysis.format.format_name.clone(),
        video_format: video.and_then(|v| v.codec_name.clone()),
        video_codec_id: video.and_then(|v| v.codec_tag_string.clone()),
        video_profile: video.and_then(|v| v.profile.clone()),
        video_bitrate: video.map_or(0, FfprobeStream::bitrate),
        video_bit_depth,
        video_colour_primaries,
        video_transfer_characteristics,
        video_hdr_format,
        height: video.and_then(|v| v.height).unwrap_or(0) as i32,
        width: video.and_then(|v| v.width).unwrap_or(0) as i32,
        run_time: best_runtime(
            primary_audio.map(FfprobeStream::duration),
            video.map(FfprobeStream::duration),
            analysis
                .format
                .duration
                .as_deref()
                .map(parse_duration)
                .unwrap_or_default(),
        ),
        video_fps: video.map_or(0.0, FfprobeStream::real_frame_rate),
        audio_streams,
        subtitle_streams,
        scan_type: Some(scan_type.to_string()),
        title: analysis.format.tags.get("title").cloned(),
    }
}
