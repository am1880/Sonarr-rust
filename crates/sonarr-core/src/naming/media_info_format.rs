//! Media-info formatting helpers used by the `{MediaInfo ...}` naming
//! tokens, ported from upstream `MediaFiles/MediaInfo/MediaInfoFormatter.cs`.

use std::sync::LazyLock;

use regex::Regex;

use crate::models::{HdrFormat, MediaInfo, MediaInfoAudioStream};

const VIDEO_DYNAMIC_RANGE_HDR: &str = "HDR";

// Static pattern, verified by the tests in this module.
static POSITION_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d\.\d").expect("valid position regex"));

// Static pattern (upstream `FileExtensions.FileExtensionRegex`).
static FILE_EXTENSION_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]{2,4}$").expect("valid extension regex"));

/// Upstream `MediaFileExtensions.Extensions` plus the usenet extensions
/// `FileExtensions.RemoveFileExtension` strips.
const REMOVABLE_EXTENSIONS: &[&str] = &[
    ".webm", ".m4v", ".3gp", ".nsv", ".ty", ".strm", ".rm", ".rmvb", ".m3u", ".ifo", ".mov", ".qt",
    ".divx", ".xvid", ".bivx", ".nrg", ".pva", ".wmv", ".asf", ".asx", ".ogm", ".ogv", ".m2v",
    ".avi", ".bin", ".dat", ".mpg", ".mpeg", ".mp4", ".avc", ".vp3", ".svq3", ".nuv", ".viv",
    ".dv", ".fli", ".flv", ".wpl", ".img", ".iso", ".vob", ".mkv", ".ts", ".wtv", ".m2ts", ".par2",
    ".nzb",
];

/// Upstream `FileExtensions.RemoveFileExtension`: strips a trailing media or
/// usenet extension, leaving any other extension in place.
fn remove_file_extension(title: &str) -> String {
    FILE_EXTENSION_REGEX
        .replace(title, |caps: &regex::Captures<'_>| {
            let ext = caps[0].to_lowercase();
            if REMOVABLE_EXTENSIONS.contains(&ext.as_str()) {
                String::new()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned()
}

/// Upstream `FormatAudioChannels`: channel count from the channel positions
/// (`"5.1"` → 5.1), falling back to the raw channel count.
pub fn format_audio_channels(audio_stream: Option<&MediaInfoAudioStream>) -> f64 {
    let from_positions = audio_stream
        .and_then(|s| s.channel_positions.as_deref())
        .and_then(|p| POSITION_REGEX.find(p))
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .unwrap_or(0.0);

    if from_positions != 0.0 {
        return from_positions;
    }

    audio_stream.map(|s| f64::from(s.channels)).unwrap_or(0.0)
}

/// Upstream `FormatAudioCodec`.
pub fn format_audio_codec(audio_stream: Option<&MediaInfoAudioStream>, scene_name: &str) -> String {
    let Some(stream) = audio_stream else {
        return String::new();
    };
    let Some(format) = stream.format.as_deref() else {
        return String::new();
    };

    let audio_format = format.trim();
    let codec_id = stream.codec_id.as_deref().unwrap_or("");
    let profile = stream.profile.as_deref().unwrap_or("");

    if audio_format.is_empty() {
        return String::new();
    }

    if codec_id == "thd+" {
        return "TrueHD Atmos".into();
    }

    let result = match audio_format {
        "truehd" => match profile {
            "Dolby TrueHD + Dolby Atmos" => "TrueHD Atmos",
            _ => "TrueHD",
        },
        "flac" => "FLAC",
        "dts" => match profile {
            "DTS:X" | "DTS-HD MA + DTS:X" | "DTS-HD MA + DTS:X IMAX" => "DTS-X",
            "DTS-HD MA" => "DTS-HD MA",
            "DTS-ES" => "DTS-ES",
            "DTS-HD HRA" => "DTS-HD HRA",
            "DTS Express" => "DTS Express",
            "DTS 96/24" => "DTS 96/24",
            _ => "DTS",
        },
        _ if codec_id == "ec+3" => "EAC3 Atmos",
        "eac3" => match profile {
            "Dolby Digital Plus + Dolby Atmos" => "EAC3 Atmos",
            _ => "EAC3",
        },
        "ac3" => "AC3",
        "aac" => {
            if codec_id == "A_AAC/MPEG4/LC/SBR" {
                "HE-AAC"
            } else {
                match profile {
                    "HE-AAC" => "HE-AAC",
                    "xHE-AAC" => "xHE-AAC",
                    _ => "AAC",
                }
            }
        }
        "mp3" => "MP3",
        "mp2" => "MP2",
        "opus" => "Opus",
        f if f.starts_with("pcm_") || f.starts_with("adpcm_") => "PCM",
        "vorbis" => "Vorbis",
        "wmav1" | "wmav2" | "wmapro" => "WMA",
        _ => {
            tracing::debug!(
                "Unknown audio format: '{}' in '{}'",
                audio_format,
                scene_name
            );
            return audio_format.to_string();
        }
    };

    result.to_string()
}

/// Upstream `FormatVideoCodec`.
pub fn format_video_codec(media_info: Option<&MediaInfo>, scene_name: Option<&str>) -> String {
    let Some(info) = media_info else {
        return String::new();
    };
    let Some(format) = info.video_format.as_deref() else {
        return String::new();
    };

    let video_format = format.trim();
    let codec_id = info.video_codec_id.as_deref().unwrap_or("");
    let scene_name = scene_name.unwrap_or("");

    if video_format.is_empty() {
        return String::new();
    }

    if codec_id == "x264" {
        return "x264".into();
    }
    if video_format == "h264" {
        return scene_name_match(scene_name, &["AVC", "x264", "h264"]);
    }
    if codec_id == "x265" {
        return "x265".into();
    }
    if video_format == "hevc" {
        return scene_name_match(scene_name, &["HEVC", "x265", "h265"]);
    }
    if codec_id == "x266" {
        return "x266".into();
    }
    if video_format == "vvc" {
        return scene_name_match(scene_name, &["VVC", "x266", "h266"]);
    }

    let result = match video_format {
        "mpeg2video" => "MPEG2",
        "mpeg1video" => "MPEG",
        f if f == "mpeg4" || f.contains("msmpeg4") => {
            let upper = codec_id.to_uppercase();
            // Upstream v4 compares `XVID` case-sensitively, so the common
            // lowercase `xvid` tag formats as "" (and so do file names).
            if codec_id == "XVID" {
                "XviD"
            } else if codec_id == "DIV3" || codec_id == "DX50" || upper == "DIVX" {
                "DivX"
            } else {
                ""
            }
        }
        "vc1" => "VC1",
        "av1" => "AV1",
        f if f.contains("vp6") => "VP6",
        "vp7" | "vp8" | "vp9" => return video_format.to_uppercase(),
        "wmv1" | "wmv2" | "wmv3" => "WMV",
        "qtrle" | "rpza" | "rv10" | "rv20" | "rv30" | "rv40" | "cinepak" | "rawvideo"
        | "msvideo1" => "",
        _ => {
            tracing::debug!(
                "Unknown video format: '{}' in '{}'",
                video_format,
                scene_name
            );
            return video_format.to_string();
        }
    };

    result.to_string()
}

/// Upstream `GetSceneNameMatch`: the first token the scene name contains
/// (case-insensitively), else the last token.
fn scene_name_match(scene_name: &str, tokens: &[&str]) -> String {
    let scene_name = if scene_name.trim().is_empty() {
        String::new()
    } else {
        remove_file_extension(scene_name)
    }
    .to_lowercase();

    tokens
        .iter()
        .find(|t| scene_name.contains(&t.to_lowercase()))
        .or(tokens.last())
        .map(|t| (*t).to_string())
        .unwrap_or_default()
}

/// Upstream `FormatVideoDynamicRange`: `"HDR"` for any HDR format.
pub fn format_video_dynamic_range(media_info: &MediaInfo) -> String {
    if media_info.video_hdr_format != HdrFormat::None {
        VIDEO_DYNAMIC_RANGE_HDR.to_string()
    } else {
        String::new()
    }
}

/// Upstream `FormatVideoDynamicRangeType`.
pub fn format_video_dynamic_range_type(media_info: &MediaInfo) -> String {
    match media_info.video_hdr_format {
        HdrFormat::DolbyVision => "DV",
        HdrFormat::DolbyVisionHdr10 => "DV HDR10",
        HdrFormat::DolbyVisionHdr10Plus => "DV HDR10Plus",
        HdrFormat::DolbyVisionHlg => "DV HLG",
        HdrFormat::DolbyVisionSdr => "DV SDR",
        HdrFormat::Hdr10 => "HDR10",
        HdrFormat::Hdr10Plus => "HDR10Plus",
        HdrFormat::Hlg10 => "HLG",
        HdrFormat::Pq10 => "PQ",
        HdrFormat::UnknownHdr => "HDR",
        HdrFormat::None => "",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_file_extension_only_strips_media_extensions() {
        assert_eq!(remove_file_extension("Droned.wmv"), "Droned");
        assert_eq!(
            remove_file_extension("Some.Video.S01E01.h264"),
            "Some.Video.S01E01.h264"
        );
        assert_eq!(remove_file_extension("file.NZB"), "file");
    }

    #[test]
    fn audio_channels_from_positions_or_count() {
        let mut s = MediaInfoAudioStream {
            channels: 6,
            channel_positions: Some("5.1".into()),
            ..Default::default()
        };
        assert_eq!(format_audio_channels(Some(&s)), 5.1);
        s.channel_positions = Some("3/2/0.1".into());
        assert_eq!(format_audio_channels(Some(&s)), 6.0);
        s.channel_positions = None;
        assert_eq!(format_audio_channels(Some(&s)), 6.0);
        assert_eq!(format_audio_channels(None), 0.0);
    }
}
