//! Quality parsing from release and file names
//! (upstream `NzbDrone.Core/Parser/QualityParser.cs`).

use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};

use super::extensions::{file_extension, path_extension, quality_for_extension};
use super::finder::find_by_source_and_resolution;
use super::types::{Quality, QualityDetectionSource, QualityModel, QualitySource};

/// A resolution detected in a name (upstream `Parser.Resolution`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(i32)]
pub enum Resolution {
    #[default]
    Unknown = 0,
    R360p = 360,
    R480p = 480,
    R540p = 540,
    R576p = 576,
    R720p = 720,
    R1080p = 1080,
    R2160p = 2160,
}

impl Resolution {
    fn is_sd(self) -> bool {
        matches!(
            self,
            Resolution::R360p | Resolution::R480p | Resolution::R540p | Resolution::R576p
        )
    }
}

fn ci(pattern: &str) -> Regex {
    // The patterns are compile-time constants covered by tests.
    #[allow(clippy::expect_used)]
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .expect("valid quality regex")
}

fn cs(pattern: &str) -> Regex {
    // The patterns are compile-time constants covered by tests.
    #[allow(clippy::expect_used)]
    Regex::new(pattern).expect("valid quality regex")
}

fn fancy(pattern: &str) -> fancy_regex::Regex {
    // The patterns are compile-time constants covered by tests.
    #[allow(clippy::expect_used)]
    fancy_regex::Regex::new(pattern).expect("valid quality regex")
}

/// Needs lookahead (`BD(?!$)`, `WEB[. -](?!Rip)`), hence `fancy_regex`.
/// Upstream uses `IgnorePatternWhitespace`; the whitespace is stripped here.
static SOURCE_REGEX: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy(concat!(
        r"(?i)\b(?:",
        r"(?<bluray>BluRay|Blu-Ray|HD-?DVD|BDMux|BD(?!$))|",
        r"(?<webdl>WEB[-_. ]DL(?:mux)?|WEBDL|AmazonHD|AmazonSD|iTunesHD|MaxdomeHD|NetflixU?HD|WebHD|HBOMaxHD|DisneyHD|",
        r"[. ]WEB[. ](?:[xh][ .]?26[456]|AVC|HEVC|EAC3|DDP?[ .]?5[. ]1)|[. ](?-i:WEB)$|",
        r"(?:720|1080|2160)p[-. ]WEB[-. ]|[-. ]WEB[-. ](?:720|1080|2160)p|\b\s/\sWEB\s/\s\b|",
        r"(?:AMZN|ATVP|DP|NF)[. -]WEB[. -](?!Rip))|",
        r"(?<webrip>WebRip|Web-Rip|WEBMux)|",
        r"(?<hdtv>HDTV)|",
        r"(?<bdrip>BDRip|BDLight)|",
        r"(?<brrip>BRRip)|",
        r"(?<dvd>DVD|DVDRip|NTSC|PAL|xvidvd)|",
        r"(?<dsr>WS[-_. ]DSR|DSR)|",
        r"(?<pdtv>PDTV)|",
        r"(?<sdtv>SDTV)|",
        r"(?<tvrip>TVRip)",
        r")(?:\b|$|[ .])",
    ))
});

static RAW_HD_REGEX: LazyLock<Regex> = LazyLock::new(|| ci(r"\b(?P<rawhd>RawHD|Raw[-_. ]HD)\b"));

static MPEG2_REGEX: LazyLock<Regex> = LazyLock::new(|| cs(r"\b(?P<mpeg2>MPEG[-_. ]?2)\b"));

static PROPER_REGEX: LazyLock<Regex> = LazyLock::new(|| ci(r"\b(?P<proper>proper)\b"));

static REPACK_REGEX: LazyLock<Regex> = LazyLock::new(|| ci(r"\b(?P<repack>repack\d?|rerip\d?)\b"));

/// Upstream reuses the group name `version`; each branch gets its own here.
static VERSION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    ci(concat!(
        r"\d[-._ ]?v(?P<v1>\d)[-._ ]|\[v(?P<v2>\d)\]|repack(?P<v3>\d)|rerip(?P<v4>\d)|",
        r"(?:480|576|720|1080|2160)p[._ ]v(?P<v5>\d)",
    ))
});

static REAL_REGEX: LazyLock<Regex> = LazyLock::new(|| cs(r"\b(?P<real>REAL)\b"));

static RESOLUTION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    ci(concat!(
        r"\b(?:(?P<R360p>360p)|(?P<R480p>480p|480i|640x480|848x480)|(?P<R540p>540p)|(?P<R576p>576p)|",
        r"(?P<R720p>720p|1280x720|960p)|(?P<R1080p>1080p|1920x1080|1440p|FHD|1080i|4kto1080p)|",
        r"(?P<R2160p>2160p|3840x2160|4k[-_. ](?:UHD|HEVC|BD|H26[56])|(?:UHD|HEVC|BD|H26[56])[-_. ]4k))\b",
    ))
});

/// Handle cases where no resolution is in the release name (assume if UHD
/// then 4k) or resolution is non-standard.
static ALTERNATIVE_RESOLUTION_REGEX: LazyLock<Regex> =
    LazyLock::new(|| ci(r"\b(?P<R2160p>UHD)\b|(?P<R2160p_b>\[4K\])"));

static CODEC_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    ci(r"\b(?:(?P<x264>x264)|(?P<h264>h264)|(?P<xvidhd>XvidHD)|(?P<xvid>Xvid)|(?P<divx>divx))\b")
});

static OTHER_SOURCE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| ci(r"(?P<hdtv>HD[-_. ]TV)|(?P<sdtv>SD[-_. ]TV)"));

static ANIME_BLURAY_REGEX: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| fancy(r"(?i)bd(?:720|1080|2160)|(?<=[-_. (\[])bd(?=[-_. )\]])"));

static ANIME_WEB_DL_REGEX: LazyLock<Regex> = LazyLock::new(|| ci(r"\[WEB\]|[\[\(]WEB[ .]"));

static HIGH_DEF_PDTV_REGEX: LazyLock<Regex> = LazyLock::new(|| ci(r"hr[-_. ]ws"));

static REMUX_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    ci(concat!(
        r"(?:[_. ]|\d{4}p-|\bHybrid-)(?P<remux>(?:(BD|UHD)[-_. ]?)?Remux)\b|",
        r"(?P<remux2>(?:(BD|UHD)[-_. ]?)?Remux[_. ]\d{4}p)",
    ))
});

/// Source groups of [`SOURCE_REGEX`], in pattern order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceGroup {
    Bluray,
    WebDl,
    WebRip,
    Hdtv,
    BdRip,
    BrRip,
    Dvd,
    Dsr,
    Pdtv,
    Sdtv,
    TvRip,
}

const SOURCE_GROUPS: [(&str, SourceGroup); 11] = [
    ("bluray", SourceGroup::Bluray),
    ("webdl", SourceGroup::WebDl),
    ("webrip", SourceGroup::WebRip),
    ("hdtv", SourceGroup::Hdtv),
    ("bdrip", SourceGroup::BdRip),
    ("brrip", SourceGroup::BrRip),
    ("dvd", SourceGroup::Dvd),
    ("dsr", SourceGroup::Dsr),
    ("pdtv", SourceGroup::Pdtv),
    ("sdtv", SourceGroup::Sdtv),
    ("tvrip", SourceGroup::TvRip),
];

/// The source group of the last [`SOURCE_REGEX`] match (upstream takes
/// `Matches(...).LastOrDefault()`).
fn last_source_match(name: &str) -> Option<SourceGroup> {
    let caps = SOURCE_REGEX
        .captures_iter(name)
        // A regex engine error (backtrack limit) ends the scan, like no
        // further matches.
        .map_while(Result::ok)
        .last()?;
    SOURCE_GROUPS
        .iter()
        .find(|(group, _)| caps.name(group).is_some())
        .map(|(_, source)| *source)
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Parses the quality (source, resolution, revision) of a release or file
/// name (upstream `QualityParser.ParseQuality`).
///
/// Falls back to the file extension when the name alone gives no quality.
pub fn parse_quality(name: &str) -> QualityModel {
    if name.trim().is_empty() {
        return QualityModel::from(Quality::UNKNOWN);
    }

    let name = name.trim();
    let mut result = parse_quality_name(name);

    // Based on extension. On Linux the only invalid path character is NUL.
    if result.quality == Quality::UNKNOWN && !name.contains('\0') {
        result.quality = quality_for_extension(file_extension(name));
        result.source_detection_source = QualityDetectionSource::Extension;
        result.resolution_detection_source = QualityDetectionSource::Extension;
    }

    result
}

/// Parses the quality from the name only, without the extension fallback
/// for an unknown quality (upstream `QualityParser.ParseQualityName`).
pub fn parse_quality_name(name: &str) -> QualityModel {
    let normalized_name = name.replace('_', " ");
    let normalized_name = normalized_name.trim();
    let mut result = parse_quality_modifiers(name, normalized_name);

    if RAW_HD_REGEX.is_match(normalized_name) {
        result.source_detection_source = QualityDetectionSource::Name;
        result.resolution_detection_source = QualityDetectionSource::Name;
        result.quality = Quality::RAWHD;
        return result;
    }

    let source_match = last_source_match(normalized_name);
    let resolution = parse_resolution(normalized_name);
    let codec = CODEC_REGEX.captures(normalized_name);
    let codec_group = |group: &str| codec.as_ref().is_some_and(|c| c.name(group).is_some());
    let remux_match = REMUX_REGEX.is_match(normalized_name);

    if resolution != Resolution::Unknown {
        result.resolution_detection_source = QualityDetectionSource::Name;
    }

    if let Some(source) = source_match {
        result.source_detection_source = QualityDetectionSource::Name;

        let quality = match source {
            SourceGroup::Bluray => {
                if codec_group("xvid") || codec_group("divx") {
                    Quality::BLURAY_480P
                } else {
                    match resolution {
                        Resolution::R2160p if remux_match => Quality::BLURAY_2160P_REMUX,
                        Resolution::R2160p => Quality::BLURAY_2160P,
                        Resolution::R1080p if remux_match => Quality::BLURAY_1080P_REMUX,
                        Resolution::R1080p => Quality::BLURAY_1080P,
                        Resolution::R576p => Quality::BLURAY_576P,
                        Resolution::R360p | Resolution::R480p | Resolution::R540p => {
                            Quality::BLURAY_480P
                        }
                        // Treat a remux without a source as 1080p, not 720p.
                        // 720p remux should fallback as 720p BluRay
                        Resolution::Unknown if remux_match => Quality::BLURAY_1080P_REMUX,
                        _ => Quality::BLURAY_720P,
                    }
                }
            }
            SourceGroup::WebDl => match resolution {
                Resolution::R2160p => Quality::WEBDL_2160P,
                Resolution::R1080p => Quality::WEBDL_1080P,
                Resolution::R720p => Quality::WEBDL_720P,
                _ if name.contains("[WEBDL]") => Quality::WEBDL_720P,
                _ => Quality::WEBDL_480P,
            },
            SourceGroup::WebRip => match resolution {
                Resolution::R2160p => Quality::WEBRIP_2160P,
                Resolution::R1080p => Quality::WEBRIP_1080P,
                Resolution::R720p => Quality::WEBRIP_720P,
                _ => Quality::WEBRIP_480P,
            },
            SourceGroup::Hdtv => {
                if MPEG2_REGEX.is_match(normalized_name) {
                    Quality::RAWHD
                } else {
                    match resolution {
                        Resolution::R2160p => Quality::HDTV_2160P,
                        Resolution::R1080p => Quality::HDTV_1080P,
                        Resolution::R720p => Quality::HDTV_720P,
                        _ if name.contains("[HDTV]") => Quality::HDTV_720P,
                        _ => Quality::SDTV,
                    }
                }
            }
            SourceGroup::BdRip | SourceGroup::BrRip => match resolution {
                Resolution::R720p => Quality::BLURAY_720P,
                Resolution::R1080p => Quality::BLURAY_1080P,
                Resolution::R2160p => Quality::BLURAY_2160P,
                _ => Quality::BLURAY_480P,
            },
            SourceGroup::Dvd => Quality::DVD,
            SourceGroup::Pdtv | SourceGroup::Sdtv | SourceGroup::Dsr | SourceGroup::TvRip => {
                if resolution == Resolution::R1080p
                    || contains_ignore_case(normalized_name, "1080p")
                {
                    Quality::HDTV_1080P
                } else if resolution == Resolution::R720p
                    || contains_ignore_case(normalized_name, "720p")
                {
                    Quality::HDTV_720P
                } else if HIGH_DEF_PDTV_REGEX.is_match(normalized_name) {
                    result.resolution_detection_source = QualityDetectionSource::Name;
                    Quality::HDTV_720P
                } else {
                    Quality::SDTV
                }
            }
        };

        result.quality = quality;
        return result;
    }

    if remux_match && resolution != Resolution::Unknown {
        result.source_detection_source = QualityDetectionSource::Unknown;

        let quality = match resolution {
            Resolution::R480p => Some(Quality::BLURAY_480P),
            Resolution::R720p => Some(Quality::BLURAY_720P),
            Resolution::R2160p => Some(Quality::BLURAY_2160P_REMUX),
            Resolution::R1080p => Some(Quality::BLURAY_1080P_REMUX),
            _ => None,
        };

        if let Some(quality) = quality {
            result.quality = quality;
            return result;
        }
    }

    // Anime Bluray matching
    if ANIME_BLURAY_REGEX
        .is_match(normalized_name)
        .unwrap_or(false)
    {
        result.source_detection_source = QualityDetectionSource::Name;

        if resolution.is_sd() || contains_ignore_case(normalized_name, "480p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::DVD;
            return result;
        }

        if resolution == Resolution::R1080p || contains_ignore_case(normalized_name, "1080p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = if remux_match {
                Quality::BLURAY_1080P_REMUX
            } else {
                Quality::BLURAY_1080P
            };
            return result;
        }

        if resolution == Resolution::R2160p || contains_ignore_case(normalized_name, "2160p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = if remux_match {
                Quality::BLURAY_2160P_REMUX
            } else {
                Quality::BLURAY_2160P
            };
            return result;
        }

        // Treat a remux without a source as 1080p, not 720p.
        // 720p remux should fallback as 720p BluRay
        result.quality = if remux_match && resolution != Resolution::R720p {
            Quality::BLURAY_1080P_REMUX
        } else {
            Quality::BLURAY_720P
        };
        return result;
    }

    if ANIME_WEB_DL_REGEX.is_match(normalized_name) {
        result.source_detection_source = QualityDetectionSource::Name;

        if resolution.is_sd() || contains_ignore_case(normalized_name, "480p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::WEBDL_480P;
            return result;
        }

        if resolution == Resolution::R1080p || contains_ignore_case(normalized_name, "1080p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::WEBDL_1080P;
            return result;
        }

        if resolution == Resolution::R2160p || contains_ignore_case(normalized_name, "2160p") {
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::WEBDL_2160P;
            return result;
        }

        result.quality = Quality::WEBDL_720P;
        return result;
    }

    if resolution != Resolution::Unknown {
        let mut source = QualitySource::Unknown;

        if remux_match {
            result.source_detection_source = QualityDetectionSource::Name;
            source = QualitySource::BlurayRaw;
        } else {
            let quality = quality_for_extension(path_extension(name));
            if quality != Quality::UNKNOWN {
                result.source_detection_source = QualityDetectionSource::Extension;
                source = quality.source;
            }
        }

        let (fallback, target) = match resolution {
            Resolution::R2160p => (Quality::HDTV_2160P, 2160),
            Resolution::R1080p => (Quality::HDTV_1080P, 1080),
            Resolution::R720p => (Quality::HDTV_720P, 720),
            _ => (Quality::SDTV, 480),
        };

        result.resolution_detection_source = QualityDetectionSource::Name;
        result.quality = if source == QualitySource::Unknown {
            fallback
        } else {
            find_by_source_and_resolution(source, target)
        };
        return result;
    }

    if codec_group("x264") {
        result.quality = Quality::SDTV;
        return result;
    }

    if normalized_name.contains("848x480") {
        result.resolution_detection_source = QualityDetectionSource::Name;

        if normalized_name.contains("dvd") {
            result.source_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::DVD;
        } else if contains_ignore_case(normalized_name, "bluray") {
            result.source_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::BLURAY_480P;
        } else {
            result.quality = Quality::SDTV;
        }

        return result;
    }

    if contains_ignore_case(normalized_name, "1280x720") {
        result.resolution_detection_source = QualityDetectionSource::Name;

        if contains_ignore_case(normalized_name, "bluray") {
            result.source_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::BLURAY_720P;
        } else {
            result.quality = Quality::HDTV_720P;
        }

        return result;
    }

    if contains_ignore_case(normalized_name, "1920x1080") {
        result.resolution_detection_source = QualityDetectionSource::Name;

        if contains_ignore_case(normalized_name, "bluray") {
            result.source_detection_source = QualityDetectionSource::Name;
            result.quality = Quality::BLURAY_1080P;
        } else {
            result.quality = Quality::HDTV_1080P;
        }

        return result;
    }

    for (needle, quality) in [
        ("bluray720p", Quality::BLURAY_720P),
        ("bluray1080p", Quality::BLURAY_1080P),
        ("bluray2160p", Quality::BLURAY_2160P),
    ] {
        if contains_ignore_case(normalized_name, needle) {
            result.source_detection_source = QualityDetectionSource::Name;
            result.resolution_detection_source = QualityDetectionSource::Name;
            result.quality = quality;
            return result;
        }
    }

    let other_source_match = other_source_match(normalized_name);

    if other_source_match != Quality::UNKNOWN {
        result.source_detection_source = QualityDetectionSource::Name;
        result.quality = other_source_match;
    }

    result
}

/// Parses the resolution from a (normalised) name.
pub fn parse_resolution(name: &str) -> Resolution {
    if let Some(caps) = RESOLUTION_REGEX.captures(name) {
        const GROUPS: [(&str, Resolution); 7] = [
            ("R360p", Resolution::R360p),
            ("R480p", Resolution::R480p),
            ("R540p", Resolution::R540p),
            ("R576p", Resolution::R576p),
            ("R720p", Resolution::R720p),
            ("R1080p", Resolution::R1080p),
            ("R2160p", Resolution::R2160p),
        ];
        if let Some((_, resolution)) = GROUPS.iter().find(|(g, _)| caps.name(g).is_some()) {
            return *resolution;
        }
    }

    if ALTERNATIVE_RESOLUTION_REGEX.is_match(name) {
        return Resolution::R2160p;
    }

    Resolution::Unknown
}

fn other_source_match(name: &str) -> Quality {
    match OTHER_SOURCE_REGEX.captures(name) {
        Some(caps) if caps.name("sdtv").is_some() => Quality::SDTV,
        Some(caps) if caps.name("hdtv").is_some() => Quality::HDTV_720P,
        _ => Quality::UNKNOWN,
    }
}

fn parse_quality_modifiers(name: &str, normalized_name: &str) -> QualityModel {
    let mut result = QualityModel::from(Quality::UNKNOWN);

    let version: Option<i32> = VERSION_REGEX.captures(normalized_name).and_then(|caps| {
        ["v1", "v2", "v3", "v4", "v5"]
            .iter()
            .find_map(|g| caps.name(g))
            .and_then(|m| m.as_str().parse().ok())
    });

    if let Some(version) = version {
        result.revision.version = version;
        result.revision_detection_source = QualityDetectionSource::Name;
    }

    let bumped = version.map_or(2, |v| v + 1);

    if PROPER_REGEX.is_match(normalized_name) {
        result.revision.version = bumped;
        result.revision_detection_source = QualityDetectionSource::Name;
    }

    if REPACK_REGEX.is_match(normalized_name) {
        result.revision.version = bumped;
        result.revision.is_repack = true;
        result.revision_detection_source = QualityDetectionSource::Name;
    }

    // Upstream TODO: only treat it as a real if it comes AFTER the
    // season/episode number.
    let real_count = REAL_REGEX.find_iter(name).count();
    if real_count > 0 {
        result.revision.real = i32::try_from(real_count).unwrap_or(i32::MAX);
        result.revision_detection_source = QualityDetectionSource::Name;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_regexes_compile() {
        LazyLock::force(&SOURCE_REGEX);
        LazyLock::force(&RAW_HD_REGEX);
        LazyLock::force(&MPEG2_REGEX);
        LazyLock::force(&PROPER_REGEX);
        LazyLock::force(&REPACK_REGEX);
        LazyLock::force(&VERSION_REGEX);
        LazyLock::force(&REAL_REGEX);
        LazyLock::force(&RESOLUTION_REGEX);
        LazyLock::force(&ALTERNATIVE_RESOLUTION_REGEX);
        LazyLock::force(&CODEC_REGEX);
        LazyLock::force(&OTHER_SOURCE_REGEX);
        LazyLock::force(&ANIME_BLURAY_REGEX);
        LazyLock::force(&ANIME_WEB_DL_REGEX);
        LazyLock::force(&HIGH_DEF_PDTV_REGEX);
        LazyLock::force(&REMUX_REGEX);
    }

    #[test]
    fn real_is_counted_case_sensitively() {
        let q = parse_quality("Series.S01E01.REAL.REAL.PROPER.720p.HDTV.x264-GRP");
        assert_eq!(q.revision.real, 2);
        assert_eq!(q.revision.version, 2);
        assert_eq!(
            parse_quality("Series.S01E01.real.720p.HDTV").revision.real,
            0
        );
    }

    #[test]
    fn bd_at_end_is_not_a_source() {
        assert_eq!(last_source_match("Series S01E01 BD"), None);
        assert_eq!(
            last_source_match("Series S01E01 BD 1080p"),
            Some(SourceGroup::Bluray)
        );
    }
}
