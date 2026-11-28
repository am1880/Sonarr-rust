//! Port of upstream `MediaFiles/MediaInfo/MediaInfoFormatterTests/*`.

use pretty_assertions::assert_eq;
use sonarr_core::models::{HdrFormat, MediaInfo, MediaInfoAudioStream};
use sonarr_core::naming::media_info_format::{
    format_audio_codec, format_video_codec, format_video_dynamic_range,
    format_video_dynamic_range_type,
};

const SCENE_NAME: &str = "My.Series.S01E01-Sonarr";

fn opt(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn should_format_audio_format() {
    for ((format, codec_id, profile), scene, expected) in [
        (
            ("mp2", "", ""),
            "droned.s01e03.swedish.720p.hdtv.x264-prince",
            "MP2",
        ),
        (("vorbis", "", ""), "DB Super HDTV", "Vorbis"),
        (("pcm_s16le", "", ""), "DW DVDRip XviD-idTV, ", "PCM"),
        (("truehd", "", ""), "", "TrueHD"),
        (("truehd", "", ""), "TrueHD", "TrueHD"),
        (("truehd", "thd+", ""), "Atmos", "TrueHD Atmos"),
        (("truehd", "thd+", ""), "TrueHD.Atmos.7.1", "TrueHD Atmos"),
        (("truehd", "thd+", ""), "", "TrueHD Atmos"),
        (
            ("truehd", "", "Dolby TrueHD + Dolby Atmos"),
            "Atmos",
            "TrueHD Atmos",
        ),
        (
            ("truehd", "", "Dolby TrueHD + Dolby Atmos"),
            "TrueHD.Atmos.7.1",
            "TrueHD Atmos",
        ),
        (
            ("truehd", "", "Dolby TrueHD + Dolby Atmos"),
            "",
            "TrueHD Atmos",
        ),
        (("wmav1", "", ""), "Droned.wmv", "WMA"),
        (("wmav2", "", ""), "B.N.S04E18.720p.WEB-DL", "WMA"),
        (("opus", "", ""), "Roadkill Ep3x11 - YouTube.webm", "Opus"),
        (("mp3", "", ""), "climbing.mp4", "MP3"),
        (("dts", "", "DTS-HD MA"), "DTS-HD.MA", "DTS-HD MA"),
        (("dts", "", "DTS:X"), "DTS-X", "DTS-X"),
        (("dts", "", "DTS-HD MA + DTS:X"), "DTS-X", "DTS-X"),
        (("dts", "", "DTS-HD MA + DTS:X IMAX"), "DTS-X", "DTS-X"),
        (("dts", "", "DTS-HD MA"), "DTS-HD.MA", "DTS-HD MA"),
        (("dts", "", "DTS-ES"), "DTS-ES", "DTS-ES"),
        (("dts", "", "DTS-ES"), "DTS", "DTS-ES"),
        (("dts", "", "DTS-HD HRA"), "DTSHD-HRA", "DTS-HD HRA"),
        (("dts", "", "DTS"), "DTS", "DTS"),
        (("eac3", "ec+3", ""), "EAC3.Atmos", "EAC3 Atmos"),
        (
            ("eac3", "", "Dolby Digital Plus + Dolby Atmos"),
            "EAC3.Atmos",
            "EAC3 Atmos",
        ),
        (("eac3", "", ""), "DDP5.1", "EAC3"),
        (("ac3", "", ""), "DD5.1", "AC3"),
        (("aac", "", ""), "AAC2.0", "AAC"),
        (("aac", "", "HE-AAC"), "AAC2.0", "HE-AAC"),
        (("aac", "", "xHE-AAC"), "AAC2.0", "xHE-AAC"),
        (("adpcm_ima_qt", "", ""), "Custom?", "PCM"),
        (("adpcm_ms", "", ""), "Custom", "PCM"),
    ] {
        let stream = MediaInfoAudioStream {
            format: opt(format),
            codec_id: opt(codec_id),
            profile: opt(profile),
            ..Default::default()
        };
        assert_eq!(
            format_audio_codec(Some(&stream), scene),
            expected,
            "{format} {codec_id} {profile} {scene}"
        );
    }
}

#[test]
fn should_return_audio_format_by_default() {
    let stream = MediaInfoAudioStream {
        format: opt("Other Audio Format"),
        codec_id: opt("Other Audio Codec"),
        ..Default::default()
    };
    assert_eq!(
        format_audio_codec(Some(&stream), SCENE_NAME),
        "Other Audio Format"
    );
}

#[test]
fn should_return_empty_if_audio_stream_is_null() {
    assert_eq!(format_audio_codec(None, SCENE_NAME), "");
}

fn video(format: &str, codec_id: &str) -> MediaInfo {
    MediaInfo {
        video_format: opt(format),
        video_codec_id: opt(codec_id),
        ..Default::default()
    }
}

#[test]
fn should_format_video_format() {
    for ((format, codec_id), scene, expected) in [
        (
            ("mpeg2video", ""),
            "Droned.S01E02.1080i.HDTV.DD5.1.MPEG2-NTb",
            "MPEG2",
        ),
        (("mpeg2video", ""), "", "MPEG2"),
        (
            ("mpeg1video", ""),
            "The.Simpsons.S13E04.INTERNAL-ANiVCD.mpg",
            "MPEG",
        ),
        (("vc1", "WVC1"), "B.N.S04E18.720p.WEB-DL", "VC1"),
        (("vc1", "V_MS/VFW/FOURCC/WVC1"), "", "VC1"),
        (
            ("vc1", "WMV3"),
            "It's Always Sunny S07E13 The Gang's RevengeHDTV.XviD-2HD.avi",
            "VC1",
        ),
        (
            ("h264", "V.MPEG4/ISO/AVC"),
            "pd.2015.S03E08.720p.iP.WEBRip.AAC2.0.H264-BTW",
            "h264",
        ),
        (
            ("h264", "V_MPEG4/ISO/AVC"),
            "Resistance.2019.S01E03.1080p.RTE.WEB-DL.AAC2.0.x264-RTN",
            "x264",
        ),
        (("wmv1", "WMV1"), "Droned.wmv", "WMV"),
        (("wmv2", "WMV2"), "Droned.wmv", "WMV"),
        (("mpeg4", "XVID"), "", "XviD"),
        // ffprobe reports XviD AVIs as `xvid`; upstream 4.0.20 formats that
        // as "" (case-sensitive comparison).
        (("mpeg4", "xvid"), "Show.S01E06.DVDRip.XviD-GRP.avi", ""),
        (("mpeg4", "DIVX"), "", "DivX"),
        (("mpeg4", "divx"), "", "DivX"),
        (("mpeg4", "DIV3"), "spsm.dvdrip.divx.avi'.", "DivX"),
        (
            ("msmpeg4", "DIV3"),
            "Exit the Dragon, Enter the Tiger (1976) 360p MPEG Audio.avi",
            "DivX",
        ),
        (
            ("msmpeg4v2", "DIV3"),
            "Exit the Dragon, Enter the Tiger (1976) 360p MPEG Audio.avi",
            "DivX",
        ),
        (
            ("msmpeg4v3", "DIV3"),
            "Exit the Dragon, Enter the Tiger (1976) 360p MPEG Audio.avi",
            "DivX",
        ),
        (
            ("vp6f", "4"),
            "Top Gear - S12E01 - Lorries - SD TV.flv",
            "VP6",
        ),
        (
            ("vp6", "4"),
            "Top Gear - S12E01 - Lorries - SD TV.flv",
            "VP6",
        ),
        (("vp7", "VP70"), "Sweet Seymour.avi", "VP7"),
        (("vp8", "V_VP8"), "Dick.mkv", "VP8"),
        (("vp9", "V_VP9"), "Roadkill Ep3x11 - YouTube.webm", "VP9"),
        (
            ("h264", "x264"),
            "Ghost Advent - S04E05 - Stanley Hotel SDTV.avi",
            "x264",
        ),
        (
            ("hevc", "V_MPEGH/ISO/HEVC"),
            "The BBT S11E12 The Matrimonial Metric 1080p 10bit AMZN WEB-DL",
            "h265",
        ),
        (("mpeg4", "mp4v-20"), "", ""),
        (
            ("mpeg4", "XVID"),
            "American.Chopper.S06E07.Mountain.Creek.Bike.DSR.XviD-KRS",
            "XviD",
        ),
        (("rpza", "V_QUICKTIME"), "Custom", ""),
        (("mpeg4", "FMP4"), "", ""),
        (("mpeg4", "MP42"), "", ""),
        (
            ("mpeg4", "mp43"),
            "Bubble.Guppies.S01E13.480p.WEB-DL.H.264-BTN-Custom",
            "",
        ),
        (("vvc", ""), "", "h266"),
        (
            ("vvc", ""),
            "Droned.S01E02.1080p.WEB-DL.DD5.1.VVC-NTb",
            "VVC",
        ),
        (
            ("vvc", ""),
            "Droned.S01E02.1080p.WEB-DL.DD5.1.H266-NTb",
            "h266",
        ),
        (
            ("vvc", "x266"),
            "Droned.S01E02.1080p.WEB-DL.DD5.1.H266-NTb",
            "x266",
        ),
    ] {
        assert_eq!(
            format_video_codec(Some(&video(format, codec_id)), Some(scene)),
            expected,
            "{format} {codec_id} {scene}"
        );
    }
}

#[test]
fn should_format_video_format_fallbacks() {
    for ((format, codec_id), scene, expected) in [
        (("h264", "x264"), "Some.Video.S01E01.h264", "x264"),
        (("hevc", "x265"), "Some.Video.S01E01.h265", "x265"),
        (("vvc", "x266"), "Some.Video.S01E01.h266", "x266"),
        (("h264", ""), "Some.Video.S01E01.x264", "x264"),
        (("hevc", ""), "Some.Video.S01E01.x265", "x265"),
        (("vvc", ""), "Some.Video.S01E01.x266", "x266"),
        (("h264", ""), "Some.Video.S01E01", "h264"),
        (("hevc", ""), "Some.Video.S01E01", "h265"),
        (("vvc", ""), "Some.Video.S01E01", "h266"),
    ] {
        assert_eq!(
            format_video_codec(Some(&video(format, codec_id)), Some(scene)),
            expected,
            "{format} {codec_id} {scene}"
        );
    }
}

#[test]
fn should_return_video_format_by_default() {
    let info = MediaInfo {
        video_format: opt("VideoCodec"),
        ..Default::default()
    };
    assert_eq!(format_video_codec(Some(&info), None), "VideoCodec");
}

#[test]
fn should_return_empty_if_video_stream_is_null() {
    assert_eq!(format_video_codec(None, None), "");
}

#[test]
fn should_format_video_dynamic_range() {
    for (format, expected) in [
        (HdrFormat::None, ""),
        (HdrFormat::Hlg10, "HDR"),
        (HdrFormat::Pq10, "HDR"),
        (HdrFormat::Hdr10, "HDR"),
        (HdrFormat::Hdr10Plus, "HDR"),
        (HdrFormat::DolbyVision, "HDR"),
    ] {
        let info = MediaInfo {
            video_hdr_format: format,
            schema_revision: 8,
            ..Default::default()
        };
        assert_eq!(format_video_dynamic_range(&info), expected, "{format:?}");
    }
}

#[test]
fn should_format_video_dynamic_range_type() {
    for (format, expected) in [
        (HdrFormat::None, ""),
        (HdrFormat::Hlg10, "HLG"),
        (HdrFormat::Pq10, "PQ"),
        (HdrFormat::Hdr10, "HDR10"),
        (HdrFormat::Hdr10Plus, "HDR10Plus"),
        (HdrFormat::DolbyVision, "DV"),
        (HdrFormat::DolbyVisionHdr10, "DV HDR10"),
        (HdrFormat::DolbyVisionHdr10Plus, "DV HDR10Plus"),
        (HdrFormat::DolbyVisionHlg, "DV HLG"),
        (HdrFormat::DolbyVisionSdr, "DV SDR"),
    ] {
        let info = MediaInfo {
            video_hdr_format: format,
            schema_revision: 9,
            ..Default::default()
        };
        assert_eq!(
            format_video_dynamic_range_type(&info),
            expected,
            "{format:?}"
        );
    }
}
