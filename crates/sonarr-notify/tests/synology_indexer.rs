//! Synology Indexer, with a stand-in `synoindex` script.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use sonarr_notify::synology::{SynologyIndexer, SynologyIndexerSettings};
use sonarr_notify::{
    DownloadMessage, EpisodeFileInfo, Notification, NotifyError, SeriesDeleteMessage, SeriesInfo,
};

/// Serialises the tests in this file. Each one writes a script and then runs
/// it; if another test spawns a process while the script is still open for
/// writing, the child briefly inherits that handle and running the script
/// fails with "Text file busy".
static SCRIPT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Writes a fake `synoindex` that appends its arguments (one per line, then
/// `--`) to `log` and prints `stdout` / `stderr`.
fn fake_synoindex(dir: &Path, stdout: &str, stderr: &str) -> (PathBuf, PathBuf) {
    let log = dir.join("calls.log");
    let script = dir.join("synoindex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> '{}'; done\necho -- >> '{}'\n\
             printf '{stdout}'\nprintf '{stderr}' >&2\n",
            log.display(),
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

fn series() -> SeriesInfo {
    SeriesInfo {
        id: 1,
        title: "Series \"Quoted\"".into(),
        path: "/volume1/tv/Series \"Quoted\"".into(),
        ..Default::default()
    }
}

fn file(relative: &str) -> EpisodeFileInfo {
    EpisodeFileInfo {
        relative_path: relative.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn upgrade_deletes_old_files_then_adds_the_new_one() {
    let _guard = SCRIPT_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_synoindex(dir.path(), "", "");
    let n = SynologyIndexer::new(SynologyIndexerSettings::default())
        .with_program(script.to_string_lossy());
    n.on_download(&DownloadMessage {
        series: series(),
        episode_file: file("Season 1/new.mkv"),
        old_files: vec![file("Season 1/old.mkv")],
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "-d\n/volume1/tv/Series \"Quoted\"/Season 1/old.mkv\n--\n\
         -a\n/volume1/tv/Series \"Quoted\"/Season 1/new.mkv\n--\n"
    );
}

#[tokio::test]
async fn series_delete_only_with_files_and_library_updates() {
    let _guard = SCRIPT_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_synoindex(dir.path(), "", "");
    let n = SynologyIndexer::new(SynologyIndexerSettings::default())
        .with_program(script.to_string_lossy());
    let mut message = SeriesDeleteMessage {
        series: series(),
        deleted_files: false,
        ..Default::default()
    };
    n.on_series_delete(&message).await.unwrap();
    assert!(!log.exists());
    message.deleted_files = true;
    n.on_series_delete(&message).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "-D\n/volume1/tv/Series \"Quoted\"\n--\n"
    );

    let disabled = SynologyIndexer::new(SynologyIndexerSettings {
        update_library: false,
    })
    .with_program("/nonexistent/synoindex");
    disabled.on_series_delete(&message).await.unwrap();
}

#[tokio::test]
async fn output_is_an_error_except_for_help() {
    let _guard = SCRIPT_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (script, _) = fake_synoindex(dir.path(), "usage: synoindex", "");
    let n = SynologyIndexer::new(SynologyIndexerSettings::default())
        .with_program(script.to_string_lossy());
    let err = n.update_folder("/volume1/tv").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "synoindex returned an error: usage: synoindex"
    );
    // `--help` prints usage on stdout, which the test tolerates.
    n.test().await.unwrap();

    let (script, _) = fake_synoindex(dir.path(), "", "boom");
    let n = SynologyIndexer::new(SynologyIndexerSettings::default())
        .with_program(script.to_string_lossy());
    assert!(matches!(
        n.test().await,
        Err(NotifyError::Other(ref m)) if m == "Not a Synology or synoindex not available"
    ));
    let missing = SynologyIndexer::new(SynologyIndexerSettings::default())
        .with_program("/nonexistent/synoindex");
    assert_eq!(
        missing.test_failures().await[0].error_message,
        "Not a Synology or synoindex not available"
    );
}
