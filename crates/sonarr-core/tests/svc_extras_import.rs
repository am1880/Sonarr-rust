//! Importing extra files next to a downloaded episode: upstream's
//! `SubtitleServiceFixture`, `OtherExtraServiceFixture` and
//! `ExtraServiceFixture`, on temporary folders and an in-memory database.

mod svc_extras_support;

use std::path::PathBuf;

use sonarr_core::models::Language;
use sonarr_core::models::{EpisodeFile, LocalEpisode};
use sonarr_core::services::extras::files::ExtraKind;
use sonarr_core::services::extras::subtitles::get_suffix;
use sonarr_core::services::extras::{self, others, subtitles, OtherExtraFile, SubtitleFile};
use svc_extras_support::{s, write, Fixture};

struct Import {
    f: Fixture,
    episode_folder: PathBuf,
    local: LocalEpisode,
    file: EpisodeFile,
}

async fn setup() -> Import {
    let f = Fixture::new().await;
    let episode_folder = f.downloads.join("Series.Title.S01");
    let video = episode_folder.join("Series.Title.S01E01.mkv");
    write(&video, "video");
    let file = f
        .add_episode_file("Season 1/Series Title - S01E01.mkv", &[1])
        .await;
    let local = f.local(&video, &[1]);
    Import {
        f,
        episode_folder,
        local,
        file,
    }
}

impl Import {
    /// Creates the source files and returns their paths.
    fn sources(&self, names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|n| {
                let p = self.episode_folder.join(n);
                write(&p, n);
                s(&p)
            })
            .collect()
    }

    fn season_path(&self, name: &str) -> PathBuf {
        self.f.series_path().join("Season 1").join(name)
    }
}

// ---- SubtitleServiceFixture -----------------------------------------------------

#[tokio::test]
async fn should_not_import_non_subtitle_file() {
    let t = setup().await;
    let env = t.f.env().await;
    let files = t.sources(&["Series.Title.S01E01.en.nfo"]);
    let results = subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
    assert!(results.is_empty());
}

#[tokio::test]
async fn should_import_matching_subtitle_file() {
    let cases = [
        ("Series Title - S01E01.srt", "Series Title - S01E01.srt"),
        ("Series.Title.S01E01.en.srt", "Series Title - S01E01.en.srt"),
        (
            "Series.Title.S01E01.english.srt",
            "Series Title - S01E01.en.srt",
        ),
        (
            "Series-Title-S01E01-fr-cc.srt",
            "Series Title - S01E01.fr.cc.srt",
        ),
        (
            "Series Title S01E01_en_sdh_forced.srt",
            "Series Title - S01E01.en.sdh.forced.srt",
        ),
        ("Series_Title_S01E01 en.srt", "Series Title - S01E01.en.srt"),
        ("Subs/S01E01.en.srt", "Series Title - S01E01.en.srt"),
        (
            "Subs/Series.Title.S01E01/2_en.srt",
            "Series Title - S01E01.en.srt",
        ),
    ];
    for (source, expected) in cases {
        let t = setup().await;
        let env = t.f.env().await;
        let files = t.sources(&[source]);
        let results =
            subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
        assert_eq!(results.len(), 1, "{source}");
        assert_eq!(
            results[0].relative_path,
            format!("Season 1/{expected}"),
            "{source}"
        );
        assert!(t.season_path(expected).exists(), "{source}");
        // Read-only import: the source stays.
        assert!(PathBuf::from(&files[0]).exists());
        let rows = SubtitleFile::by_series(&t.f.ctx, t.f.series.id)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].episode_file_id, t.file.id);
        assert_eq!(rows[0].season_number, 1);
    }
}

#[tokio::test]
async fn should_import_multiple_subtitle_files_per_language() {
    let t = setup().await;
    let env = t.f.env().await;
    let files = t.sources(&[
        "Series.Title.S01E01.en.srt",
        "Series.Title.S01E01.eng.srt",
        "Subs/Series_Title_S01E01_en_forced.srt",
        "Subs/Series.Title.S01E01/2_fr.srt",
    ]);
    let results = subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
    let paths: Vec<_> = results.iter().map(|r| r.relative_path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "Season 1/Series Title - S01E01.1.en.srt",
            "Season 1/Series Title - S01E01.2.en.srt",
            "Season 1/Series Title - S01E01.en.forced.srt",
            "Season 1/Series Title - S01E01.fr.srt",
        ]
    );
    let forced = &results[2];
    assert_eq!(forced.language, Language::ENGLISH);
    assert_eq!(forced.language_tags, vec!["forced".to_string()]);
}

#[tokio::test]
async fn should_import_multiple_subtitle_files_per_language_with_tags() {
    let t = setup().await;
    let env = t.f.env().await;
    let files = t.sources(&[
        "Series.Title.S01E01.en.forced.cc.srt",
        "Series.Title.S01E01.other.en.forced.cc.srt",
        "Series.Title.S01E01.en.forced.sdh.srt",
        "Series.Title.S01E01.en.forced.default.srt",
    ]);
    let results = subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
    let paths: Vec<_> = results.iter().map(|r| r.relative_path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "Season 1/Series Title - S01E01.1.en.forced.cc.srt",
            "Season 1/Series Title - S01E01.2.en.forced.cc.srt",
            "Season 1/Series Title - S01E01.en.forced.sdh.srt",
            "Season 1/Series Title - S01E01.en.forced.default.srt",
        ]
    );
}

#[tokio::test]
async fn should_import_unmatching_subtitle_file_if_only_episode() {
    for (source, expected) in [
        ("sub.srt", "Series Title - S01E01.srt"),
        ("Subs/2_en.srt", "Series Title - S01E01.en.srt"),
    ] {
        let t = setup().await;
        let env = t.f.env().await;
        write(
            &t.episode_folder.join("Series.Title.S01E01.sample.mkv"),
            "x",
        );
        let files = t.sources(&[source]);
        let results =
            subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
        assert_eq!(results.len(), 1, "{source}");
        assert_eq!(results[0].relative_path, format!("Season 1/{expected}"));
    }
}

#[tokio::test]
async fn should_not_import_unmatching_subtitle_file_if_multiple_episodes() {
    for source in ["sub.srt", "Subs/2_en.srt"] {
        let t = setup().await;
        let env = t.f.env().await;
        write(&t.episode_folder.join("Series.Title.S01E02.mkv"), "x");
        let files = t.sources(&[source]);
        let results =
            subtitles::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
        assert!(results.is_empty(), "{source}");
    }
}

#[test]
fn subtitle_suffixes_as_upstream() {
    let tags = vec!["forced".to_string(), "sdh".to_string()];
    assert_eq!(
        get_suffix(Language::ENGLISH, 1, &tags, false, None),
        ".en.forced.sdh"
    );
    assert_eq!(get_suffix(Language::ENGLISH, 2, &[], true, None), ".2.en");
    assert_eq!(
        get_suffix(Language::FRENCH, 3, &[], true, Some("Commentary")),
        ".Commentary - 3.fr"
    );
    assert_eq!(get_suffix(Language::UNKNOWN, 1, &[], false, None), "");
}

// ---- OtherExtraServiceFixture ---------------------------------------------------

#[tokio::test]
async fn should_import_matching_file() {
    let cases = [
        ("Series Title - S01E01.nfo", "Series Title - S01E01.nfo"),
        ("Series.Title.S01E01.nfo", "Series Title - S01E01.nfo"),
        ("Series-Title-S01E01.nfo", "Series Title - S01E01.nfo"),
        ("Series Title S01E01.nfo", "Series Title - S01E01.nfo"),
        ("Series_Title_S01E01.nfo", "Series Title - S01E01.nfo"),
        ("S01E01.thumb.jpg", "Series Title - S01E01.jpg"),
        ("Series.Title.S01E01/thumb.jpg", "Series Title - S01E01.jpg"),
    ];
    for (source, expected) in cases {
        let t = setup().await;
        let env = t.f.env().await;
        let files = t.sources(&[source]);
        let results =
            others::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
        assert_eq!(results.len(), 1, "{source}");
        assert_eq!(
            results[0].relative_path,
            format!("Season 1/{expected}"),
            "{source}"
        );
        assert!(t.season_path(expected).exists());
    }
}

#[tokio::test]
async fn should_not_import_multiple_nfo_files() {
    let t = setup().await;
    let env = t.f.env().await;
    let files = t.sources(&["Series.Title.S01E01.nfo", "Series_Title_S01E01.nfo"]);
    let results = others::import_files(&env, &t.f.series, &t.local, &t.file, &files, true).await;
    assert_eq!(results.len(), 1);
}

// ---- ExtraServiceFixture --------------------------------------------------------

async fn rows(t: &Import) -> (Vec<SubtitleFile>, Vec<OtherExtraFile>) {
    (
        SubtitleFile::by_series(&t.f.ctx, t.f.series.id)
            .await
            .unwrap(),
        OtherExtraFile::by_series(&t.f.ctx, t.f.series.id)
            .await
            .unwrap(),
    )
}

#[tokio::test]
async fn should_not_import_when_import_disabled() {
    let t = setup().await;
    t.f.set("ImportExtraFiles", "False").await;
    t.sources(&["Series.Title.S01E01.nfo", "Series.Title.S01E01.en.srt"]);
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    let (subs, others) = rows(&t).await;
    assert!(subs.is_empty() && others.is_empty());
    assert!(!t.season_path("Series Title - S01E01.nfo").exists());
}

#[tokio::test]
async fn should_not_pass_unwanted_file() {
    let t = setup().await;
    t.sources(&["Series Title - S01E01.sub", "Series Title - S01E01.ass"]);
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    let (subs, others) = rows(&t).await;
    assert!(subs.is_empty() && others.is_empty());
}

#[tokio::test]
async fn should_pass_subtitles_and_others_to_their_services() {
    let t = setup().await;
    t.sources(&[
        "Series.Title.S01E01.en.srt",
        "Series.Title.S01E01.nfo",
        "Series.Title.S01E01.en.forced.srt",
    ]);
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    let (subs, others) = rows(&t).await;
    let mut sub_paths: Vec<_> = subs.iter().map(|s| s.relative_path.clone()).collect();
    sub_paths.sort();
    assert_eq!(
        sub_paths,
        vec![
            "Season 1/Series Title - S01E01.en.forced.srt",
            "Season 1/Series Title - S01E01.en.srt",
        ]
    );
    assert_eq!(others.len(), 1);
    assert_eq!(
        others[0].relative_path,
        "Season 1/Series Title - S01E01.nfo"
    );
    assert_eq!(others[0].extension, ".nfo");
}

#[tokio::test]
async fn should_search_subfolders_only_when_importing_from_job_folder() {
    // Not a job folder: only the video's own folder.
    let t = setup().await;
    t.sources(&["Subs/Series.Title.S01E01.en.srt"]);
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    assert!(rows(&t).await.0.is_empty());

    // From a job folder: sub folders too.
    let mut t = setup().await;
    t.sources(&["Subs/Series.Title.S01E01.en.srt"]);
    t.local.folder_episode_info = sonarr_parser::title::parse_title("Series.Title.S01");
    assert!(t.local.folder_episode_info.is_some());
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    let subs = rows(&t).await.0;
    assert_eq!(subs.len(), 1);
    assert_eq!(
        subs[0].relative_path,
        "Season 1/Series Title - S01E01.en.srt"
    );
}

#[tokio::test]
async fn should_move_extras_when_the_video_is_moved_and_copy_when_read_only() {
    let t = setup().await;
    let files = t.sources(&["Series.Title.S01E01.en.srt", "Series.Title.S01E01.nfo"]);
    extras::import_episode(&t.f.ctx, &t.local, &t.file, false).await;
    assert!(files.iter().all(|f| !PathBuf::from(f).exists()));
    assert!(t.season_path("Series Title - S01E01.en.srt").exists());
    assert!(t.season_path("Series Title - S01E01.nfo").exists());

    let t = setup().await;
    let files = t.sources(&["Series.Title.S01E01.en.srt"]);
    t.f.set("CopyUsingHardlinks", "False").await;
    extras::import_episode(&t.f.ctx, &t.local, &t.file, true).await;
    assert!(PathBuf::from(&files[0]).exists());
    assert_eq!(
        std::fs::read_to_string(t.season_path("Series Title - S01E01.en.srt")).unwrap(),
        "Series.Title.S01E01.en.srt"
    );
}

#[tokio::test]
async fn failed_transfers_are_logged_and_do_not_stop_other_extras() {
    let t = setup().await;
    let files = t.sources(&["Series.Title.S01E01.en.srt", "Series.Title.S01E01.nfo"]);
    // A folder where the subtitle should go: the transfer fails.
    std::fs::create_dir_all(t.season_path("Series Title - S01E01.en.srt")).unwrap();
    extras::import_episode(&t.f.ctx, &t.local, &t.file, false).await;
    let (subs, others) = rows(&t).await;
    assert!(subs.is_empty());
    // The source subtitle is left alone.
    assert!(PathBuf::from(&files[0]).exists());
    assert_eq!(others.len(), 1);
    assert!(t.season_path("Series Title - S01E01.nfo").is_file());
}

#[tokio::test]
async fn missing_source_folder_is_harmless() {
    let mut t = setup().await;
    t.local.path = s(&t.f.downloads.join("gone").join("Series.Title.S01E01.mkv"));
    extras::import_episode(&t.f.ctx, &t.local, &t.file, false).await;
    let (subs, others) = rows(&t).await;
    assert!(subs.is_empty() && others.is_empty());
}
