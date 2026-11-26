//! Ports of upstream `NzbDrone.Common.Test/DiskTests/DiskProviderFixtureBase.cs`,
//! `FreeSpaceFixtureBase.cs` and `NzbDrone.Mono.Test/DiskProviderTests/*`
//! (`DiskProviderFixture`, `FreeSpaceFixture`, `FindDriveTypeFixture`,
//! `SymbolicLinkResolverFixture`), plus `/proc/mounts` parsing.

#![cfg(unix)]

mod disk_support;

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use disk_support::os_agnostic;
use sonarr_core::disk::mount::{find_drive_type, parse_proc_filesystems, parse_proc_mounts};
use sonarr_core::disk::permissions::{
    compute_permissions, is_valid_folder_permission_mask, lookup_group_in, parse_umask,
    to_octal_permission_string,
};
use sonarr_core::disk::{
    get_complete_real_path, is_special_folder, DiskError, DiskProvider, DriveType,
    LocalDiskProvider, Mount, MountOptions,
};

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

    fn root(&self) -> String {
        fs::canonicalize(self.dir.path())
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    fn path(&self) -> String {
        let n = self.counter.get() + 1;
        self.counter.set(n);
        format!("{}/item{n}", self.root())
    }
}

fn subject() -> LocalDiskProvider {
    LocalDiskProvider::new().with_io_wait(Duration::ZERO)
}

fn is_root() -> bool {
    effective_uid() == 0
}

/// Effective uid without extra dependencies: the owner of a file we create.
fn effective_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().metadata().unwrap().uid()
}

fn mode_of(path: &str) -> String {
    to_octal_permission_string(fs::metadata(path).unwrap().permissions().mode())
}

fn chmod(path: &str, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Upstream `SetWritePermissionsInternal`.
fn set_write_permissions(path: &str, writable: bool, setgid: bool) {
    let mut mode = fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    if writable {
        mode |= 0o222;
    } else {
        mode &= !0o222;
    }
    if setgid {
        mode |= 0o2000;
    } else {
        mode &= !0o2000;
    }
    chmod(path, mode);
}

fn set_read_only(path: &str) {
    let mode = fs::metadata(path).unwrap().permissions().mode() & !0o222;
    chmod(path, mode);
}

// ---- DiskProviderFixtureBase -------------------------------------------

#[test]
fn writealltext_should_truncate_existing() {
    let temp = Temp::new();
    let file = temp.path();
    let subject = subject();

    subject
        .write_all_text(&file, "A pretty long string")
        .unwrap();
    subject.write_all_text(&file, "A short string").unwrap();

    assert_eq!(subject.read_all_text(&file).unwrap(), "A short string");
}

#[test]
fn directory_exist_should_be_able_to_find_existing_folder() {
    let temp = Temp::new();
    assert!(subject().folder_exists(&temp.root()));
}

#[test]
fn directory_exist_should_not_be_able_to_find_none_existing_folder() {
    assert!(!subject().folder_exists(&os_agnostic(r"C:\ThisBetterNotExist\")));
}

#[test]
fn folder_writable_should_return_true_for_writable_directory() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();

    assert!(subject().folder_writable(&folder));
    assert!(!Path::new(&folder).join("sonarr_write_test.txt").exists());
}

#[test]
fn folder_writable_should_return_false_for_unwritable_directory() {
    if is_root() {
        // Upstream: Assert.Inconclusive("Need non-root user to test write permissions.")
        eprintln!("skipped: needs a non-root user to test write permissions");
        return;
    }
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();

    set_write_permissions(&folder, false, false);
    let result = subject().folder_writable(&folder);
    set_write_permissions(&folder, true, false);

    assert!(!result);
}

#[test]
fn move_file_should_overwrite_existing_file() {
    let temp = Temp::new();
    let (source1, source2, destination) = (temp.path(), temp.path(), temp.path());
    fs::write(&source1, "SourceFile1").unwrap();
    fs::write(&source2, "SourceFile2").unwrap();
    let subject = subject();

    subject.move_file(&source1, &destination, false).unwrap();
    subject.move_file(&source2, &destination, true).unwrap();

    assert!(Path::new(&destination).exists());
    assert_eq!(fs::read_to_string(&destination).unwrap(), "SourceFile2");
}

#[test]
fn move_file_should_not_overwrite_existing_file_without_flag() {
    let temp = Temp::new();
    let (source, destination) = (temp.path(), temp.path());
    fs::write(&source, "Source").unwrap();
    fs::write(&destination, "Destination").unwrap();

    let result = subject().move_file(&source, &destination, false);

    assert!(matches!(result, Err(DiskError::FileAlreadyExists(_))));
    assert_eq!(fs::read_to_string(&destination).unwrap(), "Destination");
}

#[test]
fn move_file_should_not_move_overwrite_itself() {
    let temp = Temp::new();
    let source = temp.path();
    fs::write(&source, "SourceFile1").unwrap();

    let result = subject().move_file(&source, &source, true);

    assert!(matches!(
        result,
        Err(DiskError::SameSourceAndDestination(_))
    ));
    assert!(Path::new(&source).exists());
}

#[test]
fn should_be_able_to_move_read_only_file() {
    let temp = Temp::new();
    let (source, destination) = (temp.path(), temp.path());
    let subject = subject();
    subject.write_all_text(&source, "SourceFile").unwrap();
    subject
        .write_all_text(&destination, "DestinationFile")
        .unwrap();
    set_read_only(&source);
    set_read_only(&destination);

    subject.move_file(&source, &destination, true).unwrap();

    assert_eq!(fs::read_to_string(&destination).unwrap(), "SourceFile");
}

#[test]
fn should_be_able_to_delete_directory_with_read_only_file() {
    let temp = Temp::new();
    let source_dir = temp.path();
    let source = format!("{source_dir}/test.txt");
    fs::create_dir_all(&source_dir).unwrap();
    let subject = subject();
    subject.write_all_text(&source, "SourceFile").unwrap();
    set_read_only(&source);

    subject.delete_folder(&source_dir, true).unwrap();

    assert!(!Path::new(&source_dir).exists());
}

#[test]
fn empty_folder_should_return_folder_modified_date() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    let expected = Utc.from_utc_datetime(
        &chrono::DateTime::<Utc>::from(fs::metadata(&folder).unwrap().modified().unwrap())
            .naive_utc(),
    );

    assert_eq!(subject().folder_get_last_write(&folder).unwrap(), expected);
}

#[test]
fn folder_should_return_correct_value_for_last_write() {
    let temp = Temp::new();
    let test_dir = temp.path();
    let test_file = format!("{test_dir}/testfile");
    fs::create_dir_all(&test_dir).unwrap();
    let subject = subject();

    subject
        .folder_set_last_write_time(&test_dir, Utc::now() - chrono::Duration::minutes(5))
        .unwrap();
    subject.write_all_text(&test_file, "Test").unwrap();

    let last_write = subject.folder_get_last_write(&test_dir).unwrap();
    assert!(last_write >= Utc::now() - chrono::Duration::minutes(1));
    assert!(last_write < Utc::now() + chrono::Duration::minutes(1));
}

#[test]
fn should_return_false_for_unlocked_file() {
    let temp = Temp::new();
    let file = temp.path();
    let subject = subject();
    subject
        .write_all_text(&file, "00000000-0000-0000-0000-000000000000")
        .unwrap();

    assert!(!subject.is_file_locked(&file));
}

#[test]
fn should_return_false_for_unlocked_and_readonly_file() {
    let temp = Temp::new();
    let file = temp.path();
    let subject = subject();
    subject
        .write_all_text(&file, "00000000-0000-0000-0000-000000000000")
        .unwrap();
    set_read_only(&file);

    assert!(!subject.is_file_locked(&file));
}

#[test]
fn should_return_true_for_locked_file() {
    let temp = Temp::new();
    let file = temp.path();
    let subject = subject();
    subject
        .write_all_text(&file, "00000000-0000-0000-0000-000000000000")
        .unwrap();

    // .NET's File.OpenWrite takes a shared lock; emulate it.
    let open = fs::File::options().write(true).open(&file).unwrap();
    open.lock_shared().unwrap();

    assert!(subject.is_file_locked(&file));
}

#[test]
fn should_be_set_last_file_write() {
    let temp = Temp::new();
    let file = temp.path();
    let subject = subject();
    subject.write_all_text(&file, "x").unwrap();
    let last_write = Utc.with_ymd_and_hms(2012, 1, 2, 0, 0, 0).unwrap();

    subject.file_set_last_write_time(&file, last_write).unwrap();

    assert_eq!(subject.file_get_last_write(&file).unwrap(), last_write);
}

#[test]
fn get_parent_folder_should_remove_trailing_slash_before_getting_parent_folder() {
    let path = os_agnostic(r"C:\Test\TV\");
    let parent = os_agnostic(r"C:\Test");
    assert_eq!(subject().get_parent_folder(&path), Some(parent));
}

#[test]
fn remove_empty_subfolders_should_remove_nested_empty_folder() {
    let temp = Temp::new();
    let main_dir = temp.path();
    let sub_dir1 = format!("{main_dir}/depth1");
    let sub_dir2 = format!("{sub_dir1}/depth2");
    fs::create_dir_all(&sub_dir2).unwrap();

    subject().remove_empty_subfolders(&main_dir).unwrap();

    assert!(Path::new(&main_dir).exists());
    assert!(!Path::new(&sub_dir1).exists());
}

#[test]
fn remove_empty_subfolders_should_not_remove_nested_nonempty_folder() {
    let temp = Temp::new();
    let main_dir = temp.path();
    let sub_dir1 = format!("{main_dir}/depth1");
    let sub_dir2 = format!("{sub_dir1}/depth2");
    let file = format!("{sub_dir1}/file1.txt");
    fs::create_dir_all(&sub_dir2).unwrap();
    fs::write(&file, "I should not be deleted").unwrap();

    subject().remove_empty_subfolders(&main_dir).unwrap();

    assert!(Path::new(&main_dir).exists());
    assert!(Path::new(&sub_dir1).exists());
    assert!(!Path::new(&sub_dir2).exists());
    assert!(Path::new(&file).exists());
}

#[test]
fn should_be_able_to_rename_open_hardlinks_with_fileshare_delete() {
    let temp = Temp::new();
    let source_dir = temp.path();
    let source = format!("{source_dir}/test.txt");
    let destination = format!("{source_dir}/destination.txt");
    let rename = format!("{source_dir}/rename.txt");
    fs::create_dir_all(&source_dir).unwrap();
    fs::write(&source, "SourceFile").unwrap();
    let subject = subject();

    assert!(subject.try_create_hard_link(&source, &destination));

    {
        let _open = fs::File::open(&source).unwrap();
        subject.move_file(&destination, &rename, false).unwrap();
    }

    assert!(Path::new(&rename).exists());
    assert!(!Path::new(&destination).exists());

    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(&source)
        .unwrap()
        .write_all(b"Test")
        .unwrap();
    assert_eq!(fs::read_to_string(&rename).unwrap(), "SourceFileTest");
}

// ---- Mono DiskProviderFixture -------------------------------------------

#[test]
fn should_move_symlink() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    let file = format!("{folder}/target.txt");
    let source = format!("{folder}/symlink_source.txt");
    let destination = format!("{folder}/symlink_destination.txt");
    fs::write(&file, "Some content").unwrap();
    symlink(&file, &source).unwrap();

    subject().move_file(&source, &destination, false).unwrap();

    assert!(Path::new(&file).exists());
    assert!(fs::symlink_metadata(&source).is_err());
    assert!(Path::new(&destination).exists());
    assert!(fs::symlink_metadata(&destination)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_to_string(&destination).unwrap(), "Some content");
}

#[test]
fn should_copy_symlink() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    let file = format!("{folder}/target.txt");
    let source = format!("{folder}/symlink_source.txt");
    let destination = format!("{folder}/symlink_destination.txt");
    fs::write(&file, "Some content").unwrap();
    symlink(&file, &source).unwrap();

    subject().copy_file(&source, &destination, false).unwrap();

    assert!(Path::new(&file).exists());
    assert!(fs::symlink_metadata(&source)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(fs::symlink_metadata(&destination)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_to_string(&source).unwrap(), "Some content");
    assert_eq!(fs::read_to_string(&destination).unwrap(), "Some content");
}

#[test]
fn should_move_relative_symlink_to_other_folder_as_absolute() {
    let temp = Temp::new();
    let folder = temp.path();
    let other = temp.path();
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(format!("{folder}/target.txt"), "Some content").unwrap();
    let source = format!("{folder}/link.txt");
    symlink("target.txt", &source).unwrap();
    let destination = format!("{other}/link.txt");

    subject().move_file(&source, &destination, false).unwrap();

    assert_eq!(fs::read_to_string(&destination).unwrap(), "Some content");
    assert_eq!(
        fs::read_link(&destination).unwrap().to_string_lossy(),
        format!("{folder}/target.txt")
    );
}

fn special_mount_subject(root: &str) -> LocalDiskProvider {
    let root = root.to_string();
    LocalDiskProvider::new()
        .without_symlink_resolution()
        .with_mount_source(move || {
            vec![Mount {
                name: root.clone(),
                root_directory: root.clone(),
                drive_format: "myfs".to_string(),
                drive_type: DriveType::Fixed,
                mount_options: MountOptions::default(),
                volume_label: None,
            }]
        })
}

#[test]
fn should_ignore_special_mounts() {
    for root in ["/snap/blaat", "/var/lib/docker/zfs-storage-mount"] {
        let mounts = special_mount_subject(root).get_mounts();
        assert!(!mounts.iter().any(|m| m.root_directory == root), "{root}");
    }
}

#[test]
fn should_return_special_mount_when_queried() {
    for root in ["/snap/blaat", "/var/lib/docker/zfs-storage-mount"] {
        let mount = special_mount_subject(root)
            .get_mount(&format!("{root}/dir/somefile.mkv"))
            .unwrap();
        assert_eq!(mount.root_directory, root);
    }
}

#[test]
fn should_copy_folder_permissions() {
    let temp = Temp::new();
    let (src, dst) = (temp.path(), temp.path());
    fs::create_dir_all(&src).unwrap();
    let subject = subject();

    // Toggle one of the permission flags.
    let orig = fs::metadata(&src).unwrap().permissions().mode();
    chmod(&src, (orig ^ 0o020) & 0o7777);
    let src_mode = fs::metadata(&src).unwrap().permissions().mode();
    assert_ne!(src_mode, orig);

    subject.create_folder(&dst).unwrap();
    assert_eq!(fs::metadata(&dst).unwrap().permissions().mode(), orig);

    subject.copy_permissions(&src, &dst);

    assert_eq!(fs::metadata(&dst).unwrap().permissions().mode(), src_mode);
}

#[test]
fn should_set_file_permissions() {
    let temp = Temp::new();
    let file = temp.path();
    fs::write(&file, "File1").unwrap();
    chmod(&file, 0o644);
    set_write_permissions(&file, false, false);
    assert_eq!(mode_of(&file), "0444");
    let subject = subject();

    subject.set_permissions(&file, "755", None).unwrap();
    assert_eq!(mode_of(&file), "0644");

    subject.set_permissions(&file, "0755", None).unwrap();
    assert_eq!(mode_of(&file), "0644");

    subject.set_permissions(&file, "1775", None).unwrap();
    assert_eq!(mode_of(&file), "1664");

    chmod(&file, 0o644);
}

#[test]
fn should_set_folder_permissions() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    chmod(&folder, 0o755);
    set_write_permissions(&folder, false, false);
    assert_eq!(mode_of(&folder), "0555");
    let subject = subject();

    for (mask, expected) in [
        ("755", "0755"),
        ("775", "0775"),
        ("750", "0750"),
        ("051", "0051"),
    ] {
        subject.set_permissions(&folder, mask, None).unwrap();
        assert_eq!(mode_of(&folder), expected, "{mask}");
    }

    chmod(&folder, 0o755);
}

#[test]
fn should_preserve_setgid_on_set_folder_permissions() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    chmod(&folder, 0o755);
    set_write_permissions(&folder, false, true);
    assert_eq!(mode_of(&folder), "2555");
    let subject = subject();

    for (mask, expected) in [
        ("755", "2755"),
        ("775", "2775"),
        ("750", "2750"),
        ("051", "2051"),
    ] {
        subject.set_permissions(&folder, mask, None).unwrap();
        assert_eq!(mode_of(&folder), expected, "{mask}");
    }

    chmod(&folder, 0o755);
}

#[test]
fn should_clear_setgid_on_set_folder_permissions() {
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    chmod(&folder, 0o755);
    set_write_permissions(&folder, false, true);
    assert_eq!(mode_of(&folder), "2555");
    let subject = subject();

    for (mask, expected) in [
        ("0755", "0755"),
        ("0775", "0775"),
        ("0750", "0750"),
        ("0051", "0051"),
    ] {
        subject.set_permissions(&folder, mask, None).unwrap();
        assert_eq!(mode_of(&folder), expected, "{mask}");
    }

    chmod(&folder, 0o755);
}

#[test]
fn should_set_group_by_numeric_id() {
    use std::os::unix::fs::MetadataExt;
    let temp = Temp::new();
    let folder = temp.path();
    fs::create_dir_all(&folder).unwrap();
    let gid = fs::metadata(&folder).unwrap().gid();

    subject()
        .set_permissions(&folder, "755", Some(&gid.to_string()))
        .unwrap();

    assert_eq!(fs::metadata(&folder).unwrap().gid(), gid);
}

#[test]
fn is_valid_folder_permission_mask_should_return_correct() {
    // No special bits should be set
    for mask in ["1755", "2755", "4755", "7755"] {
        assert!(!is_valid_folder_permission_mask(mask), "{mask}");
    }
    // Folder should be readable and writeable by owner
    for mask in [
        "000", "100", "200", "300", "400", "500", "600", "0000", "0100", "0200", "0300", "0400",
        "0500", "0600",
    ] {
        assert!(!is_valid_folder_permission_mask(mask), "{mask}");
    }
    assert!(is_valid_folder_permission_mask("700"));
    assert!(is_valid_folder_permission_mask("0700"));
    assert!(!subject().is_valid_folder_permission_mask("abc"));
}

#[test]
fn compute_permissions_rules() {
    assert_eq!(compute_permissions("755", true, 0o100444).unwrap(), 0o644);
    assert_eq!(compute_permissions("775", false, 0o42555).unwrap(), 0o2775);
    assert_eq!(compute_permissions("0775", false, 0o42555).unwrap(), 0o775);
    assert!(compute_permissions("", false, 0).is_err());
    assert!(compute_permissions("89", false, 0).is_err());
}

#[test]
fn group_lookup_and_umask() {
    let groups = "root:x:0:\nusers:x:100:alice,bob\nmedia:x:1001:\n";
    assert_eq!(lookup_group_in(groups, "media"), Some(1001));
    assert_eq!(lookup_group_in(groups, "users"), Some(100));
    assert_eq!(lookup_group_in(groups, "missing"), None);

    assert_eq!(parse_umask("022"), Some(0o022));
    assert_eq!(parse_umask("0002"), Some(0o002));
    assert_eq!(parse_umask("999"), None);
    assert_eq!(parse_umask(""), None);
}

// ---- FreeSpace ----------------------------------------------------------

fn free_space_subject() -> LocalDiskProvider {
    LocalDiskProvider::new().without_symlink_resolution()
}

#[test]
fn should_get_free_space_for_folder() {
    let path = os_agnostic(r"C:\");
    assert_ne!(free_space_subject().get_available_space(&path), Some(0));
    assert!(free_space_subject().get_available_space("/").is_some());
}

#[test]
fn should_get_free_space_for_folder_that_doesnt_exist() {
    let path = format!("{}/invalidFolder", os_agnostic(r"C:\"));
    assert_ne!(free_space_subject().get_available_space(&path), Some(0));
}

#[test]
fn should_return_free_disk_space() {
    let temp = Temp::new();
    let result = free_space_subject().get_available_space(&temp.root());
    assert!(result.unwrap() > 0);
}

#[test]
fn should_be_able_to_get_space_on_folder_that_doesnt_exist() {
    let result = free_space_subject().get_available_space(&os_agnostic(r"C:\I_DO_NOT_EXIST"));
    assert!(result.unwrap() > 0);
}

#[test]
fn should_get_total_size() {
    assert!(free_space_subject().get_total_size("/").unwrap() > 0);
}

// ---- FindDriveTypeFixture ----------------------------------------------

#[test]
fn should_return_drive_type_for_drive_format() {
    let cases = [
        ("virtiofs", DriveType::Fixed),
        ("zfs", DriveType::Fixed),
        ("afpfs", DriveType::Network),
        ("unknownfs", DriveType::Unknown),
        ("", DriveType::Unknown),
    ];
    for (format, expected) in cases {
        assert_eq!(find_drive_type(format), expected, "{format}");
    }
}

// ---- /proc/mounts --------------------------------------------------------

#[test]
fn should_parse_proc_mounts() {
    let filesystems = parse_proc_filesystems(
        "nodev\tsysfs\nnodev\tproc\n\text4\n\txfs\nnodev\tnfs4\nnodev\tfuse\n",
    );
    assert_eq!(filesystems.get("ext4"), Some(&true));
    assert_eq!(filesystems.get("proc"), Some(&false));

    let contents = "\
/dev/sda1 / ext4 rw,relatime,errors=remount-ro 0 0
proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
//nas/media /mnt/my\\040media cifs rw,vers=3.0,username=x 0 0
nas:/export /mnt/nfs nfs4 ro,relatime 0 0
mergerfs /mnt/pool fuse.mergerfs rw 0 0
net:[4026532] net:[4026532] nsfs rw 0 0
malformed line
";
    let mounts = parse_proc_mounts(contents, &filesystems);
    let roots: Vec<&str> = mounts.iter().map(|m| m.root_directory.as_str()).collect();
    assert_eq!(
        roots,
        vec!["/", "/proc", "/mnt/my media", "/mnt/nfs", "/mnt/pool"]
    );

    assert_eq!(mounts[0].drive_type, DriveType::Fixed);
    assert_eq!(mounts[1].drive_type, DriveType::Unknown);
    assert_eq!(mounts[2].drive_type, DriveType::Network);
    assert_eq!(mounts[2].drive_format, "cifs");
    assert_eq!(mounts[3].drive_type, DriveType::Network);
    assert!(mounts[3].mount_options.is_read_only());
    assert!(!mounts[0].mount_options.is_read_only());
    assert_eq!(mounts[4].drive_type, DriveType::Fixed);
}

#[test]
fn proc_filesystems_falls_back_to_fixed_types() {
    let filesystems = parse_proc_filesystems("");
    assert_eq!(filesystems.get("ext4"), Some(&true));
    assert_eq!(filesystems.get("btrfs"), Some(&true));
}

#[test]
fn get_mount_picks_most_specific_root() {
    let subject = LocalDiskProvider::new()
        .without_symlink_resolution()
        .with_mount_source(|| {
            ["/", "/mnt", "/mnt/media"]
                .iter()
                .map(|r| Mount {
                    root_directory: r.to_string(),
                    ..Mount::default()
                })
                .collect()
        });

    assert_eq!(
        subject
            .get_mount("/mnt/media/tv/x.mkv")
            .unwrap()
            .root_directory,
        "/mnt/media"
    );
    assert_eq!(
        subject.get_mount("/mnt/mediaother").unwrap().root_directory,
        "/mnt"
    );
    assert_eq!(
        subject.get_mount("/mnt/media").unwrap().root_directory,
        "/mnt/media"
    );
    assert_eq!(subject.get_mount("/home").unwrap().root_directory, "/");
}

// ---- SymbolicLinkResolverFixture ----------------------------------------

#[test]
fn should_follow_nested_symlinks() {
    let temp = Temp::new();
    let root_dir = temp.path();
    let temp_dir1 = format!("{root_dir}/dir1");
    let temp_dir2 = format!("{root_dir}/dir2");
    let sub_dir1 = format!("{temp_dir1}/subdir1");
    let file1 = format!("{temp_dir2}/file1");
    let file2 = format!("{temp_dir2}/file2");
    fs::create_dir_all(&temp_dir1).unwrap();
    fs::create_dir_all(&temp_dir2).unwrap();
    fs::write(&file2, "test").unwrap();
    symlink("../dir2", &sub_dir1).unwrap();
    symlink("file2", &file1).unwrap();

    let real_path = get_complete_real_path(&format!("{sub_dir1}/file1"));

    assert_eq!(real_path, file2);
}

#[test]
fn should_not_fail_on_infinite_loop() {
    let temp = Temp::new();
    let root_dir = temp.path();
    let temp_dir1 = format!("{root_dir}/dir1");
    let sub_dir1 = format!("{temp_dir1}/subdir1");
    let file1 = format!("{temp_dir1}/file1");
    fs::create_dir_all(&temp_dir1).unwrap();
    symlink("../../dir1/subdir1/baddir", &sub_dir1).unwrap();

    assert_eq!(get_complete_real_path(&file1), file1);
}

// ---- misc ------------------------------------------------------------

#[test]
fn get_files_recursive_and_flat() {
    let temp = Temp::new();
    let root = temp.path();
    fs::create_dir_all(format!("{root}/a/b")).unwrap();
    fs::write(format!("{root}/top.mkv"), "x").unwrap();
    fs::write(format!("{root}/a/mid.mkv"), "xx").unwrap();
    fs::write(format!("{root}/a/b/deep.mkv"), "xxx").unwrap();
    let subject = subject();

    let mut flat = subject.get_files(&root, false).unwrap();
    flat.sort();
    assert_eq!(flat, vec![format!("{root}/top.mkv")]);

    let mut all = subject.get_files(&root, true).unwrap();
    all.sort();
    assert_eq!(
        all,
        vec![
            format!("{root}/a/b/deep.mkv"),
            format!("{root}/a/mid.mkv"),
            format!("{root}/top.mkv")
        ]
    );

    assert_eq!(subject.get_folder_size(&root).unwrap(), 6);
    assert_eq!(
        subject.get_directories(&root).unwrap(),
        vec![format!("{root}/a")]
    );
    assert!(!subject.folder_empty(&root).unwrap());
    assert!(subject.get_files(&format!("{root}/missing"), true).is_err());
}

#[test]
fn get_files_survives_symlink_loops() {
    let temp = Temp::new();
    let root = temp.path();
    fs::create_dir_all(format!("{root}/a")).unwrap();
    fs::write(format!("{root}/a/file.mkv"), "x").unwrap();
    symlink(&root, format!("{root}/a/loop")).unwrap();

    let files = subject().get_files(&root, true).unwrap();

    assert!(files.contains(&format!("{root}/a/file.mkv")));
}

#[test]
fn delete_folder_on_symlink_removes_only_the_link() {
    let temp = Temp::new();
    let target = temp.path();
    let link = temp.path();
    fs::create_dir_all(&target).unwrap();
    fs::write(format!("{target}/keep.txt"), "x").unwrap();
    symlink(&target, &link).unwrap();

    subject().delete_folder(&link, true).unwrap();

    assert!(fs::symlink_metadata(&link).is_err());
    assert!(Path::new(&format!("{target}/keep.txt")).exists());
}

#[test]
fn delete_file_ignores_missing_file() {
    let temp = Temp::new();
    subject().delete_file(&temp.path()).unwrap();
}

#[test]
fn mutating_operations_reject_relative_paths() {
    assert!(matches!(
        subject().create_folder("relative/path"),
        Err(DiskError::InvalidPath(_))
    ));
}

#[test]
fn copy_file_preserves_modification_time() {
    let temp = Temp::new();
    let (source, destination) = (temp.path(), temp.path());
    fs::write(&source, "abc").unwrap();
    let subject = subject();
    let time = Utc.with_ymd_and_hms(2015, 6, 1, 12, 0, 0).unwrap();
    subject.file_set_last_write_time(&source, time).unwrap();

    subject.copy_file(&source, &destination, false).unwrap();

    assert_eq!(subject.file_get_last_write(&destination).unwrap(), time);
    assert!(subject.copy_file(&source, &destination, false).is_err());
    subject.copy_file(&source, &destination, true).unwrap();
}

#[test]
fn ref_link_either_clones_or_reports_unsupported() {
    let temp = Temp::new();
    let (source, destination) = (temp.path(), temp.path());
    fs::write(&source, "reflink me").unwrap();

    if subject().try_create_ref_link(&source, &destination) {
        assert_eq!(fs::read_to_string(&destination).unwrap(), "reflink me");
    } else {
        assert!(!Path::new(&destination).exists());
    }
}

#[test]
fn special_folders() {
    assert!(is_special_folder(Some("@eaDir")));
    assert!(is_special_folder(Some(".@__thumb")));
    assert!(is_special_folder(Some("$RECYCLE.BIN")));
    assert!(is_special_folder(Some("#recycle")));
    assert!(!is_special_folder(Some("Season 1")));
    assert!(!is_special_folder(None));
}
