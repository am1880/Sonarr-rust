//! Custom script environment variables (upstream `CustomScript.cs`) and
//! process execution.

#![cfg(unix)]

#[path = "fixtures/webhook/messages.rs"]
mod fixtures;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use pretty_assertions::assert_eq;
use sonarr_notify::custom_script::{CustomScript, CustomScriptSettings, ScriptEnvironment};
use sonarr_notify::{Notification, NotifyError};

fn script(path: &str) -> CustomScript {
    CustomScript::new(
        CustomScriptSettings {
            path: path.into(),
            arguments: None,
        },
        "Sonarr",
        "https://sonarr.example.com",
    )
}

/// Writes an executable shell script that dumps its environment next to it.
fn dump_script(dir: &Path, exit_code: i32) -> (PathBuf, PathBuf) {
    let script = dir.join("dump.sh");
    let out = dir.join("env.txt");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nenv -0 > '{}'\necho hello\nexit {exit_code}\n",
            out.display()
        ),
    )
    .expect("write script");
    let mut perms = std::fs::metadata(&script).expect("meta").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).expect("chmod");
    (script, out)
}

fn read_env(out: &Path) -> HashMap<String, String> {
    let raw = std::fs::read(out).expect("env output");
    String::from_utf8_lossy(&raw)
        .split('\0')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn as_map(env: &ScriptEnvironment) -> HashMap<String, Option<String>> {
    env.vars().iter().cloned().collect()
}

fn get<'a>(env: &'a ScriptEnvironment, name: &str) -> &'a str {
    assert!(env.contains(name), "missing {name}");
    env.get(name).unwrap_or_default()
}

#[test]
fn series_variables() {
    let env = script("x").series_add_environment(&fixtures::series_add());
    let expected = [
        ("Sonarr_EventType", "SeriesAdd"),
        ("Sonarr_InstanceName", "Sonarr"),
        ("Sonarr_ApplicationUrl", "https://sonarr.example.com"),
        ("Sonarr_Series_Id", "12"),
        ("Sonarr_Series_Title", "The Office (US)"),
        ("Sonarr_Series_TitleSlug", "the-office-us"),
        ("Sonarr_Series_Path", "/tv/The Office (US)"),
        ("Sonarr_Series_TvdbId", "73244"),
        ("Sonarr_Series_TvMazeId", "526"),
        ("Sonarr_Series_TmdbId", "2316"),
        ("Sonarr_Series_ImdbId", "tt0386676"),
        ("Sonarr_Series_Type", "Standard"),
        ("Sonarr_Series_Year", "2005"),
        ("Sonarr_Series_OriginalCountry", "us"),
        ("Sonarr_Series_OriginalLanguage", "eng"),
        ("Sonarr_Series_Genres", "Comedy|Sitcom"),
        ("Sonarr_Series_Tags", "alpha|zeta"),
    ];
    let actual: Vec<(&str, &str)> = env
        .vars()
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_deref().unwrap_or("<null>")))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(
        get(
            &script("x").series_delete_environment(&fixtures::series_delete()),
            "Sonarr_EventType"
        ),
        "SeriesDelete"
    );
}

#[test]
fn grab_variables() {
    let env = script("x").grab_environment(&fixtures::grab());
    for (k, v) in [
        ("Sonarr_EventType", "Grab"),
        ("Sonarr_Release_EpisodeCount", "1"),
        ("Sonarr_Release_SeasonNumber", "2"),
        ("Sonarr_Release_EpisodeNumbers", "1"),
        ("Sonarr_Release_AbsoluteEpisodeNumbers", "7"),
        ("Sonarr_Release_EpisodeAirDates", "2005-09-20"),
        ("Sonarr_Release_EpisodeAirDatesUtc", "09/21/2005 01:00:00"),
        ("Sonarr_Release_EpisodeTitles", "Episode 1"),
        ("Sonarr_Release_EpisodeOverviews", "Overview 1"),
        ("Sonarr_Release_FinaleTypes", ""),
        (
            "Sonarr_Release_Title",
            "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP",
        ),
        ("Sonarr_Release_Indexer", "NZBgeek"),
        ("Sonarr_Release_Size", "1610612736"),
        ("Sonarr_Release_Quality", "WEBDL-1080p"),
        ("Sonarr_Release_QualityVersion", "2"),
        ("Sonarr_Release_ReleaseGroup", "GRP"),
        ("Sonarr_Release_IndexerFlags", "Freeleech, Halfleech"),
        ("Sonarr_Download_Client", "My SAB"),
        ("Sonarr_Download_Client_Type", "SABnzbd"),
        ("Sonarr_Download_Id", "SABnzbd_nzo_abc"),
        ("Sonarr_Release_CustomFormat", "Proper"),
        ("Sonarr_Release_CustomFormatScore", "10"),
        ("Sonarr_Release_ReleaseType", "SingleEpisode"),
    ] {
        assert_eq!(get(&env, k), v, "{k}");
    }

    let mut grab = fixtures::grab();
    grab.release.indexer_flags.clear();
    grab.download_client = None;
    let env = script("x").grab_environment(&grab);
    assert_eq!(get(&env, "Sonarr_Release_IndexerFlags"), "0");
    assert_eq!(get(&env, "Sonarr_Download_Client"), "");
}

#[test]
fn download_variables() {
    let env = script("x").download_environment(&fixtures::download(true));
    for (k, v) in [
        ("Sonarr_EventType", "Download"),
        ("Sonarr_IsUpgrade", "True"),
        ("Sonarr_EpisodeFile_Id", "55"),
        ("Sonarr_EpisodeFile_EpisodeCount", "1"),
        (
            "Sonarr_EpisodeFile_RelativePath",
            "Season 02/The Office (US) - S02E01.mkv",
        ),
        (
            "Sonarr_EpisodeFile_Path",
            "/tv/The Office (US)/Season 02/The Office (US) - S02E01.mkv",
        ),
        ("Sonarr_EpisodeFile_EpisodeIds", "101"),
        ("Sonarr_EpisodeFile_SeasonNumber", "2"),
        ("Sonarr_EpisodeFile_EpisodeNumbers", "1"),
        ("Sonarr_EpisodeFile_EpisodeAirDates", "2005-09-20"),
        (
            "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
            "09/21/2005 01:00:00",
        ),
        ("Sonarr_EpisodeFile_EpisodeTitles", "Episode 1"),
        ("Sonarr_EpisodeFile_EpisodeOverviews", "Overview 1"),
        ("Sonarr_EpisodeFile_FinaleTypes", ""),
        ("Sonarr_EpisodeFile_Quality", "WEBDL-1080p"),
        ("Sonarr_EpisodeFile_QualityVersion", "2"),
        ("Sonarr_EpisodeFile_ReleaseGroup", "GRP"),
        (
            "Sonarr_EpisodeFile_SceneName",
            "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP",
        ),
        (
            "Sonarr_EpisodeFile_SourcePath",
            "/downloads/complete/The.Office/file.mkv",
        ),
        (
            "Sonarr_EpisodeFile_SourceFolder",
            "/downloads/complete/The.Office",
        ),
        ("Sonarr_Download_Client", "My SAB"),
        ("Sonarr_Download_Client_Type", "SABnzbd"),
        ("Sonarr_Download_Id", "SABnzbd_nzo_abc"),
        ("Sonarr_EpisodeFile_MediaInfo_AudioChannels", "5.1"),
        ("Sonarr_EpisodeFile_MediaInfo_AudioCodec", "EAC3"),
        ("Sonarr_EpisodeFile_MediaInfo_AudioLanguages", "eng / fre"),
        ("Sonarr_EpisodeFile_MediaInfo_Languages", "eng / eng / fre"),
        ("Sonarr_EpisodeFile_MediaInfo_Height", "1080"),
        ("Sonarr_EpisodeFile_MediaInfo_Width", "1920"),
        ("Sonarr_EpisodeFile_MediaInfo_Subtitles", "eng"),
        ("Sonarr_EpisodeFile_MediaInfo_VideoCodec", "h264"),
        ("Sonarr_EpisodeFile_MediaInfo_VideoDynamicRangeType", ""),
        ("Sonarr_EpisodeFile_CustomFormat", "Proper"),
        ("Sonarr_EpisodeFile_CustomFormatScore", "10"),
        ("Sonarr_Release_Indexer", "NZBgeek"),
        ("Sonarr_Release_Size", "1610612736"),
        (
            "Sonarr_Release_Title",
            "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP",
        ),
        ("Sonarr_Release_ReleaseType", "SingleEpisode"),
        ("Sonarr_DeletedRelativePaths", "Season 02/old.avi"),
        (
            "Sonarr_DeletedPaths",
            "/tv/The Office (US)/Season 02/old.avi",
        ),
        ("Sonarr_DeletedDateAdded", "01/02/2020 03:04:05"),
        ("Sonarr_DeletedRecycleBinPaths", "/recycle/old.avi"),
    ] {
        assert_eq!(get(&env, k), v, "{k}");
    }

    let mut message = fixtures::download(false);
    message.release = None;
    let env = script("x").download_environment(&message);
    assert_eq!(get(&env, "Sonarr_IsUpgrade"), "False");
    assert!(!env.contains("Sonarr_DeletedPaths"));
    // Null values are added but not exported.
    let map = as_map(&env);
    assert_eq!(map["Sonarr_Release_Indexer"], None);
    assert_eq!(map["Sonarr_Release_Title"], None);
    assert_eq!(get(&env, "Sonarr_Release_ReleaseType"), "");
}

#[test]
fn import_complete_variables() {
    let env = script("x").import_complete_environment(&fixtures::import_complete());
    for (k, v) in [
        ("Sonarr_EventType", "Download"),
        ("Sonarr_EpisodeFile_Ids", "55|56"),
        ("Sonarr_EpisodeFile_Count", "2"),
        (
            "Sonarr_EpisodeFile_RelativePaths",
            "Season 02/The Office (US) - S02E01.mkv|Season 02/The Office (US) - S02E02.mkv",
        ),
        (
            "Sonarr_EpisodeFile_Paths",
            "/tv/The Office (US)/Season 02/The Office (US) - S02E01.mkv|/tv/The Office (US)/Season 02/The Office (US) - S02E02.mkv",
        ),
        ("Sonarr_EpisodeFile_EpisodeIds", "101,102"),
        ("Sonarr_EpisodeFile_SeasonNumber", "2"),
        ("Sonarr_EpisodeFile_EpisodeNumbers", "1,2"),
        ("Sonarr_EpisodeFile_EpisodeAirDates", "2005-09-20,2005-09-21"),
        (
            "Sonarr_EpisodeFile_EpisodeAirDatesUtc",
            "09/21/2005 01:00:00,09/22/2005 01:00:00",
        ),
        ("Sonarr_EpisodeFile_EpisodeTitles", "Episode 1|Episode 2"),
        ("Sonarr_EpisodeFile_EpisodeOverviews", "Overview 1|Overview 2"),
        ("Sonarr_EpisodeFile_Qualities", "WEBDL-1080p|WEBDL-1080p"),
        ("Sonarr_EpisodeFile_QualityVersions", "2|2"),
        ("Sonarr_EpisodeFile_ReleaseGroups", "GRP|GRP"),
        ("Sonarr_Release_Group", "GRP"),
        ("Sonarr_Release_Quality", "WEBDL-1080p"),
        ("Sonarr_Release_QualityVersion", "2"),
        ("Sonarr_Release_Indexer", ""),
        ("Sonarr_Release_Size", ""),
        ("Sonarr_Release_Title", ""),
        ("Sonarr_Release_ReleaseType", "SingleEpisode"),
        ("Sonarr_SourcePath", "/downloads/complete/The.Office.S02"),
        ("Sonarr_SourceFolder", "/downloads/complete"),
        ("Sonarr_DestinationPath", "/tv/The Office (US)/Season 02"),
        ("Sonarr_DestinationFolder", "/tv/The Office (US)"),
    ] {
        assert_eq!(get(&env, k), v, "{k}");
    }
}

#[test]
fn rename_delete_health_update_variables() {
    let s = script("x");

    let env = s.rename_environment(&fixtures::rename());
    assert_eq!(get(&env, "Sonarr_EventType"), "Rename");
    assert_eq!(get(&env, "Sonarr_EpisodeFile_Ids"), "55");
    assert_eq!(
        get(&env, "Sonarr_EpisodeFile_PreviousRelativePaths"),
        "Season 02/old name.mkv"
    );
    assert_eq!(
        get(&env, "Sonarr_EpisodeFile_PreviousPaths"),
        "/tv/The Office (US)/Season 02/old name.mkv"
    );

    let env = s.episode_file_delete_environment(&fixtures::episode_delete());
    assert_eq!(get(&env, "Sonarr_EventType"), "EpisodeFileDelete");
    assert_eq!(get(&env, "Sonarr_EpisodeFile_Id"), "55");
    assert_eq!(get(&env, "Sonarr_EpisodeFile_Quality"), "WEBDL-1080p");
    assert!(!env.contains("Sonarr_EpisodeFile_FinaleTypes"));

    let env = s.health_issue_environment(&fixtures::health());
    assert_eq!(get(&env, "Sonarr_EventType"), "HealthIssue");
    assert_eq!(get(&env, "Sonarr_Health_Issue_Level"), "Warning");
    assert_eq!(
        get(&env, "Sonarr_Health_Issue_Message"),
        "Indexers unavailable due to failures: NZBgeek"
    );
    assert_eq!(get(&env, "Sonarr_Health_Issue_Type"), "IndexerStatusCheck");
    assert!(get(&env, "Sonarr_Health_Issue_Wiki").starts_with("https://wiki.servarr.com/"));

    let env = s.health_restored_environment(&fixtures::health());
    assert_eq!(get(&env, "Sonarr_EventType"), "HealthRestored");
    assert_eq!(get(&env, "Sonarr_Health_Restored_Level"), "Warning");
    assert_eq!(
        get(&env, "Sonarr_Health_Restored_Type"),
        "IndexerStatusCheck"
    );

    let env = s.application_update_environment(&fixtures::application_update());
    assert_eq!(get(&env, "Sonarr_EventType"), "ApplicationUpdate");
    assert_eq!(
        get(&env, "Sonarr_Update_Message"),
        "Sonarr updated from 4.0.0.1 to 4.0.1.2"
    );
    assert_eq!(get(&env, "Sonarr_Update_NewVersion"), "4.0.1.2");
    assert_eq!(get(&env, "Sonarr_Update_PreviousVersion"), "4.0.0.1");
    assert!(!env.contains("Sonarr_Series_Id"));
}

// Port of upstream OnManualInteractionRequiredFixture.

#[test]
fn should_not_throw_when_series_is_null() {
    let mut message = fixtures::manual_interaction();
    message.series = None;
    let env = script("x").manual_interaction_required_environment(&message);
    assert!(!env.contains("Sonarr_Series_Id"));
    assert_eq!(get(&env, "Sonarr_EventType"), "ManualInteractionRequired");
}

#[test]
fn manual_interaction_variables() {
    let env = script("x").manual_interaction_required_environment(&fixtures::manual_interaction());
    assert_eq!(get(&env, "Sonarr_Series_Id"), "12");
    assert_eq!(get(&env, "Sonarr_Download_Client"), "My SAB");
    assert_eq!(get(&env, "Sonarr_Download_Client_Type"), "SABnzbd");
    assert_eq!(get(&env, "Sonarr_Download_Id"), "SABnzbd_nzo_abc");
    assert_eq!(get(&env, "Sonarr_Download_Size"), "1610612736");
    assert_eq!(
        get(&env, "Sonarr_Download_Title"),
        "The.Office.US.S02E01.1080p.WEB-DL.PROPER-GRP"
    );
}

#[tokio::test]
async fn script_receives_variables_in_both_casings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (path, out) = dump_script(dir.path(), 0);
    let s = script(&path.to_string_lossy());

    s.on_grab(&fixtures::grab()).await.expect("run");
    let env = read_env(&out);
    assert_eq!(
        env.get("Sonarr_EventType").map(String::as_str),
        Some("Grab")
    );
    assert_eq!(
        env.get("sonarr_eventtype").map(String::as_str),
        Some("Grab")
    );
    assert_eq!(
        env.get("Sonarr_Series_Title").map(String::as_str),
        Some("The Office (US)")
    );
    assert_eq!(
        env.get("sonarr_release_indexerflags").map(String::as_str),
        Some("Freeleech, Halfleech")
    );
    // Inherited environment is kept.
    assert!(env.contains_key("PATH"));

    // Null values are not exported.
    let mut download = fixtures::download(false);
    download.release = None;
    s.on_download(&download).await.expect("run");
    let env = read_env(&out);
    assert_eq!(
        env.get("Sonarr_EventType").map(String::as_str),
        Some("Download")
    );
    assert!(!env.contains_key("Sonarr_Release_Title"));
    assert_eq!(
        env.get("Sonarr_Release_ReleaseType").map(String::as_str),
        Some("")
    );
}

#[tokio::test]
async fn test_event_runs_script() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (path, out) = dump_script(dir.path(), 0);
    let s = script(&path.to_string_lossy());
    s.test().await.expect("test");
    let env = read_env(&out);
    assert_eq!(
        env.get("Sonarr_EventType").map(String::as_str),
        Some("Test")
    );
    assert_eq!(
        env.get("Sonarr_InstanceName").map(String::as_str),
        Some("Sonarr")
    );
    assert_eq!(
        env.get("Sonarr_ApplicationUrl").map(String::as_str),
        Some("https://sonarr.example.com")
    );

    let output = s.execute(&s.test_environment()).await.expect("execute");
    assert_eq!(output.exit_code, 0);
    assert_eq!(output.stdout, ["hello"]);
}

#[tokio::test]
async fn test_fails_on_non_zero_exit_or_missing_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (path, _) = dump_script(dir.path(), 3);
    let err = script(&path.to_string_lossy())
        .test()
        .await
        .expect_err("fails");
    assert_eq!(err.to_string(), "Script exited with code: 3");

    // Events ignore the exit code, like upstream.
    script(&path.to_string_lossy())
        .on_series_add(&fixtures::series_add())
        .await
        .expect("event");

    let missing = dir.path().join("missing.sh");
    let err = script(&missing.to_string_lossy())
        .test()
        .await
        .expect_err("fails");
    assert_eq!(err.to_string(), "Path: File does not exist");
    assert_eq!(
        err.into_validation_failures(),
        vec![sonarr_notify::ValidationFailure::new(
            "Path",
            "File does not exist"
        )]
    );
    assert!(matches!(
        script(&missing.to_string_lossy())
            .on_series_add(&fixtures::series_add())
            .await,
        Err(NotifyError::Io(_))
    ));
}

#[test]
fn settings_validation() {
    let s: CustomScriptSettings =
        serde_json::from_str(r#"{"path":"/scripts/run.sh"}"#).expect("settings");
    s.validate().expect("valid");
    assert!(CustomScriptSettings {
        arguments: Some("--flag".into()),
        ..s.clone()
    }
    .validate()
    .is_err());
    assert!(CustomScriptSettings::default().validate().is_err());
    assert_eq!(script("x").name(), "Custom Script");
}
