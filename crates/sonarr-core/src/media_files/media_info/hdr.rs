//! HDR format detection (upstream `VideoFileInfoReader.GetHdrFormat` and
//! `FFMpegCoreSideDataTypes`).

use crate::models::HdrFormat;

use super::ffprobe::SideData;

/// `FFMpegCoreSideDataTypes.DoviConfigurationRecordSideData`.
pub const DOVI_CONFIGURATION_RECORD: &str = "DOVI configuration record";
/// `FFMpegCoreSideDataTypes.HdrDynamicMetadataSpmte2094`.
pub const HDR_DYNAMIC_METADATA_SMPTE2094: &str = "HDR Dynamic Metadata SMPTE2094-40 (HDR10+)";
/// `FFMpegCoreSideDataTypes.MasteringDisplayMetadata`.
pub const MASTERING_DISPLAY_METADATA: &str = "Mastering display metadata";
/// `FFMpegCoreSideDataTypes.ContentLightLevelMetadata`.
pub const CONTENT_LIGHT_LEVEL_METADATA: &str = "Content light level metadata";

const VALID_HDR_COLOUR_PRIMARIES: &[&str] = &["bt2020"];
/// HLG transfer functions.
pub const HLG_TRANSFER_FUNCTIONS: &[&str] = &["arib-std-b67"];
/// PQ transfer functions.
pub const PQ_TRANSFER_FUNCTIONS: &[&str] = &["smpte2084"];

fn find_side_data<'a>(side_data: &'a [SideData], name: &str) -> Option<&'a SideData> {
    side_data.iter().find(|item| {
        item.get("side_data_type")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case(name))
    })
}

/// Upstream `GetHdrFormat`.
pub fn get_hdr_format(
    bit_depth: i32,
    color_primaries: Option<&str>,
    transfer_function: Option<&str>,
    side_data: &[SideData],
) -> HdrFormat {
    if bit_depth < 10 {
        return HdrFormat::None;
    }

    if let Some(dovi) = find_side_data(side_data, DOVI_CONFIGURATION_RECORD) {
        let has_hdr10_plus = find_side_data(side_data, HDR_DYNAMIC_METADATA_SMPTE2094).is_some();
        let compatibility_id = dovi
            .get("dv_bl_signal_compatibility_id")
            .and_then(|v| v.as_i64());

        return match compatibility_id {
            Some(1) | Some(6) if has_hdr10_plus => HdrFormat::DolbyVisionHdr10Plus,
            Some(1) | Some(6) => HdrFormat::DolbyVisionHdr10,
            Some(2) => HdrFormat::DolbyVisionSdr,
            Some(4) => HdrFormat::DolbyVisionHlg,
            _ => HdrFormat::DolbyVision,
        };
    }

    let (Some(primaries), Some(transfer)) = (color_primaries, transfer_function) else {
        return HdrFormat::None;
    };

    if !VALID_HDR_COLOUR_PRIMARIES.contains(&primaries) {
        return HdrFormat::None;
    }

    if HLG_TRANSFER_FUNCTIONS.contains(&transfer) {
        return HdrFormat::Hlg10;
    }

    if PQ_TRANSFER_FUNCTIONS.contains(&transfer) {
        if find_side_data(side_data, HDR_DYNAMIC_METADATA_SMPTE2094).is_some() {
            return HdrFormat::Hdr10Plus;
        }

        if find_side_data(side_data, MASTERING_DISPLAY_METADATA).is_some()
            || find_side_data(side_data, CONTENT_LIGHT_LEVEL_METADATA).is_some()
        {
            return HdrFormat::Hdr10;
        }

        return HdrFormat::Pq10;
    }

    HdrFormat::None
}
