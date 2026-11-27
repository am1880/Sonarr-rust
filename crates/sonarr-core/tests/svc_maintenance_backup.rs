//! Backups: create → list → restore round trip on temporary folders,
//! retention clean-up, validation and zip-slip rejection.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sonarr_core::app::AppContext;
use sonarr_core::services::activity::backups::BackupType;
use sonarr_core::services::maintenance::backup::{
    apply_pending_restore, BackupError, BackupService, CONFIG_RESTORE, DB_RESTORE,
};
use sonarr_core::services::settings::ConfigService;
use sonarr_db::Database;

const CONFIG_XML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n<Config>\n  <ApiKey>0123456789abcdef0123456789abcdef</ApiKey>\n</Config>\n";

struct Fixture {
    ctx: AppContext,
    data: tempfile::TempDir,
    temp: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        // A file database: `VACUUM INTO` from sqlx's in-memory databases
        // writes into SQLite's memory VFS instead of a file.
        let data = tempfile::tempdir().unwrap();
        let db = Database::open_main(data.path()).await.unwrap();
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join("config.xml"), CONFIG_XML).unwrap();
        let ctx = AppContext::new(db, None, data.path(), reqwest::Client::new());
        Self { ctx, data, temp }
    }

    fn service(&self) -> BackupService {
        BackupService::new(&self.ctx)
            .with_temp_folder(self.temp.path())
            .with_version("4.0.12.2823")
    }
}

fn zip_names(path: &Path) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[tokio::test]
async fn create_list_restore_round_trip() {
    let f = Fixture::new().await;
    ConfigService::new(&f.ctx)
        .set_value("cleanuptestmarker", "before-backup")
        .await
        .unwrap();
    let path = f.service().backup(BackupType::Manual).await.unwrap();

    // Upstream's name and folder.
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let re = regex::Regex::new(
        r"^sonarr_backup_v4\.0\.12\.2823_\d{4}\.\d{2}\.\d{2}_\d{2}\.\d{2}\.\d{2}\.zip$",
    )
    .unwrap();
    assert!(re.is_match(&name), "{name}");
    assert_eq!(
        path.parent().unwrap(),
        f.data.path().join("Backups").join("manual")
    );
    assert_eq!(zip_names(&path), ["INFO", "config.xml", "sonarr.db"]);

    let list = f.service().list().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, name);
    assert_eq!(list[0].backup_type, BackupType::Manual);

    // The live database moves on after the backup.
    ConfigService::new(&f.ctx)
        .set_value("cleanuptestmarker", "after-backup")
        .await
        .unwrap();
    std::fs::write(
        f.data.path().join("config.xml"),
        "<Config><ApiKey>changed</ApiKey></Config>",
    )
    .unwrap();

    let outcome = f.service().restore_id(list[0].id).await.unwrap();
    assert!(outcome.database && outcome.config);
    assert!(f.data.path().join(DB_RESTORE).is_file());
    assert!(f.data.path().join(CONFIG_RESTORE).is_file());
    // Nothing live is replaced before the restart.
    assert!(std::fs::read_to_string(f.data.path().join("config.xml"))
        .unwrap()
        .contains("changed"));

    // Applied when the databases are closed (shutdown / next start).
    f.ctx.main_db().close().await;
    std::fs::write(f.data.path().join("sonarr.db"), b"old database").unwrap();
    std::fs::write(f.data.path().join("sonarr.db-wal"), b"old wal").unwrap();
    let applied = apply_pending_restore(f.data.path()).unwrap();
    assert!(applied.database && applied.config);
    assert!(!f.data.path().join(DB_RESTORE).exists());
    assert!(!f.data.path().join("sonarr.db-wal").exists());
    assert_eq!(
        std::fs::read_to_string(f.data.path().join("config.xml")).unwrap(),
        CONFIG_XML
    );
    let kept: Vec<_> = std::fs::read_dir(f.data.path().join("Backups"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("restore_replaced_")
        })
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        std::fs::read(kept[0].path().join("sonarr.db")).unwrap(),
        b"old database"
    );
    assert!(std::fs::read_to_string(kept[0].path().join("config.xml"))
        .unwrap()
        .contains("changed"));

    // The restored database is the snapshot.
    let restored = Database::open_main(f.data.path()).await.unwrap();
    let marker: (String,) =
        sqlx::query_as("SELECT \"Value\" FROM \"Config\" WHERE \"Key\" = 'cleanuptestmarker'")
            .fetch_one(restored.pool())
            .await
            .unwrap();
    assert_eq!(marker.0, "before-backup");
    restored.close().await;

    // Nothing pending: a no-op.
    let again = apply_pending_restore(f.data.path()).unwrap();
    assert!(!again.database && !again.config);
}

#[tokio::test]
async fn scheduled_backups_clean_up_old_ones() {
    let f = Fixture::new().await;
    ConfigService::new(&f.ctx)
        .set_value("backupretention", "7")
        .await
        .unwrap();
    let folder = f.data.path().join("Backups").join("scheduled");
    std::fs::create_dir_all(&folder).unwrap();
    let old = folder.join("sonarr_backup_v4.0.0.0_2020.01.01_00.00.00.zip");
    std::fs::write(&old, b"x").unwrap();
    let file = std::fs::File::options().write(true).open(&old).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(30 * 86_400))
        .unwrap();
    drop(file);
    let manual_old = f.data.path().join("Backups").join("manual");
    std::fs::create_dir_all(&manual_old).unwrap();
    let manual_old = manual_old.join("sonarr_backup_v4.0.0.0_2020.01.01_00.00.00.zip");
    std::fs::write(&manual_old, b"x").unwrap();

    f.service().backup(BackupType::Scheduled).await.unwrap();
    assert!(!old.exists(), "old scheduled backup kept");
    assert!(manual_old.exists(), "manual backups are never cleaned up");
    let list = f.service().list().await.unwrap();
    assert_eq!(
        list.iter()
            .filter(|b| b.backup_type == BackupType::Scheduled)
            .count(),
        1
    );

    // Manual backups do not clean up either.
    f.service().backup(BackupType::Manual).await.unwrap();
    assert!(manual_old.exists());
    // Custom backup folder.
    let custom = tempfile::tempdir().unwrap();
    ConfigService::new(&f.ctx)
        .set_value("backupfolder", &custom.path().display().to_string())
        .await
        .unwrap();
    let p = f.service().backup(BackupType::Manual).await.unwrap();
    assert!(p.starts_with(custom.path().join("manual")));
}

#[tokio::test]
async fn zip_slip_and_invalid_archives_are_refused() {
    let f = Fixture::new().await;
    let real = f.service().backup(BackupType::Manual).await.unwrap();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&real).unwrap()).unwrap();
    let mut db = Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("sonarr.db").unwrap(), &mut db).unwrap();

    let uploads = tempfile::tempdir().unwrap();
    for evil in [
        "../evil.txt",
        "/tmp/evil.txt",
        "sub/../../evil.txt",
        "..\\evil.txt",
    ] {
        let zip = uploads.path().join("evil.zip");
        write_zip(&zip, &[("sonarr.db", &db), (evil, b"pwned")]);
        let err = f.service().restore_file(&zip).await.unwrap_err();
        assert!(
            matches!(err, BackupError::Invalid(ref m) if m.contains("unsafe path")),
            "{evil}: {err}"
        );
        assert!(
            !f.data.path().join(DB_RESTORE).exists(),
            "{evil}: staged anyway"
        );
        assert!(!f.temp.path().join("evil.txt").exists());
        assert!(!f.data.path().parent().unwrap().join("evil.txt").exists());
    }

    // Not a database.
    let zip = uploads.path().join("junk.zip");
    write_zip(&zip, &[("sonarr.db", b"not a database at all, just text")]);
    assert!(matches!(
        f.service().restore_file(&zip).await,
        Err(BackupError::Invalid(_))
    ));

    // Not a config.
    write_zip(&zip, &[("config.xml", b"<html></html>")]);
    assert!(matches!(
        f.service().restore_file(&zip).await,
        Err(BackupError::Invalid(_))
    ));

    // Nothing to restore: upstream's 404.
    write_zip(&zip, &[("readme.txt", b"hello")]);
    assert!(matches!(
        f.service().restore_file(&zip).await,
        Err(BackupError::NotFound(_))
    ));
    assert!(!f.data.path().join(DB_RESTORE).exists());
    assert!(!f.data.path().join(CONFIG_RESTORE).exists());

    // Old upstream name, and bare uploads.
    write_zip(&zip, &[("NzbDrone.db", &db)]);
    assert!(f.service().restore_file(&zip).await.unwrap().database);
    let bare = uploads.path().join("upload.xml");
    std::fs::write(&bare, CONFIG_XML).unwrap();
    let outcome = f.service().restore_file(&bare).await.unwrap();
    assert!(outcome.config && !outcome.database);
}
