//! Pixel format bit depths (FFMpegCore `FFProbe.TryGetPixelFormat`, which
//! reads `ffprobe -pix_fmts`).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// Minimum component bit depth per pixel format name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PixelFormats {
    depths: HashMap<String, i32>,
}

impl PixelFormats {
    /// Parses `ffprobe -pix_fmts` output (`FLAGS NAME NB_COMPONENTS
    /// BITS_PER_PIXEL BIT_DEPTHS`).
    pub fn parse(output: &str) -> Self {
        let depths = output
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 5 || fields[0].len() != 5 {
                    return None;
                }
                let name = fields[1];
                let min = fields[4]
                    .split('-')
                    .filter_map(|d| d.parse::<i32>().ok())
                    .min()?;
                Some((name.to_string(), min))
            })
            .collect();
        Self { depths }
    }

    /// Whether any formats are known.
    pub fn is_empty(&self) -> bool {
        self.depths.is_empty()
    }

    /// The smallest component bit depth of `format`. Unknown formats fall
    /// back to the depth encoded in their name (`yuv420p10le` -> 10).
    pub fn min_bit_depth(&self, format: &str) -> Option<i32> {
        self.depths
            .get(format)
            .copied()
            .or_else(|| bit_depth_from_name(format))
    }
}

static NAME_DEPTH: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:[a-z]+\d*p|p0?|gray|gbrp|gbrap|yuva?\d{3}p)(\d{1,2})(?:le|be)?$").ok()
});

/// Best-effort bit depth from a pixel format name, for when the
/// `-pix_fmts` table is unavailable. `None` for names it does not know.
pub fn bit_depth_from_name(format: &str) -> Option<i32> {
    match format {
        "yuv420p" | "yuvj420p" | "yuv422p" | "yuvj422p" | "yuv444p" | "yuvj444p" | "yuv410p"
        | "yuv411p" | "yuv440p" | "nv12" | "nv21" | "nv16" | "gray" | "rgb24" | "bgr24"
        | "rgba" | "bgra" | "argb" | "abgr" | "gbrp" | "yuva420p" | "yuyv422" | "uyvy422"
        | "pal8" => return Some(8),
        "p010le" | "p010be" | "p210le" | "p210be" | "p410le" | "p410be" => return Some(10),
        "p012le" | "p012be" => return Some(12),
        "p016le" | "p016be" => return Some(16),
        _ => {}
    }

    NAME_DEPTH
        .as_ref()?
        .captures(format)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse().ok())
        .filter(|d| (8..=32).contains(d))
}
