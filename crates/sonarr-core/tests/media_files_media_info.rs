//! Port of upstream `NzbDrone.Core.Test/MediaFiles/MediaInfo/VideoFileInfoReaderFixture.cs`
//! plus ffprobe JSON parsing tests on recorded / hand-made samples.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Map, Value};
use sonarr_core::media_files::media_info::ffprobe::{parse_duration, FfprobeOutput};
use sonarr_core::media_files::media_info::hdr::{
    CONTENT_LIGHT_LEVEL_METADATA, DOVI_CONFIGURATION_RECORD, HDR_DYNAMIC_METADATA_SMPTE2094,
    MASTERING_DISPLAY_METADATA,
};
use sonarr_core::media_files::media_info::{
    get_hdr_format, media_info_from_analysis, MediaInfoError, PixelFormats, VideoFileInfoReader,
    CURRENT_MEDIA_INFO_SCHEMA_REVISION, MINIMUM_MEDIA_INFO_SCHEMA_REVISION,
};
use sonarr_core::models::HdrFormat;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("media_files_fixtures")
        .join(name)
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).unwrap()
}

fn ffprobe_available() -> bool {
    std::process::Command::new("ffprobe")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn should_detect_hdr_correctly() {
    let mdm = MASTERING_DISPLAY_METADATA;
    let cll = CONTENT_LIGHT_LEVEL_METADATA;
    let hdr10p = HDR_DYNAMIC_METADATA_SMPTE2094;
    let dovi = DOVI_CONFIGURATION_RECORD;

    #[allow(clippy::type_complexity)]
    let cases: Vec<(i32, &str, &str, Option<Vec<&str>>, Option<i64>, HdrFormat)> = vec![
        (8, "", "", None, None, HdrFormat::None),
        (10, "", "", None, None, HdrFormat::None),
        (10, "bt709", "bt709", None, None, HdrFormat::None),
        (8, "bt2020", "smpte2084", None, None, HdrFormat::None),
        (10, "bt2020", "bt2020-10", None, None, HdrFormat::None),
        (10, "bt2020", "arib-std-b67", None, None, HdrFormat::Hlg10),
        (10, "bt2020", "smpte2084", None, None, HdrFormat::Pq10),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![""]),
            None,
            HdrFormat::Pq10,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![mdm]),
            None,
            HdrFormat::Hdr10,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![cll]),
            None,
            HdrFormat::Hdr10,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![hdr10p]),
            None,
            HdrFormat::Hdr10Plus,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi]),
            None,
            HdrFormat::DolbyVision,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi]),
            Some(1),
            HdrFormat::DolbyVisionHdr10,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi, hdr10p]),
            Some(1),
            HdrFormat::DolbyVisionHdr10Plus,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi, hdr10p]),
            Some(6),
            HdrFormat::DolbyVisionHdr10Plus,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi]),
            Some(2),
            HdrFormat::DolbyVisionSdr,
        ),
        (
            10,
            "bt2020",
            "smpte2084",
            Some(vec![dovi]),
            Some(4),
            HdrFormat::DolbyVisionHlg,
        ),
    ];

    for (bit_depth, primaries, transfer, side_data_types, dovi_id, expected) in cases {
        let side_data: Vec<Map<String, Value>> = side_data_types
            .unwrap_or_default()
            .into_iter()
            .map(|t| {
                let mut map = Map::new();
                map.insert("side_data_type".into(), json!(t));
                if let Some(id) = dovi_id {
                    map.insert("dv_bl_signal_compatibility_id".into(), json!(id));
                }
                map
            })
            .collect();

        let result = get_hdr_format(bit_depth, Some(primaries), Some(transfer), &side_data);
        assert_eq!(
            result, expected,
            "{bit_depth} {primaries} {transfer} {dovi_id:?}"
        );
    }
}

/// `get_info` against ffprobe output recorded from upstream's
/// `Files/Media/H264_sample.mp4`.
#[test]
fn get_info_from_recorded_json() {
    let raw = read_fixture("h264_sample.ffprobe.json");
    let analysis = FfprobeOutput::parse(&raw).unwrap();
    let info = media_info_from_analysis(&analysis, &raw, &PixelFormats::default(), &[]);
    assert_h264_sample(&info);
    assert_eq!(info.raw_stream_data.as_deref(), Some(raw.as_str()));
    assert!(!analysis.needs_deeper_probe());
    assert_eq!(analysis.frame_analysis_video_index(), None);
}

fn assert_h264_sample(info: &sonarr_core::models::MediaInfo) {
    assert_eq!(
        info.container_format.as_deref(),
        Some("mov,mp4,m4a,3gp,3g2,mj2")
    );
    assert_eq!(info.video_format.as_deref(), Some("h264"));
    assert_eq!(info.video_codec_id.as_deref(), Some("avc1"));
    assert_eq!(info.video_profile.as_deref(), Some("Constrained Baseline"));
    let audio = info.primary_audio_stream().unwrap();
    assert_eq!(audio.format.as_deref(), Some("aac"));
    assert_eq!(audio.codec_id.as_deref(), Some("mp4a"));
    assert_eq!(audio.profile.as_deref(), Some("LC"));
    assert_eq!(audio.bitrate, 125509);
    assert_eq!(audio.channels, 2);
    assert_eq!(audio.channel_positions.as_deref(), Some("stereo"));
    let languages: Vec<_> = info
        .audio_streams
        .iter()
        .map(|a| a.language.clone().unwrap())
        .collect();
    assert_eq!(languages, vec!["eng"]);
    assert_eq!(info.height, 320);
    assert_eq!(info.run_time.as_secs(), 10);
    assert_eq!(info.scan_type.as_deref(), Some("Progressive"));
    assert!(info.subtitle_streams.is_empty());
    assert_eq!(info.video_bitrate, 193694);
    assert_eq!(info.video_fps, 24.0);
    assert_eq!(info.width, 480);
    assert_eq!(info.video_bit_depth, 8);
    assert_eq!(info.video_colour_primaries.as_deref(), Some("smpte170m"));
    assert_eq!(
        info.video_transfer_characteristics.as_deref(),
        Some("bt709")
    );
    assert_eq!(info.title.as_deref(), Some("Sample Title"));
    assert_eq!(info.video_hdr_format, HdrFormat::None);
    assert_eq!(info.schema_revision, CURRENT_MEDIA_INFO_SCHEMA_REVISION);
}

#[test]
fn parses_multi_stream_hdr_mkv() {
    let raw = read_fixture("hdr_mkv.ffprobe.json");
    let analysis = FfprobeOutput::parse(&raw).unwrap();

    // The cover-art stream in front of the main video is skipped.
    assert_eq!(analysis.frame_analysis_video_index(), Some(1));

    let info = media_info_from_analysis(&analysis, &raw, &PixelFormats::default(), &[]);

    assert_eq!(info.container_format.as_deref(), Some("matroska,webm"));
    assert_eq!(info.video_format.as_deref(), Some("hevc"));
    assert_eq!(info.video_profile.as_deref(), Some("Main 10"));
    assert_eq!(info.video_bit_depth, 10);
    assert_eq!(info.video_bitrate, 15_123_456);
    assert_eq!((info.width, info.height), (3840, 2160));
    assert_eq!(info.video_fps, 23.976);
    assert_eq!(info.video_hdr_format, HdrFormat::DolbyVisionHdr10);
    assert_eq!(info.run_time, Duration::from_millis(42 * 60_000 + 11_360));
    assert_eq!(info.title.as_deref(), Some("Series Title S01E01"));

    // Audio ordered by stream index.
    assert_eq!(info.audio_streams.len(), 2);
    let first = &info.audio_streams[0];
    assert_eq!(first.format.as_deref(), Some("eac3"));
    // Untagged: no language (upstream v4 drops it from AudioLanguages).
    assert_eq!(first.language.as_deref(), None);
    assert_eq!(first.channels, 6);
    assert_eq!(first.channel_positions.as_deref(), Some("5.1(side)"));
    assert_eq!(first.bitrate, 640_000);
    assert_eq!(first.title.as_deref(), Some("Surround"));
    let second = &info.audio_streams[1];
    assert_eq!(second.language.as_deref(), Some("jpn"));
    assert_eq!(second.title.as_deref(), Some("Commentary"));
    assert_eq!(second.bitrate, 0);

    // Subtitles without a language are dropped; ordered by index.
    let subs: Vec<_> = info
        .subtitle_streams
        .iter()
        .map(|s| {
            (
                s.language.clone().unwrap(),
                s.format.clone().unwrap(),
                s.forced,
                s.hearing_impaired,
            )
        })
        .collect();
    assert_eq!(
        subs,
        vec![
            (
                "spa".to_string(),
                "hdmv_pgs_subtitle".to_string(),
                Some(false),
                Some(true)
            ),
            (
                "eng".to_string(),
                "subrip".to_string(),
                Some(true),
                Some(false)
            ),
        ]
    );
    assert_eq!(info.subtitle_streams[1].title.as_deref(), Some("Forced"));
}

#[test]
fn frame_side_data_refines_pq_hdr() {
    let raw = json!({
        "streams": [{
            "index": 0, "codec_type": "video", "codec_name": "hevc",
            "pix_fmt": "yuv420p10le", "color_primaries": "bt2020", "color_transfer": "smpte2084",
            "field_order": "tt", "r_frame_rate": "25/1", "duration": "0:00:30.000000"
        }],
        "format": { "format_name": "matroska,webm", "duration": "0:00:31.000000" }
    })
    .to_string();
    let analysis = FfprobeOutput::parse(&raw).unwrap();
    assert_eq!(analysis.frame_analysis_video_index(), Some(0));
    assert!(analysis.needs_deeper_probe());

    let without_frames = media_info_from_analysis(&analysis, &raw, &PixelFormats::default(), &[]);
    assert_eq!(without_frames.video_hdr_format, HdrFormat::Pq10);
    assert_eq!(without_frames.scan_type.as_deref(), Some("Interlaced"));
    assert_eq!(without_frames.run_time, Duration::from_secs(30));
    assert!(without_frames.audio_streams.is_empty());

    let frames: Vec<Map<String, Value>> = vec![
        json!({ "side_data_type": MASTERING_DISPLAY_METADATA })
            .as_object()
            .unwrap()
            .clone(),
        json!({ "side_data_type": HDR_DYNAMIC_METADATA_SMPTE2094 })
            .as_object()
            .unwrap()
            .clone(),
    ];
    let with_frames = media_info_from_analysis(&analysis, &raw, &PixelFormats::default(), &frames);
    assert_eq!(with_frames.video_hdr_format, HdrFormat::Hdr10Plus);
}

#[test]
fn tolerates_missing_and_odd_fields() {
    let raw = json!({
        "streams": [
            { "index": "0", "codec_type": "video", "width": "720", "bit_rate": 1000, "r_frame_rate": "0/0" },
            { "index": 1, "codec_type": "audio", "channels": 2, "channel_layout": "", "tags": { "BPS": "96000" } }
        ],
        "format": { }
    })
    .to_string();
    let analysis = FfprobeOutput::parse(&raw).unwrap();
    let info = media_info_from_analysis(&analysis, &raw, &PixelFormats::default(), &[]);

    assert_eq!(info.width, 720);
    assert_eq!(info.video_bitrate, 1000);
    assert_eq!(info.video_fps, 0.0);
    assert_eq!(info.video_bit_depth, 8);
    assert_eq!(info.run_time, Duration::ZERO);
    assert_eq!(info.audio_streams[0].bitrate, 96_000);
    assert!(analysis.needs_deeper_probe());

    assert!(FfprobeOutput::parse("not json").is_err());
}

#[test]
fn durations() {
    assert_eq!(
        parse_duration("0:00:10.563333"),
        Duration::from_millis(10_563)
    );
    assert_eq!(
        parse_duration("1:02:03.5"),
        Duration::from_millis(3_723_500)
    );
    assert_eq!(parse_duration("12.5"), Duration::from_millis(12_500));
    assert_eq!(parse_duration("N/A"), Duration::ZERO);
    assert_eq!(parse_duration(""), Duration::ZERO);
    assert_eq!(parse_duration("garbage"), Duration::ZERO);
}

#[test]
fn pixel_format_table() {
    let output = "\
Pixel formats:
I.... = Supported Input  format for conversion
FLAGS NAME            NB_COMPONENTS BITS_PER_PIXEL BIT_DEPTHS
-----
IO... yuv420p                3             12      8-8-8
IO... yuv420p10le            3             15      10-10-10
IO... yuva444p12le           4             48      12-12-12-12
I.... p010le                 3             15      10-10-10
";
    let formats = PixelFormats::parse(output);
    assert_eq!(formats.min_bit_depth("yuv420p"), Some(8));
    assert_eq!(formats.min_bit_depth("yuv420p10le"), Some(10));
    assert_eq!(formats.min_bit_depth("yuva444p12le"), Some(12));
    assert_eq!(formats.min_bit_depth("p010le"), Some(10));

    // Name-based fallback.
    let empty = PixelFormats::default();
    assert_eq!(empty.min_bit_depth("yuv422p10be"), Some(10));
    assert_eq!(empty.min_bit_depth("yuv420p12le"), Some(12));
    assert_eq!(empty.min_bit_depth("gray16le"), Some(16));
    assert_eq!(empty.min_bit_depth("yuvj420p"), Some(8));
    assert_eq!(empty.min_bit_depth("weird"), None);
}

#[test]
fn schema_revisions() {
    assert_eq!(MINIMUM_MEDIA_INFO_SCHEMA_REVISION, 14);
    assert_eq!(CURRENT_MEDIA_INFO_SCHEMA_REVISION, 14);
}

#[tokio::test]
async fn get_media_info_for_missing_file_is_an_error() {
    let reader = VideoFileInfoReader::new("ffprobe");
    let result = reader.get_media_info("/definitely/not/here.mkv").await;
    assert!(matches!(result, Err(MediaInfoError::FileNotFound(_))));
}

#[tokio::test]
async fn get_media_info_skips_disc_images_and_streams() {
    let temp = tempfile::tempdir().unwrap();
    let reader = VideoFileInfoReader::new("/nonexistent/ffprobe");
    for name in ["disc.iso", "stream.strm", "movie.VOB"] {
        let path = temp.path().join(name);
        std::fs::write(&path, "x").unwrap();
        let result = reader.get_media_info(path.to_str().unwrap()).await.unwrap();
        assert!(result.is_none(), "{name}");
    }
}

#[tokio::test]
async fn get_media_info_returns_none_when_ffprobe_is_missing() {
    let reader = VideoFileInfoReader::new("/nonexistent/ffprobe");
    let path = fixture("H264_sample.mp4");
    let path = path.to_str().unwrap();

    assert!(reader.get_media_info(path).await.unwrap().is_none());
    assert!(matches!(
        reader.probe(path).await,
        Err(MediaInfoError::Spawn(..))
    ));
    assert_eq!(reader.get_run_time(path).await, None);
}

/// Upstream `get_runtime` / `get_info` against the real sample (needs
/// ffprobe on PATH; skipped otherwise).
#[tokio::test]
async fn get_info_with_real_ffprobe() {
    if !ffprobe_available() {
        eprintln!("skipped: ffprobe not on PATH");
        return;
    }
    let reader = VideoFileInfoReader::default();
    let path = fixture("H264_sample.mp4");
    let path = path.to_str().unwrap();

    assert_eq!(reader.get_run_time(path).await.unwrap().as_secs(), 10);

    let info = reader.get_media_info(path).await.unwrap().unwrap();
    assert_h264_sample(&info);
}

/// Upstream `get_info_unicode`: the same file under a non-ASCII name.
#[tokio::test]
async fn get_info_unicode_with_real_ffprobe() {
    if !ffprobe_available() {
        eprintln!("skipped: ffprobe not on PATH");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("H264_Prüfung.mp4");
    std::fs::copy(fixture("H264_sample.mp4"), &path).unwrap();

    let info = VideoFileInfoReader::default()
        .get_media_info(path.to_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_h264_sample(&info);
}

#[tokio::test]
async fn invalid_media_file_yields_none() {
    if !ffprobe_available() {
        eprintln!("skipped: ffprobe not on PATH");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("broken.mkv");
    std::fs::write(&path, "this is not a video").unwrap();

    let reader = VideoFileInfoReader::default();
    assert!(reader
        .get_media_info(path.to_str().unwrap())
        .await
        .unwrap()
        .is_none());
}
