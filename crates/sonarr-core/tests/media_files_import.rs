//! Ports of upstream
//! `NzbDrone.Core.Test/MediaFiles/UpdateEpisodeFileServiceTests/ChangeFileDateForFileFixture.cs`
//! and `MediaFiles/EpisodeFileMovingServiceTests/MoveEpisodeFileFixture.cs`
//! (folder creation / notification parts), plus `MediaFileAttributeService`
//! and transfer tests on a real filesystem.

mod disk_support;

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, TimeZone, Utc};
use disk_support::{os_agnostic, FakeDisk};
use sonarr_core::disk::{
    DiskProvider, DiskTransferService, FileTransfer, LocalDiskProvider, TransferMode,
};
use sonarr_core::media_files::attributes::{set_file_permissions, set_folder_permissions};
use sonarr_core::media_files::file_date::{change_file_date_for_file, AirDate};
use sonarr_core::media_files::moving::{
    ensure_episode_folder, episode_file_path, select_transfer_mode, transfer_episode_file,
    EpisodeFileTransfer, EpisodeFolderPaths,
};
use sonarr_core::media_files::{FileDateType, MoveEpisodeFileError, PermissionSettings};
use sonarr_core::models::{Episode, EpisodeFile, Series};

// ---- ChangeFileDateForFileFixture ---------------------------------------

struct DateFixture {
    disk: Arc<FakeDisk>,
    series: Series,
    episode_file: EpisodeFile,
    episodes: Vec<Episode>,
    path: String,
}

fn utc(y: i32, m: u32, d: u32, h: u32, ms: u32, us: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
        + ChronoDuration::milliseconds(i64::from(ms))
        + ChronoDuration::microseconds(i64::from(us))
}

fn date_setup() -> DateFixture {
    let last_write = utc(2025, 7, 27, 12, 512, 512);
    let series = Series {
        path: os_agnostic(r"C:\Test\TV\Series Title"),
        air_time: Some("21:00".into()),
        ..Series::default()
    };
    let episodes = vec![Episode {
        air_date: Some("2025-07-29".into()),
        air_date_utc: Some(last_write + ChronoDuration::days(2)),
        ..Episode::default()
    }];
    let episode_file = EpisodeFile {
        relative_path: os_agnostic(r"Season 1\Series Title - S01E01.mkv"),
        ..EpisodeFile::default()
    };
    let path = format!("{}/Season 1/Series Title - S01E01.mkv", series.path);
    let disk = FakeDisk::new();
    disk.state().last_write.insert(path.clone(), last_write);
    DateFixture {
        disk,
        series,
        episode_file,
        episodes,
        path,
    }
}

impl DateFixture {
    fn change(&self, file_date: FileDateType) -> bool {
        change_file_date_for_file(
            &*self.disk,
            file_date,
            &self.episode_file,
            &self.series,
            &self.episodes,
        )
    }

    fn last_write(&self) -> DateTime<Utc> {
        self.disk.file_get_last_write(&self.path).unwrap()
    }
}

/// The server's local time for a wall-clock date and time (what .NET's
/// `File.SetLastWriteTime` does with an unspecified `DateTime`).
fn local(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    chrono::Local
        .with_ymd_and_hms(y, m, d, h, min, 0)
        .earliest()
        .unwrap()
        .with_timezone(&Utc)
}

/// Upstream v4 `LocalAirDate`: `Episode.AirDate` + `Series.AirTime` as
/// local time, to the second (4.0.20 set 2008-02-10 21:00 for a Breaking
/// Bad episode whose UTC air date is 2008-02-11 02:00).
#[test]
fn should_change_date_once_only() {
    let f = date_setup();

    assert!(f.change(FileDateType::LocalAirDate));
    assert!(!f.change(FileDateType::LocalAirDate));

    assert_eq!(
        f.disk
            .count(&format!("file_set_last_write_time({})", f.path)),
        1
    );
    assert_eq!(f.last_write(), local(2025, 7, 29, 21, 0));
}

#[test]
fn should_clamp_mtime_on_posix() {
    let mut f = date_setup();
    f.episodes[0].air_date = Some("1965-01-01".into());

    f.change(FileDateType::LocalAirDate);
    f.change(FileDateType::LocalAirDate);

    assert_eq!(
        f.disk
            .count(&format!("file_set_last_write_time({})", f.path)),
        1
    );
    assert_eq!(f.last_write(), DateTime::UNIX_EPOCH);
}

#[test]
fn should_not_change_without_air_date_or_when_disabled() {
    let mut f = date_setup();
    assert!(!f.change(FileDateType::None));
    f.series.air_time = None;
    assert!(!f.change(FileDateType::LocalAirDate));
    f.series.air_time = Some("21:00".into());
    f.episodes[0].air_date = None;
    assert!(!f.change(FileDateType::LocalAirDate));
    f.episodes[0].air_date_utc = None;
    assert!(!f.change(FileDateType::UtcAirDate));
    assert_eq!(f.disk.count_prefix("file_set_last_write_time"), 0);
}

/// Upstream v4 `UtcAirDate`: the UTC instant, plus the old mtime's
/// milliseconds.
#[test]
fn utc_air_date_is_the_utc_instant_keeping_milliseconds() {
    let f = date_setup();
    assert!(f.change(FileDateType::UtcAirDate));

    let air = f.episodes[0].air_date_utc.unwrap();
    assert_eq!(f.last_write().timestamp(), air.timestamp());
    assert_eq!(f.last_write().timestamp_subsec_millis(), 512);
    assert_eq!(f.last_write().timestamp_subsec_nanos(), 512_000_000);
}

#[test]
fn local_air_date_reads_the_air_time_formats() {
    use sonarr_core::media_files::file_date::local_air_date;
    let expected = chrono::NaiveDate::from_ymd_opt(2008, 2, 10)
        .unwrap()
        .and_hms_opt(21, 0, 0);
    assert_eq!(local_air_date(Some("2008-02-10"), Some("21:00")), expected);
    assert_eq!(
        local_air_date(Some("2008-02-10"), Some("9:00 PM")),
        expected
    );
    assert_eq!(local_air_date(Some("2008-02-10"), Some("")), None);
    assert_eq!(local_air_date(None, Some("21:00")), None);
}

#[test]
fn changes_date_on_real_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(format!("{root}/Season 1")).unwrap();
    std::fs::write(format!("{root}/Season 1/e.mkv"), "x").unwrap();
    let disk = LocalDiskProvider::new();
    let series = Series {
        path: root.clone(),
        air_time: Some("21:00".into()),
        ..Series::default()
    };
    let file = EpisodeFile {
        relative_path: "Season 1/e.mkv".to_string(),
        ..EpisodeFile::default()
    };
    let air = local(2010, 3, 4, 21, 0);
    let episodes = vec![Episode {
        air_date: Some("2010-03-04".into()),
        air_date_utc: Some(Utc.with_ymd_and_hms(2010, 3, 5, 2, 0, 0).unwrap()),
        ..Episode::default()
    }];

    assert!(change_file_date_for_file(
        &disk,
        FileDateType::LocalAirDate,
        &file,
        &series,
        &episodes
    ));
    let mtime = disk
        .file_get_last_write(&format!("{root}/Season 1/e.mkv"))
        .unwrap();
    assert_eq!(mtime.timestamp(), air.timestamp());
}

// ---- MoveEpisodeFileFixture ----------------------------------------------

struct MoveFixture {
    disk: Arc<FakeDisk>,
    series_path: String,
    season_path: String,
    file_path: String,
    root_folder: String,
}

fn move_setup() -> MoveFixture {
    let disk = FakeDisk::new();
    let root_folder = os_agnostic(r"C:\Test\TV\");
    disk.state().folders.insert(root_folder.clone());
    MoveFixture {
        disk,
        series_path: os_agnostic(r"C:\Test\TV\Series"),
        season_path: os_agnostic(r"C:\Test\TV\Series\Season 01"),
        file_path: os_agnostic(r"C:\Test\TV\Series\Season 01\File Name.avi"),
        root_folder,
    }
}

impl MoveFixture {
    fn ensure(
        &self,
    ) -> Result<sonarr_core::media_files::EpisodeFolderCreated, MoveEpisodeFileError> {
        ensure_episode_folder(
            &*self.disk,
            &PermissionSettings::default(),
            EpisodeFolderPaths {
                file_path: &self.file_path,
                season_folder: &self.season_path,
                series_folder: &self.series_path,
                root_folder: Some(&self.root_folder),
            },
        )
    }
}

#[test]
fn should_notify_on_series_folder_creation() {
    let f = move_setup();
    let created = f.ensure().unwrap();
    assert!(created.changed());
    assert_eq!(
        created.series_folder.as_deref(),
        Some(f.series_path.as_str())
    );
}

#[test]
fn should_notify_on_season_folder_creation() {
    let f = move_setup();
    let created = f.ensure().unwrap();
    assert_eq!(
        created.season_folder.as_deref(),
        Some(f.season_path.as_str())
    );
    // The episode folder is the season folder: not created separately.
    assert_eq!(created.episode_folder, None);
    assert_eq!(
        f.disk.count(&format!("create_folder({})", f.season_path)),
        1
    );
}

#[test]
fn should_not_notify_if_series_folder_already_exists() {
    let f = move_setup();
    f.disk.state().folders.insert(f.series_path.clone());
    let created = f.ensure().unwrap();
    assert_eq!(created.series_folder, None);
    assert_eq!(
        f.disk.count(&format!("create_folder({})", f.series_path)),
        0
    );
}

#[test]
fn should_not_notify_when_nothing_created() {
    let f = move_setup();
    f.disk.state().with_folder(&f.season_path, true);
    let created = f.ensure().unwrap();
    assert!(!created.changed());
}

#[test]
fn should_fail_without_root_folder() {
    let f = move_setup();
    let result = ensure_episode_folder(
        &*f.disk,
        &PermissionSettings::default(),
        EpisodeFolderPaths {
            file_path: &f.file_path,
            season_folder: &f.season_path,
            series_folder: &f.series_path,
            root_folder: None,
        },
    );
    assert!(matches!(
        result,
        Err(MoveEpisodeFileError::RootFolderNotFound(_))
    ));

    let missing = os_agnostic(r"C:\Missing");
    let result = ensure_episode_folder(
        &*f.disk,
        &PermissionSettings::default(),
        EpisodeFolderPaths {
            file_path: &f.file_path,
            season_folder: &f.season_path,
            series_folder: &f.series_path,
            root_folder: Some(&missing),
        },
    );
    assert!(matches!(
        result,
        Err(MoveEpisodeFileError::RootFolderNotFound(_))
    ));
}

#[test]
fn created_folders_get_permissions_when_enabled() {
    let f = move_setup();
    let settings = PermissionSettings {
        set_permissions_linux: true,
        chmod_folder: "775".to_string(),
        chown_group: None,
    };
    ensure_episode_folder(
        &*f.disk,
        &settings,
        EpisodeFolderPaths {
            file_path: &f.file_path,
            season_folder: &f.season_path,
            series_folder: &f.series_path,
            root_folder: Some(&f.root_folder),
        },
    )
    .unwrap();

    assert_eq!(
        f.disk
            .count(&format!("set_permissions({}, 775)", f.series_path)),
        1
    );
    assert_eq!(
        f.disk
            .count(&format!("set_permissions({}, 775)", f.season_path)),
        1
    );
}

#[test]
fn transfer_mode_selection() {
    assert_eq!(select_transfer_mode(false, true), TransferMode::MOVE);
    assert_eq!(select_transfer_mode(false, false), TransferMode::MOVE);
    assert_eq!(
        select_transfer_mode(true, true),
        TransferMode::HARD_LINK_OR_COPY
    );
    assert_eq!(select_transfer_mode(true, false), TransferMode::COPY);
}

#[test]
fn episode_file_path_prefers_absolute_path() {
    assert_eq!(
        episode_file_path(Some("/a/b.mkv"), "/tv/S", "x.mkv"),
        "/a/b.mkv"
    );
    assert_eq!(
        episode_file_path(None, "/tv/S", "Season 1/x.mkv"),
        "/tv/S/Season 1/x.mkv"
    );
}

// ---- MediaFileAttributeService ------------------------------------------

#[test]
fn attributes_only_apply_when_enabled_and_swallow_errors() {
    let disk = FakeDisk::new();
    let disabled = PermissionSettings::default();
    set_file_permissions(&*disk, &disabled, "/tv/a.mkv");
    set_folder_permissions(&*disk, &disabled, "/tv");
    assert_eq!(disk.count_prefix("set_permissions"), 0);

    let enabled = PermissionSettings {
        set_permissions_linux: true,
        chmod_folder: "755".to_string(),
        chown_group: Some("media".to_string()),
    };
    disk.on("set_permissions(/tv/a.mkv, 755)", |_| {
        Err(disk_support::io_error("EPERM"))
    });
    set_file_permissions(&*disk, &enabled, "/tv/a.mkv");
    set_folder_permissions(&*disk, &enabled, "/tv");
    assert_eq!(disk.count("set_permissions(/tv/a.mkv, 755)"), 1);
    assert_eq!(disk.count("set_permissions(/tv, 755)"), 1);
}

// ---- transfer_episode_file on a real filesystem -------------------------

#[test]
fn moves_episode_file_into_place() {
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let download = format!("{root}/downloads/Show.S01E01.mkv");
    let series_path = format!("{root}/tv/Show");
    let destination = format!("{series_path}/Season 01/Show - S01E01.mkv");
    std::fs::create_dir_all(format!("{root}/downloads")).unwrap();
    std::fs::create_dir_all(format!("{root}/tv")).unwrap();
    std::fs::write(&download, "episode").unwrap();

    let disk: Arc<dyn DiskProvider> = Arc::new(LocalDiskProvider::new());
    let transfer = DiskTransferService::new(disk.clone()).with_io_wait(Duration::ZERO);
    let permissions = PermissionSettings::default();

    let created = ensure_episode_folder(
        &*disk,
        &permissions,
        EpisodeFolderPaths {
            file_path: &destination,
            season_folder: &format!("{series_path}/Season 01"),
            series_folder: &series_path,
            root_folder: Some(&format!("{root}/tv")),
        },
    )
    .unwrap();
    assert!(created.series_folder.is_some() && created.season_folder.is_some());

    let air = Utc.with_ymd_and_hms(2011, 1, 2, 3, 4, 5).unwrap();
    let input = EpisodeFileTransfer {
        source_path: &download,
        destination_path: &destination,
        series_path: &series_path,
        season_folder: true,
        date_added: Utc::now(),
        mode: select_transfer_mode(false, false),
        air_date: AirDate {
            local: None,
            utc: Some(air),
        },
        file_date: FileDateType::UtcAirDate,
        permissions: &permissions,
    };

    let result = transfer_episode_file(&*disk, &transfer, &input).unwrap();

    assert_eq!(result.relative_path, "Season 01/Show - S01E01.mkv");
    assert_eq!(result.mode, TransferMode::MOVE);
    assert!(!std::path::Path::new(&download).exists());
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), "episode");
    assert_eq!(
        disk.file_get_last_write(&destination).unwrap().timestamp(),
        air.timestamp()
    );

    // Same source and destination is refused.
    let same = EpisodeFileTransfer {
        source_path: &destination,
        ..input.clone()
    };
    assert!(matches!(
        transfer_episode_file(&*disk, &transfer, &same),
        Err(MoveEpisodeFileError::SameFilename(_))
    ));

    // Missing source.
    let missing = EpisodeFileTransfer {
        source_path: &download,
        ..input
    };
    assert!(matches!(
        transfer_episode_file(&*disk, &transfer, &missing),
        Err(MoveEpisodeFileError::FileNotFound(_))
    ));
}

#[test]
fn copies_with_hardlink_fallback() {
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let source = format!("{root}/dl/a.mkv");
    let series_path = format!("{root}/tv/Show");
    let destination = format!("{series_path}/a.mkv");
    std::fs::create_dir_all(format!("{root}/dl")).unwrap();
    std::fs::create_dir_all(&series_path).unwrap();
    std::fs::write(&source, "data").unwrap();

    let disk: Arc<dyn DiskProvider> = Arc::new(LocalDiskProvider::new());
    let transfer: Arc<dyn FileTransfer> =
        Arc::new(DiskTransferService::new(disk.clone()).with_io_wait(Duration::ZERO));
    let permissions = PermissionSettings::default();

    let result = transfer_episode_file(
        &*disk,
        &*transfer,
        &EpisodeFileTransfer {
            source_path: &source,
            destination_path: &destination,
            series_path: &series_path,
            season_folder: false,
            date_added: Utc::now(),
            mode: select_transfer_mode(true, true),
            air_date: AirDate::default(),
            file_date: FileDateType::None,
            permissions: &permissions,
        },
    )
    .unwrap();

    assert!(result.mode == TransferMode::HARD_LINK || result.mode == TransferMode::COPY);
    assert!(std::path::Path::new(&source).exists());
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), "data");
    assert_eq!(result.relative_path, "a.mkv");
}
