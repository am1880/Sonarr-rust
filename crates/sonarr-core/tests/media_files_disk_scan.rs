//! Ports of the file-filtering cases of upstream
//! `NzbDrone.Core.Test/MediaFiles/DiskScanServiceTests/ScanFixture.cs`
//! (what reaches `GetImportDecisions` / `SeriesScannedEvent`), and of
//! `MediaFileExtensions` / `FileExtensions`.

mod disk_support;

use std::sync::Arc;

use disk_support::{os_agnostic, FakeDisk};
use sonarr_core::disk::path_ext::combine_all;
use sonarr_core::media_files::disk_scan::{
    filter_paths, filtered_sub_folder_matches, get_non_video_files, get_video_files,
    select_non_video_files, select_video_files,
};
use sonarr_core::media_files::extensions::*;
use sonarr_core::Quality;

fn series_path() -> String {
    os_agnostic(r"C:\Test\TV\Series")
}

fn p(series: &str, parts: &[&str]) -> String {
    let mut all = vec![series];
    all.extend_from_slice(parts);
    os_agnostic(&combine_all(all))
}

/// What upstream's `Scan` passes to `GetImportDecisions`.
fn import_candidates(series: &str, files: Vec<String>) -> Vec<String> {
    filter_paths(series, select_video_files(files), true)
}

/// What upstream's `Scan` reports as possible extra files.
fn possible_extra_files(series: &str, files: Vec<String>) -> Vec<String> {
    filter_paths(series, select_non_video_files(files), true)
}

#[test]
fn should_not_scan_various_extras_subfolders() {
    let s = series_path();
    let files = vec![
        p(&s, &["Behind the Scenes", "file1.mkv"]),
        p(&s, &["Deleted Scenes", "file2.mkv"]),
        p(&s, &["Featurettes", "file3.mkv"]),
        p(&s, &["Interviews", "file4.mkv"]),
        p(&s, &["Samples", "file5.mkv"]),
        p(&s, &["Scenes", "file6.mkv"]),
        p(&s, &["Shorts", "file7.mkv"]),
        p(&s, &["Trailers", "file8.mkv"]),
        p(&s, &["Other", "file9.mkv"]),
        p(
            &s,
            &["Series Title S01E01 (1080p BluRay x265 10bit Tigole).mkv"],
        ),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_featurettes_subfolders() {
    let s = series_path();
    let files = vec![
        p(&s, &["Featurettes", "An Epic Reborn.mkv"]),
        p(&s, &["Featurettes", "Deleted & Alternate Scenes.mkv"]),
        p(&s, &["Featurettes", "En Garde - Multi-Angle Dailies.mkv"]),
        p(
            &s,
            &[
                "Featurettes",
                "Layer-By-Layer - Sound Design - Multiple Audio.mkv",
            ],
        ),
        p(
            &s,
            &["Series Title S01E01 (1080p BluRay x265 10bit Tigole).mkv"],
        ),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_find_files_at_root_of_series_folder() {
    let s = series_path();
    let files = vec![p(&s, &["file1.mkv"]), p(&s, &["s01e01.mkv"])];
    assert_eq!(import_candidates(&s, files).len(), 2);
}

#[test]
fn should_not_scan_extras_subfolder() {
    let s = series_path();
    let files = vec![
        p(&s, &["EXTRAS", "file1.mkv"]),
        p(&s, &["Extras", "file2.mkv"]),
        p(&s, &["EXTRAs", "file3.mkv"]),
        p(&s, &["ExTrAs", "file4.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_apple_double_subfolder() {
    let s = series_path();
    let files = vec![
        p(&s, &[".AppleDouble", "file1.mkv"]),
        p(&s, &[".appledouble", "file2.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_scan_extras_series_and_subfolders() {
    let s = os_agnostic(r"C:\Test\TV\Extras");
    let files = vec![
        p(&s, &["Extras", "file1.mkv"]),
        p(&s, &[".AppleDouble", "file2.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
        p(&s, &["Season 1", "s01e02.mkv"]),
        p(&s, &["Season 2", "s02e01.mkv"]),
        p(&s, &["Season 2", "s02e02.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 4);
}

#[test]
fn should_not_scan_subfolders_that_start_with_period() {
    let s = series_path();
    let files = vec![
        p(&s, &[".@__thumb", "file1.mkv"]),
        p(&s, &[".@__THUMB", "file2.mkv"]),
        p(&s, &[".hidden", "file2.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_scan_files_that_start_with_period() {
    let s = series_path();
    let files = vec![p(&s, &["Season 1", ".s01e01.mkv"])];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_subfolder_of_season_folder_that_starts_with_a_period() {
    let s = series_path();
    let files = vec![
        p(&s, &["Season 1", ".@__thumb", "file1.mkv"]),
        p(&s, &["Season 1", ".@__THUMB", "file2.mkv"]),
        p(&s, &["Season 1", ".hidden", "file2.mkv"]),
        p(&s, &["Season 1", ".AppleDouble", "s01e01.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_synology_ea_dir() {
    let s = series_path();
    let files = vec![
        p(&s, &["@eaDir", "file1.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_thumb_folder() {
    let s = series_path();
    let files = vec![
        p(&s, &[".@__thumb", "file1.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_scan_dot_hack_folder() {
    let s = os_agnostic(r"C:\Test\TV\.hack");
    let files = vec![
        p(&s, &["Season 1", "file1.mkv"]),
        p(&s, &["Season 1", "s01e01.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 2);
}

#[test]
fn should_exclude_inline_extra_files() {
    let s = series_path();
    let files = vec![
        p(&s, &["Series Title S01E01.mkv"]),
        p(&s, &["Deleted Scenes-deleted.mkv"]),
        p(&s, &["The World of Pandora-other.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_exclude_osx_metadata_files() {
    let s = series_path();
    let files = vec![
        p(&s, &["._24 The Status Quo Combustion.mp4"]),
        p(&s, &["24 The Status Quo Combustion.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files).len(), 1);
}

#[test]
fn should_not_scan_excluded_files() {
    let s = series_path();
    let files = vec![
        p(&s, &[".DS_Store"]),
        p(&s, &[".unmanic"]),
        p(&s, &[".unmanic.part"]),
        p(&s, &["24 The Status Quo Combustion.mkv"]),
    ];
    assert_eq!(import_candidates(&s, files.clone()).len(), 1);
    assert_eq!(possible_extra_files(&s, files).len(), 0);
}

#[test]
fn should_keep_extras_when_not_filtering_them() {
    let s = series_path();
    let files = vec![
        p(&s, &["Extras", "file1.mkv"]),
        p(&s, &["Show-trailer.mkv"]),
        p(&s, &["@eaDir", "file1.mkv"]),
        p(&s, &["Thumbs.db"]),
    ];
    let kept = filter_paths(&s, files, false);
    assert_eq!(
        kept,
        vec![
            p(&s, &["Extras", "file1.mkv"]),
            p(&s, &["Show-trailer.mkv"])
        ]
    );
}

#[test]
fn filtered_sub_folder_matches_reports_patterns() {
    let matches = filtered_sub_folder_matches("Season 1/.hidden/Extras/file-trailer.mkv");
    assert!(matches.contains(&"/.hidden/".to_string()));
    assert!(matches.contains(&"/Extras/".to_string()));
    assert!(matches.contains(&"-trailer.mkv".to_string()));
    assert!(filtered_sub_folder_matches("Season 1/file.mkv").is_empty());
}

#[test]
fn scans_files_through_the_disk_provider() {
    let disk = FakeDisk::new();
    let s = series_path();
    disk.state().file_listings.insert(
        (s.clone(), true),
        vec![
            p(&s, &["a.mkv"]),
            p(&s, &["a.nfo"]),
            p(&s, &["b.AVI"]),
            p(&s, &["c.srt"]),
        ],
    );
    let provider: Arc<dyn sonarr_core::disk::DiskProvider> = disk.clone();

    assert_eq!(
        get_video_files(&*provider, &s, true).unwrap(),
        vec![p(&s, &["a.mkv"]), p(&s, &["b.AVI"])]
    );
    assert_eq!(
        get_non_video_files(&*provider, &s, true).unwrap(),
        vec![p(&s, &["a.nfo"]), p(&s, &["c.srt"])]
    );
}

// ---- MediaFileExtensions / FileExtensions -------------------------------

#[test]
fn quality_for_extension() {
    assert_eq!(get_quality_for_extension(".mkv"), Quality::HDTV_720P);
    assert_eq!(get_quality_for_extension(".MKV"), Quality::HDTV_720P);
    assert_eq!(get_quality_for_extension(".m2ts"), Quality::BLURAY_720P);
    assert_eq!(get_quality_for_extension(".iso"), Quality::DVD);
    assert_eq!(get_quality_for_extension(".avi"), Quality::SDTV);
    assert_eq!(get_quality_for_extension(".webm"), Quality::UNKNOWN);
    assert_eq!(get_quality_for_extension(".nfo"), Quality::UNKNOWN);
}

#[test]
fn extension_sets() {
    assert_eq!(video_extensions().count(), 46);
    assert!(is_video_file("/tv/a.Mp4"));
    assert!(!is_video_file("/tv/a.nfo"));
    assert!(!is_video_file("/tv/mkv"));
    assert!(is_disk_extension(".ISO"));
    assert!(!is_disk_extension(".mkv"));
    assert!(is_streaming_extension(".strm"));
    assert!(is_archive_extension(".rar"));
    assert!(is_dangerous_extension(".lnk"));
    assert!(is_executable_extension(".exe"));
}

#[test]
fn parse_user_extension_lists() {
    assert_eq!(
        parse_extensions("nfo, .srt,txt"),
        vec![".nfo", ".srt", ".txt"]
    );
    assert!(parse_extensions("").is_empty());
    let rejected = parse_user_rejected_extensions("EXE, .Bat");
    assert!(rejected.contains(".exe"));
    assert!(rejected.contains(".bat"));
}

#[test]
fn remove_known_file_extension() {
    assert_eq!(
        remove_file_extension("Series.S01E01.720p.mkv"),
        "Series.S01E01.720p"
    );
    assert_eq!(remove_file_extension("Series.S01E01.nzb"), "Series.S01E01");
    assert_eq!(remove_file_extension("Series.S01E01.par2"), "Series.S01E01");
    assert_eq!(
        remove_file_extension("Series.S01E01.DTS"),
        "Series.S01E01.DTS"
    );
    assert_eq!(
        remove_file_extension("Series.S01E01-GROUP"),
        "Series.S01E01-GROUP"
    );
}
