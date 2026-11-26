//! Finding a quality from a source and resolution
//! (upstream `NzbDrone.Core/Qualities/QualityFinder.cs`).

use super::types::{Quality, QualitySource};

/// Finds the quality with the given source and resolution, falling back to
/// the nearest match (`QualityFinder.FindBySourceAndResolution`).
pub fn find_by_source_and_resolution(source: QualitySource, resolution: i32) -> Quality {
    if let Some(quality) = Quality::all()
        .iter()
        .find(|q| q.source == source && q.resolution == resolution)
    {
        return *quality;
    }

    // Handle 576p releases that have a Television or Web source, so they
    // don't get rolled up to Bluray 576p.
    if resolution < 720 {
        match source {
            QualitySource::Television => return Quality::SDTV,
            QualitySource::Web => return Quality::WEBDL_480P,
            QualitySource::WebRip => return Quality::WEBRIP_480P,
            _ => {}
        }
    }

    let mut matching_resolution: Vec<Quality> = Quality::all()
        .iter()
        .copied()
        .filter(|q| q.resolution == resolution)
        .collect();
    // Stable, like LINQ `OrderBy`.
    matching_resolution.sort_by_key(|q| q.source as i32);

    matching_resolution
        .into_iter()
        .find(|q| q.source as i32 >= source as i32)
        .unwrap_or(Quality::UNKNOWN)
}
