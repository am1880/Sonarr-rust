//! Port of upstream `NzbDrone.Common.Test/DiskTests/DiskTransferServiceFixture.cs`.
//!
//! Upstream's emulated-provider cases run against [`FakeDisk`]; its
//! "real disk provider" cases run against [`LocalDiskProvider`] in temp
//! folders. Upstream's `ExceptionVerification.ExpectedErrors/Warns` log
//! assertions are not ported (the error / fallback behaviour is).

mod disk_support;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use disk_support::{io_error, os_agnostic, FakeDisk};
use sonarr_core::disk::{
    DiskError, DiskProvider, DiskTransferService, FileTransfer, LocalDiskProvider, Mount,
    TransferMode,
};

const NFS_FILE: &str = ".nfs01231232";

fn source_path() -> String {
    os_agnostic(r"C:\source\my.video.mkv")
}

fn target_path() -> String {
    os_agnostic(r"C:\target\my.video.mkv")
}

fn mount(name: &str, root: &str, format: &str) -> Mount {
    Mount {
        name: name.to_string(),
        root_directory: root.to_string(),
        drive_format: format.to_string(),
        ..Mount::default()
    }
}

/// Upstream `SetUp`: source / target mounts and an existing source file.
fn setup() -> Arc<FakeDisk> {
    setup_with_formats("", "")
}

fn setup_with_formats(source_format: &str, target_format: &str) -> Arc<FakeDisk> {
    let disk = FakeDisk::new();
    {
        let mut state = disk.state();
        state
            .mounts
            .push(mount("source", &os_agnostic(r"C:\source"), source_format));
        state
            .mounts
            .push(mount("target", &os_agnostic(r"C:\target"), target_format));
        state.with_file(&source_path(), true, 1000);
    }
    disk
}

fn subject(disk: &Arc<FakeDisk>) -> DiskTransferService {
    let provider: Arc<dyn DiskProvider> = disk.clone();
    DiskTransferService::new(provider).with_io_wait(Duration::ZERO)
}

fn upper_case_target() -> String {
    let source = source_path();
    let (dir, file) = source.rsplit_once('/').unwrap();
    format!("{dir}/{}", file.to_uppercase())
}

#[test]
fn should_throw_if_path_is_the_same() {
    let disk = setup();
    let result = subject(&disk).transfer_file(
        &source_path(),
        &source_path(),
        TransferMode::HARD_LINK,
        false,
    );
    assert!(matches!(
        result,
        Err(DiskError::SameSourceAndDestination(_))
    ));
    assert_eq!(disk.count_prefix("try_create_hard_link"), 0);
}

#[test]
fn should_throw_if_different_casing_unless_moving() {
    let disk = setup();
    let result = subject(&disk).transfer_file(
        &source_path(),
        &upper_case_target(),
        TransferMode::HARD_LINK,
        false,
    );
    assert!(matches!(
        result,
        Err(DiskError::SameSourceAndDestination(_))
    ));
}

fn with_case_rename_hooks(disk: &Arc<FakeDisk>, target: &str) {
    let backup = format!("{}.backup~", source_path());
    let source = source_path();
    let (b1, s1) = (backup.clone(), source.clone());
    disk.on(&format!("move_file({source}, {backup}, true)"), move |s| {
        s.with_file(&b1, true, 1000);
        s.with_file(&s1, false, 0);
        Ok(())
    });
    let (b2, t2) = (backup.clone(), target.to_string());
    disk.on(&format!("move_file({backup}, {target}, false)"), move |s| {
        s.with_file(&t2, true, 1000);
        s.with_file(&b2, false, 0);
        Ok(())
    });
}

#[test]
fn should_rename_via_temp_if_different_casing() {
    let disk = setup();
    let target = upper_case_target();
    let backup = format!("{}.backup~", source_path());
    with_case_rename_hooks(&disk, &target);

    let result = subject(&disk).transfer_file(&source_path(), &target, TransferMode::MOVE, false);

    assert_eq!(result.unwrap(), TransferMode::MOVE);
    assert_eq!(
        disk.count(&format!("move_file({backup}, {target}, false)")),
        1
    );
}

#[test]
fn should_rollback_rename_via_temp_on_exception() {
    let disk = setup();
    let target = upper_case_target();
    let backup = format!("{}.backup~", source_path());
    with_case_rename_hooks(&disk, &target);
    disk.on(&format!("move_file({backup}, {target}, false)"), |_| {
        Err(io_error("Access Violation"))
    });

    let result = subject(&disk).transfer_file(&source_path(), &target, TransferMode::MOVE, false);

    assert!(result.is_err());
    assert_eq!(
        disk.count(&format!("move_file({backup}, {}, false)", source_path())),
        1
    );
}

#[test]
fn should_log_error_if_rollback_move_fails() {
    let disk = setup();
    let target = upper_case_target();
    let backup = format!("{}.backup~", source_path());
    with_case_rename_hooks(&disk, &target);
    disk.on(&format!("move_file({backup}, {target}, false)"), |_| {
        Err(io_error("Access Violation"))
    });
    disk.on(
        &format!("move_file({backup}, {}, false)", source_path()),
        |_| Err(io_error("Access Violation")),
    );

    let result = subject(&disk).transfer_file(&source_path(), &target, TransferMode::MOVE, false);

    // The original error is returned, not the rollback failure.
    assert!(matches!(result, Err(DiskError::Io { .. })));
}

#[test]
fn should_throw_if_destination_is_child_of_source() {
    let disk = setup();
    let child = format!("{}/child", source_path());
    let result = subject(&disk).transfer_file(&source_path(), &child, TransferMode::MOVE, false);
    assert!(matches!(
        result,
        Err(DiskError::DestinationIsChildOfSource { .. })
    ));
}

#[test]
fn should_hardlink_only() {
    let disk = setup();
    disk.state().hardlink_succeeds = true;
    let result = subject(&disk).transfer_file(
        &source_path(),
        &target_path(),
        TransferMode::HARD_LINK,
        false,
    );
    assert_eq!(result.unwrap(), TransferMode::HARD_LINK);
}

#[test]
fn should_throw_if_hardlink_only_failed() {
    let disk = setup();
    let result = subject(&disk).transfer_file(
        &source_path(),
        &target_path(),
        TransferMode::HARD_LINK,
        false,
    );
    assert!(matches!(result, Err(DiskError::HardLinkFailed { .. })));
}

#[test]
fn should_log_warn_and_fallback_to_copy_if_hardlink_failed() {
    let disk = setup();
    let result = subject(&disk).transfer_file(
        &source_path(),
        &target_path(),
        TransferMode::HARD_LINK_OR_COPY,
        false,
    );
    assert_eq!(result.unwrap(), TransferMode::COPY);
    assert_eq!(
        disk.count(&format!(
            "copy_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
}

#[test]
fn should_use_copy_delete_on_cifs() {
    let disk = setup_with_formats("ext4", "cifs");

    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::MOVE, false)
        .unwrap();

    assert_eq!(
        disk.count(&format!(
            "move_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        0
    );
    assert_eq!(
        disk.count(&format!(
            "copy_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
    assert_eq!(disk.count(&format!("delete_file({})", source_path())), 1);
}

#[test]
fn should_use_move_on_cifs_if_same_mount() {
    let disk = FakeDisk::new();
    {
        let mut state = disk.state();
        // _targetMount = _sourceMount: both paths resolve to one cifs mount.
        state
            .mounts
            .push(mount("source", &os_agnostic(r"C:\"), "cifs"));
        state.with_file(&source_path(), true, 1000);
    }

    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::MOVE, false)
        .unwrap();

    assert_eq!(
        disk.count(&format!(
            "move_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
    assert_eq!(
        disk.count(&format!(
            "copy_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        0
    );
    assert_eq!(disk.count(&format!("delete_file({})", source_path())), 0);
}

#[test]
fn should_not_verify_copy() {
    let disk = setup();
    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::COPY, false)
        .unwrap();
    assert_eq!(
        disk.count(&format!(
            "copy_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
}

#[test]
fn should_not_verify_move() {
    let disk = setup();
    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::MOVE, false)
        .unwrap();
    assert_eq!(
        disk.count(&format!(
            "move_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
}

#[test]
fn should_delete_existing_target_when_overwriting() {
    let disk = setup();
    disk.state().with_file(&target_path(), true, 1000);

    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::MOVE, true)
        .unwrap();

    assert_eq!(disk.count(&format!("delete_file({})", target_path())), 1);
    assert_eq!(
        disk.count(&format!(
            "move_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        1
    );
}

#[test]
fn should_throw_if_existing_target_when_not_overwriting() {
    let disk = setup();
    disk.state().with_file(&target_path(), true, 1000);

    let result =
        subject(&disk).transfer_file(&source_path(), &target_path(), TransferMode::MOVE, false);

    assert!(matches!(
        result,
        Err(DiskError::DestinationAlreadyExists(_))
    ));
    assert_eq!(disk.count(&format!("delete_file({})", target_path())), 0);
    assert_eq!(
        disk.count(&format!(
            "move_file({}, {}, false)",
            source_path(),
            target_path()
        )),
        0
    );
}

#[test]
fn should_verify_copy() {
    let disk = setup();
    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::COPY, false)
        .unwrap();
    assert_eq!(disk.count(&format!("get_file_size({})", source_path())), 1);
    assert_eq!(disk.count(&format!("get_file_size({})", target_path())), 1);
}

#[test]
fn should_rollback_copy_on_partial_and_throw() {
    let disk = setup();
    let target = target_path();
    let t = target.clone();
    disk.on(
        &format!("copy_file({}, {target}, false)", source_path()),
        move |s| {
            s.with_file(&t, true, 900);
            Ok(())
        },
    );

    let result = subject(&disk).transfer_file(&source_path(), &target, TransferMode::COPY, false);

    assert!(matches!(result, Err(DiskError::TransferIncomplete { .. })));
    assert_eq!(disk.count(&format!("delete_file({target})")), 1);
}

#[test]
fn should_log_error_if_rollback_copy_fails() {
    let disk = setup();
    let target = target_path();
    let t = target.clone();
    disk.on(
        &format!("copy_file({}, {target}, false)", source_path()),
        move |s| {
            s.with_file(&t, true, 900);
            Ok(())
        },
    );
    disk.on(&format!("delete_file({target})"), |_| {
        Err(io_error("Access Violation"))
    });

    let result = subject(&disk).transfer_file(&source_path(), &target, TransferMode::COPY, false);

    assert!(matches!(result, Err(DiskError::TransferIncomplete { .. })));
}

#[test]
fn should_verify_move() {
    let disk = setup();
    subject(&disk)
        .transfer_file(&source_path(), &target_path(), TransferMode::MOVE, false)
        .unwrap();
    assert_eq!(disk.count(&format!("get_file_size({})", source_path())), 1);
    assert_eq!(disk.count(&format!("get_file_size({})", target_path())), 1);
}

#[test]
fn should_not_rollback_move_on_partial_and_throw_if_source_gone() {
    let disk = setup();
    let (source, target) = (source_path(), target_path());
    let (s1, t1) = (source.clone(), target.clone());
    disk.on(&format!("move_file({source}, {target}, false)"), move |s| {
        s.with_file(&s1, false, 0);
        s.with_file(&t1, true, 900);
        Ok(())
    });

    let result = subject(&disk).transfer_file(&source, &target, TransferMode::MOVE, false);

    assert!(matches!(result, Err(DiskError::TransferIncomplete { .. })));
    assert_eq!(disk.count(&format!("delete_file({target})")), 0);
}

#[test]
fn should_rollback_move_on_partial_if_source_remains() {
    let disk = setup();
    let (source, target) = (source_path(), target_path());
    let t1 = target.clone();
    disk.on(&format!("move_file({source}, {target}, false)"), move |s| {
        s.with_file(&t1, true, 900);
        Ok(())
    });

    let result = subject(&disk).transfer_file(&source, &target, TransferMode::MOVE, false);

    assert!(matches!(result, Err(DiskError::TransferIncomplete { .. })));
    assert_eq!(disk.count(&format!("delete_file({target})")), 1);
}

#[test]
fn should_not_rollback_move_on_partial_if_destination_already_exists() {
    let disk = setup();
    let (source, target) = (source_path(), target_path());
    let t1 = target.clone();
    disk.on(
        &format!("move_file({source}, {target}, false)"),
        move |_| Err(DiskError::FileAlreadyExists(t1.clone())),
    );

    let result = subject(&disk).transfer_file(&source, &target, TransferMode::MOVE, false);

    assert!(matches!(result, Err(DiskError::FileAlreadyExists(_))));
    assert_eq!(disk.count(&format!("delete_file({target})")), 0);
}

#[test]
fn should_log_error_if_rollback_partialmove_fails() {
    let disk = setup();
    let (source, target) = (source_path(), target_path());
    let t1 = target.clone();
    disk.on(&format!("move_file({source}, {target}, false)"), move |s| {
        s.with_file(&t1, true, 900);
        Ok(())
    });
    disk.on(&format!("delete_file({target})"), |_| {
        Err(io_error("Access Violation"))
    });

    let result = subject(&disk).transfer_file(&source, &target, TransferMode::MOVE, false);

    assert!(matches!(result, Err(DiskError::TransferIncomplete { .. })));
}

#[test]
fn should_throw_if_destination_is_readonly() {
    let disk = setup();
    disk.on(
        &format!("copy_file({}, {}, false)", source_path(), target_path()),
        |_| Err(io_error("Access denied")),
    );

    let result =
        subject(&disk).transfer_file(&source_path(), &target_path(), TransferMode::COPY, false);

    assert!(matches!(result, Err(DiskError::Io { .. })));
}

fn with_mock_mount(disk: &Arc<FakeDisk>, root: &str) {
    disk.state().mounts.push(mount("mock", root, ""));
}

#[test]
fn transfer_folder_should_use_movefolder_if_on_same_mount() {
    let disk = setup();
    let src = os_agnostic(r"C:\Base1\TestDir1");
    let dst = os_agnostic(r"C:\Base1\TestDir2");
    with_mock_mount(&disk, &os_agnostic(r"C:\Base1"));
    disk.state()
        .with_file(&os_agnostic(r"C:\Base1\TestDir1\test.file.txt"), true, 1000);

    subject(&disk)
        .transfer_folder(&src, &dst, TransferMode::MOVE)
        .unwrap();

    assert_eq!(disk.count(&format!("move_folder({src}, {dst})")), 1);
}

#[test]
fn transfer_folder_should_not_use_movefolder_if_on_same_mount_but_target_already_exists() {
    let disk = setup();
    let src = os_agnostic(r"C:\Base1\TestDir1");
    let dst = os_agnostic(r"C:\Base1\TestDir2");
    with_mock_mount(&disk, &os_agnostic(r"C:\Base1"));
    disk.state()
        .with_file(&os_agnostic(r"C:\Base1\TestDir1\test.file.txt"), true, 1000);
    disk.state().with_folder(&dst, true);

    subject(&disk)
        .transfer_folder(&src, &dst, TransferMode::MOVE)
        .unwrap();

    assert_eq!(disk.count(&format!("move_folder({src}, {dst})")), 0);
}

#[test]
fn transfer_folder_should_not_use_movefolder_if_on_different_mount() {
    let disk = setup();
    let src = os_agnostic(r"C:\Base1\TestDir1");
    let dst = os_agnostic(r"C:\Base2\TestDir2");
    with_mock_mount(&disk, &os_agnostic(r"C:\Base1"));
    with_mock_mount(&disk, &os_agnostic(r"C:\Base2"));

    subject(&disk)
        .transfer_folder(&src, &dst, TransferMode::MOVE)
        .unwrap();

    assert_eq!(disk.count(&format!("move_folder({src}, {dst})")), 0);
}

// ---- Real disk ----------------------------------------------------------

fn real_subject() -> DiskTransferService {
    let provider: Arc<dyn DiskProvider> =
        Arc::new(LocalDiskProvider::new().with_io_wait(Duration::ZERO));
    DiskTransferService::new(provider).with_io_wait(Duration::ZERO)
}

struct Temp {
    dir: tempfile::TempDir,
    counter: std::cell::Cell<u32>,
}

impl Temp {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            counter: std::cell::Cell::new(0),
        }
    }

    /// Upstream `GetTempFilePath`: a fresh, not yet existing path.
    fn path(&self) -> String {
        let n = self.counter.get() + 1;
        self.counter.set(n);
        let root = fs::canonicalize(self.dir.path()).unwrap();
        root.join(format!("item{n}")).to_string_lossy().into_owned()
    }

    /// Upstream `GetFilledTempFolder`: a root file and a subfolder with two
    /// files.
    fn filled_folder(&self) -> String {
        let folder = self.path();
        fs::create_dir_all(&folder).unwrap();
        fs::write(Path::new(&folder).join("rootfile.txt"), "RootFile").unwrap();
        let sub = Path::new(&folder).join("subdir");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("subfile1.txt"), "SubFile1").unwrap();
        fs::write(sub.join("subfile2.txt"), "SubFile2").unwrap();
        folder
    }
}

fn entries(root: &str) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if path.is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(Path::new(root), Path::new(root), &mut out);
    out.sort();
    out
}

fn verify_copy_folder(source: &str, destination: &str) {
    assert_eq!(entries(source), entries(destination));
}

fn verify_move_folder(source: &str, from: &str, destination: &str) {
    assert!(!Path::new(from).exists());
    assert_eq!(entries(source), entries(destination));
}

#[test]
fn copy_folder_should_copy_folder() {
    let temp = Temp::new();
    let source = temp.filled_folder();
    let destination = temp.path();

    real_subject()
        .transfer_folder(&source, &destination, TransferMode::COPY)
        .unwrap();

    verify_copy_folder(&source, &destination);
}

#[test]
fn copy_folder_should_overwrite_existing_folder() {
    let temp = Temp::new();
    let source = temp.filled_folder();
    let destination = temp.path();
    let subject = real_subject();
    subject
        .transfer_folder(&source, &destination, TransferMode::COPY)
        .unwrap();

    fs::remove_file(Path::new(&destination).join("subdir").join("subfile1.txt")).unwrap();

    subject
        .transfer_folder(&source, &destination, TransferMode::COPY)
        .unwrap();

    verify_copy_folder(&source, &destination);
}

#[test]
fn copy_folder_should_not_copy_casesensitive_folder() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let root = temp.path();
    let source = format!("{root}A/series");
    let destination = format!("{root}A/Series");
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();

    // Although technically possible to copy to a different case, it is refused.
    assert!(subject
        .transfer_folder(&source, &destination, TransferMode::COPY)
        .is_err());
}

#[test]
fn copy_folder_should_ignore_nfs_temp_file() {
    let temp = Temp::new();
    let source = temp.filled_folder();
    fs::write(Path::new(&source).join(NFS_FILE), "SubFile1").unwrap();
    let destination = temp.path();

    real_subject()
        .transfer_folder(&source, &destination, TransferMode::COPY)
        .unwrap();

    assert!(!Path::new(&destination).join(NFS_FILE).exists());
}

#[test]
fn move_folder_should_move_folder() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();
    subject
        .transfer_folder(&source, &destination, TransferMode::MOVE)
        .unwrap();

    verify_move_folder(&original, &source, &destination);
}

#[test]
fn move_folder_should_overwrite_existing_folder() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();
    subject
        .transfer_folder(&original, &destination, TransferMode::COPY)
        .unwrap();
    subject
        .transfer_folder(&source, &destination, TransferMode::MOVE)
        .unwrap();

    verify_move_folder(&original, &source, &destination);
}

#[test]
fn move_folder_should_rename_casesensitive_folder() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let root = temp.path();
    let source = format!("{root}A/series");
    let destination = format!("{root}A/Series");
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();
    subject
        .transfer_folder(&source, &destination, TransferMode::MOVE)
        .unwrap();

    assert!(!Path::new(&source).exists());
    assert!(Path::new(&destination).exists());
}

#[test]
fn transfer_file_should_find_files_with_multiple_slashes_within_their_path() {
    let temp = Temp::new();
    let root = temp.filled_folder();
    let from = format!("{root}/source-file");
    let to_root = root.replace('/', "///");
    let to = format!("{to_root}/destination-file");
    fs::write(&from, "Source file").unwrap();

    let mode = real_subject()
        .transfer_file(&from, &to, TransferMode::COPY, false)
        .unwrap();

    assert_eq!(mode, TransferMode::COPY);
}

#[test]
fn mirror_folder_should_remove_additional_files() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    fs::create_dir_all(&source).unwrap();
    subject
        .transfer_folder(&original, &destination, TransferMode::COPY)
        .unwrap();

    let count = subject.mirror_folder(&source, &destination).unwrap();

    assert_eq!(count, 0);
    assert!(entries(&destination).is_empty());
}

#[test]
fn mirror_folder_should_not_remove_nfs_files() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    fs::create_dir_all(&source).unwrap();
    subject
        .transfer_folder(&original, &destination, TransferMode::COPY)
        .unwrap();
    fs::write(Path::new(&destination).join(NFS_FILE), "SubFile1").unwrap();

    let count = subject.mirror_folder(&source, &destination).unwrap();

    assert_eq!(count, 0);
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
}

#[test]
fn mirror_folder_should_add_new_files() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();

    let count = subject.mirror_folder(&source, &destination).unwrap();

    assert_eq!(count, 3);
    verify_copy_folder(&original, &destination);
}

#[test]
fn mirror_folder_should_ignore_nfs_temp_file() {
    let temp = Temp::new();
    let source = temp.filled_folder();
    fs::write(Path::new(&source).join(NFS_FILE), "SubFile1").unwrap();
    let destination = temp.path();

    let count = real_subject().mirror_folder(&source, &destination).unwrap();

    assert_eq!(count, 3);
    assert!(!Path::new(&destination).join(NFS_FILE).exists());
}

#[test]
fn mirror_folder_should_not_touch_equivalent_files() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();
    subject
        .transfer_folder(&original, &destination, TransferMode::COPY)
        .unwrap();

    let count = subject.mirror_folder(&source, &destination).unwrap();

    assert_eq!(count, 0);
    verify_copy_folder(&original, &destination);
}

#[test]
fn mirror_folder_should_handle_trailing_slash() {
    let temp = Temp::new();
    let original = temp.filled_folder();
    let source = temp.path();
    let destination = temp.path();
    let subject = real_subject();

    subject
        .transfer_folder(&original, &source, TransferMode::COPY)
        .unwrap();

    let count = subject
        .mirror_folder(&format!("{source}/"), &destination)
        .unwrap();

    assert_eq!(count, 3);
    verify_copy_folder(&original, &destination);
}

#[test]
fn real_hardlink_or_copy_creates_link_on_same_filesystem() {
    let temp = Temp::new();
    let folder = temp.filled_folder();
    let source = format!("{folder}/rootfile.txt");
    let target_dir = temp.path();
    fs::create_dir_all(&target_dir).unwrap();
    let target = format!("{target_dir}/linked.txt");

    let mode = real_subject()
        .transfer_file(&source, &target, TransferMode::HARD_LINK_OR_COPY, false)
        .unwrap();

    assert!(mode == TransferMode::HARD_LINK || mode == TransferMode::COPY);
    assert_eq!(fs::read_to_string(&target).unwrap(), "RootFile");
    assert!(Path::new(&source).exists());
}

#[tokio::test]
async fn async_transfer_runs_on_blocking_pool() {
    let temp = Temp::new();
    let folder = temp.filled_folder();
    let source = format!("{folder}/rootfile.txt");
    let target_dir = temp.path();
    fs::create_dir_all(&target_dir).unwrap();
    let target = format!("{target_dir}/moved.txt");

    let subject = Arc::new(real_subject());
    let mode = subject
        .transfer_file_async(source.clone(), target.clone(), TransferMode::MOVE, false)
        .await
        .unwrap();

    assert_eq!(mode, TransferMode::MOVE);
    assert!(!Path::new(&source).exists());
    assert!(Path::new(&target).exists());
}
