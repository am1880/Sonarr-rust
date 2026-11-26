//! Port of upstream `NzbDrone.Core.Test/ProviderTests/RecycleBinProviderTests/*`
//! (`CleanupFixture`, `DeleteDirectoryFixture`, `DeleteFileFixture`,
//! `EmptyFixture`), plus a real-filesystem round trip.

mod disk_support;

use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use disk_support::{os_agnostic, FakeDisk};
use sonarr_core::disk::{
    DiskProvider, DiskResult, DiskTransferService, FileTransfer, LocalDiskProvider,
    RecycleBinProvider, RecycleBinSettings, TransferMode,
};

/// Records transfer calls (upstream mocks `IDiskTransferService`).
#[derive(Default)]
struct FakeTransfer {
    calls: Mutex<Vec<String>>,
}

impl FakeTransfer {
    fn count(&self, call: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == call)
            .count()
    }
}

impl FileTransfer for FakeTransfer {
    fn transfer_folder(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
    ) -> DiskResult<TransferMode> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("transfer_folder({source}, {target}, {mode})"));
        Ok(mode)
    }

    fn transfer_file(
        &self,
        source: &str,
        target: &str,
        mode: TransferMode,
        overwrite: bool,
    ) -> DiskResult<TransferMode> {
        self.calls.lock().unwrap().push(format!(
            "transfer_file({source}, {target}, {mode}, {overwrite})"
        ));
        Ok(mode)
    }

    fn mirror_folder(&self, _source: &str, _target: &str) -> DiskResult<usize> {
        Ok(0)
    }
}

fn subject() -> (Arc<FakeDisk>, Arc<FakeTransfer>, RecycleBinProvider) {
    let disk = FakeDisk::new();
    let transfer = Arc::new(FakeTransfer::default());
    let provider: Arc<dyn DiskProvider> = disk.clone();
    let file_transfer: Arc<dyn FileTransfer> = transfer.clone();
    (
        disk,
        transfer,
        RecycleBinProvider::new(provider, file_transfer),
    )
}

fn with_bin(path: &str, days: u32) -> RecycleBinSettings {
    RecycleBinSettings {
        path: Some(path.to_string()),
        cleanup_days: days,
    }
}

fn without_bin() -> RecycleBinSettings {
    RecycleBinSettings {
        path: Some(String::new()),
        cleanup_days: 7,
    }
}

// ---- CleanupFixture / EmptyFixture -------------------------------------

const RECYCLE_BIN: &str = "/C/Test/RecycleBin";

fn listing_setup(disk: &FakeDisk, recursive: bool) {
    let mut state = disk.state();
    state.directories.insert(
        RECYCLE_BIN.to_string(),
        vec![
            format!("{RECYCLE_BIN}/Folder1"),
            format!("{RECYCLE_BIN}/Folder2"),
            format!("{RECYCLE_BIN}/Folder3"),
        ],
    );
    state.file_listings.insert(
        (RECYCLE_BIN.to_string(), recursive),
        vec![
            format!("{RECYCLE_BIN}/File1.avi"),
            format!("{RECYCLE_BIN}/File2.mkv"),
        ],
    );
}

#[test]
fn cleanup_should_return_if_recycle_bin_not_configured() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, true);

    subject.cleanup(&without_bin()).unwrap();

    assert_eq!(disk.count_prefix("get_directories"), 0);
    assert_eq!(disk.count_prefix("get_files"), 0);
}

#[test]
fn cleanup_should_return_if_recycle_bin_cleanup_days_is_zero() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, true);

    subject.cleanup(&with_bin(RECYCLE_BIN, 0)).unwrap();

    assert_eq!(disk.count_prefix("get_directories"), 0);
    assert_eq!(disk.count_prefix("get_files"), 0);
}

#[test]
fn cleanup_should_delete_all_expired_files() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, true);
    disk.state()
        .last_write
        .insert("*".to_string(), Utc::now() - Duration::days(10));

    subject.cleanup(&with_bin(RECYCLE_BIN, 7)).unwrap();

    assert_eq!(disk.count_prefix("delete_file("), 2);
    assert_eq!(
        disk.count(&format!("remove_empty_subfolders({RECYCLE_BIN})")),
        1
    );
}

#[test]
fn cleanup_should_not_delete_all_non_expired_folders() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, true);
    disk.state()
        .last_write
        .insert("*".to_string(), Utc::now() - Duration::days(3));

    subject.cleanup(&with_bin(RECYCLE_BIN, 7)).unwrap();

    assert_eq!(disk.count_prefix("delete_folder("), 0);
}

#[test]
fn cleanup_should_not_delete_all_non_expired_files() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, true);
    disk.state()
        .last_write
        .insert("*".to_string(), Utc::now() - Duration::days(3));

    subject.cleanup(&with_bin(RECYCLE_BIN, 7)).unwrap();

    assert_eq!(disk.count_prefix("delete_file("), 0);
}

#[test]
fn empty_should_return_if_recycle_bin_not_configured() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, false);

    subject.empty(&without_bin()).unwrap();

    assert_eq!(disk.count_prefix("get_directories"), 0);
}

#[test]
fn empty_should_delete_all_folders() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, false);

    subject.empty(&with_bin(RECYCLE_BIN, 7)).unwrap();

    assert_eq!(disk.count_prefix("delete_folder("), 3);
    assert!(disk
        .state()
        .calls
        .iter()
        .filter(|c| c.starts_with("delete_folder("))
        .all(|c| c.ends_with(", true)")));
}

#[test]
fn empty_should_delete_all_files() {
    let (disk, _, subject) = subject();
    listing_setup(&disk, false);

    subject.empty(&with_bin(RECYCLE_BIN, 7)).unwrap();

    assert_eq!(disk.count_prefix("delete_file("), 2);
}

// ---- DeleteDirectoryFixture ---------------------------------------------

fn bin() -> String {
    os_agnostic(r"C:\Test\Recycle Bin")
}

#[test]
fn delete_folder_should_use_delete_when_recycle_bin_is_not_configured() {
    let (disk, _, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock");

    subject.delete_folder(&without_bin(), &path).unwrap();

    assert_eq!(disk.count(&format!("delete_folder({path}, true)")), 1);
}

#[test]
fn delete_folder_should_use_move_when_recycle_bin_is_configured() {
    let (_, transfer, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock");

    subject.delete_folder(&with_bin(&bin(), 7), &path).unwrap();

    assert_eq!(
        transfer.count(&format!(
            "transfer_folder({path}, {}, Move)",
            os_agnostic(r"C:\Test\Recycle Bin\30 Rock")
        )),
        1
    );
}

#[test]
fn delete_folder_should_call_directory_set_last_write_time() {
    let (disk, _, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock");

    subject.delete_folder(&with_bin(&bin(), 7), &path).unwrap();

    assert_eq!(
        disk.count(&format!(
            "folder_set_last_write_time({})",
            os_agnostic(r"C:\Test\Recycle Bin\30 Rock")
        )),
        1
    );
}

#[test]
fn delete_folder_should_call_file_set_last_write_time_for_each_file() {
    let (disk, _, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock");
    disk.state().file_listings.insert(
        (os_agnostic(r"C:\Test\Recycle Bin\30 Rock"), true),
        vec![
            "File1".to_string(),
            "File2".to_string(),
            "File3".to_string(),
        ],
    );

    subject.delete_folder(&with_bin(&bin(), 7), &path).unwrap();

    assert_eq!(disk.count_prefix("file_set_last_write_time("), 3);
}

// ---- DeleteFileFixture --------------------------------------------------

#[test]
fn delete_file_should_use_delete_when_recycle_bin_is_not_configured() {
    let (disk, _, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\S01E01.avi");

    let result = subject.delete_file(&without_bin(), &path, "").unwrap();

    assert_eq!(result, None);
    assert_eq!(disk.count(&format!("delete_file({path})")), 1);
}

#[test]
fn delete_file_should_use_move_when_recycle_bin_is_configured() {
    let (_, transfer, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\S01E01.avi");
    let expected = os_agnostic(r"C:\Test\Recycle Bin\S01E01.avi");

    let result = subject
        .delete_file(&with_bin(&bin(), 7), &path, "")
        .unwrap();

    assert_eq!(result.as_deref(), Some(expected.as_str()));
    assert_eq!(
        transfer.count(&format!("transfer_file({path}, {expected}, Move, false)")),
        1
    );
}

#[test]
fn delete_file_should_use_alternative_name_if_already_exists() {
    let (disk, transfer, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\S01E01.avi");
    disk.state()
        .with_file(&os_agnostic(r"C:\Test\Recycle Bin\S01E01.avi"), true, 1);
    let expected = os_agnostic(r"C:\Test\Recycle Bin\S01E01_2.avi");

    subject
        .delete_file(&with_bin(&bin(), 7), &path, "")
        .unwrap();

    assert_eq!(
        transfer.count(&format!("transfer_file({path}, {expected}, Move, false)")),
        1
    );
}

#[test]
fn delete_file_should_use_alternative_name_without_extension() {
    let (disk, transfer, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\README");
    disk.state()
        .with_file(&os_agnostic(r"C:\Test\Recycle Bin\README"), true, 1);
    disk.state()
        .with_file(&os_agnostic(r"C:\Test\Recycle Bin\README_2"), true, 1);
    let expected = os_agnostic(r"C:\Test\Recycle Bin\README_3");

    subject
        .delete_file(&with_bin(&bin(), 7), &path, "")
        .unwrap();

    assert_eq!(
        transfer.count(&format!("transfer_file({path}, {expected}, Move, false)")),
        1
    );
}

#[test]
fn delete_file_should_call_file_set_last_write_time() {
    let (disk, _, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\S01E01.avi");

    subject
        .delete_file(&with_bin(&bin(), 7), &path, "")
        .unwrap();

    assert_eq!(
        disk.count(&format!(
            "file_set_last_write_time({})",
            os_agnostic(r"C:\Test\Recycle Bin\S01E01.avi")
        )),
        1
    );
}

#[test]
fn delete_file_should_use_subfolder_when_passed_in() {
    let (_, transfer, subject) = subject();
    let path = os_agnostic(r"C:\Test\TV\30 Rock\S01E01.avi");
    let expected = os_agnostic(r"C:\Test\Recycle Bin\30 Rock\S01E01.avi");

    subject
        .delete_file(&with_bin(&bin(), 7), &path, "30 Rock")
        .unwrap();

    assert_eq!(
        transfer.count(&format!("transfer_file({path}, {expected}, Move, false)")),
        1
    );
}

// ---- Real filesystem ----------------------------------------------------

#[test]
fn real_recycle_bin_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let series = format!("{root}/tv/Series");
    let bin = format!("{root}/bin");
    std::fs::create_dir_all(&series).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(format!("{series}/S01E01.mkv"), "one").unwrap();

    let disk: Arc<dyn DiskProvider> =
        Arc::new(LocalDiskProvider::new().with_io_wait(std::time::Duration::ZERO));
    let transfer: Arc<dyn FileTransfer> =
        Arc::new(DiskTransferService::new(disk.clone()).with_io_wait(std::time::Duration::ZERO));
    let subject = RecycleBinProvider::new(disk.clone(), transfer);
    let settings = with_bin(&bin, 7);

    let recycled = subject
        .delete_file(&settings, &format!("{series}/S01E01.mkv"), "Series")
        .unwrap()
        .unwrap();
    assert_eq!(recycled, format!("{bin}/Series/S01E01.mkv"));
    assert_eq!(std::fs::read_to_string(&recycled).unwrap(), "one");

    // Not expired yet: kept.
    subject.cleanup(&settings).unwrap();
    assert!(std::path::Path::new(&recycled).exists());

    // Expired relative to a future "now": removed, with its empty folder.
    subject
        .cleanup_at(&settings, Utc::now() + Duration::days(8))
        .unwrap();
    assert!(!std::path::Path::new(&recycled).exists());
    assert!(!std::path::Path::new(&format!("{bin}/Series")).exists());

    std::fs::write(format!("{series}/S01E02.mkv"), "two").unwrap();
    subject.delete_folder(&settings, &series).unwrap();
    assert!(!std::path::Path::new(&series).exists());
    assert!(std::path::Path::new(&format!("{bin}/Series/S01E02.mkv")).exists());

    subject.empty(&settings).unwrap();
    assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 0);
}
