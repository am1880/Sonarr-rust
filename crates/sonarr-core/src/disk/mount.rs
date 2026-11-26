//! Mount points: upstream `IMount`, `MountOptions`, `DriveType`, and the
//! Linux `/proc/mounts` reader (`NzbDrone.Mono/Disk/ProcMountProvider.cs`,
//! `ProcMount.cs`, `FindDriveType.cs`).

use std::collections::HashMap;

use super::path_ext::{is_parent_path, path_equals};

/// .NET `System.IO.DriveType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DriveType {
    #[default]
    Unknown,
    NoRootDirectory,
    Removable,
    Fixed,
    Network,
    CdRom,
    Ram,
}

/// Upstream `MountOptions`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MountOptions {
    options: HashMap<String, String>,
}

impl MountOptions {
    pub fn new(options: HashMap<String, String>) -> Self {
        Self { options }
    }

    /// Parses a comma-separated `/proc/mounts` options field.
    pub fn parse(options: &str) -> Self {
        let options = options
            .split(',')
            .map(|option| match option.split_once('=') {
                Some((key, value)) => (key.to_string(), value.to_string()),
                None => (option.to_string(), String::new()),
            })
            .collect();
        Self { options }
    }

    /// `ro` was given.
    pub fn is_read_only(&self) -> bool {
        self.options.contains_key("ro")
    }

    /// The value of an option (`""` for a flag).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.options.get(key).map(String::as_str)
    }
}

/// A mounted filesystem (upstream `IMount` / `ProcMount`). Space figures
/// are not part of the value; query them with
/// [`super::LocalDiskProvider::get_available_space`] /
/// [`super::LocalDiskProvider::get_total_size`] or [`statvfs_space`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mount {
    /// Device / source (first `/proc/mounts` field).
    pub name: String,
    /// Mount point.
    pub root_directory: String,
    /// Filesystem type (`ext4`, `cifs`, ...).
    pub drive_format: String,
    pub drive_type: DriveType,
    pub mount_options: MountOptions,
    pub volume_label: Option<String>,
}

impl Mount {
    /// Upstream `VolumeName`.
    pub fn volume_name(&self) -> String {
        match self.volume_label.as_deref() {
            Some(label)
                if !label.trim().is_empty()
                    && !label.starts_with("UUID=")
                    && label != self.name =>
            {
                format!("{} ({})", self.name, label)
            }
            _ => self.name.clone(),
        }
    }
}

/// Filesystem space figures in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpaceInfo {
    /// Free space available to unprivileged users (`f_bavail`).
    pub available_free_space: u64,
    /// Total free space (`f_bfree`).
    pub total_free_space: u64,
    /// Total size.
    pub total_size: u64,
}

/// `statvfs` space figures for the filesystem holding `path`.
#[cfg(unix)]
pub fn statvfs_space(path: &str) -> std::io::Result<SpaceInfo> {
    let stat = rustix::fs::statvfs(path)?;
    let block = stat.f_frsize.max(1);
    Ok(SpaceInfo {
        available_free_space: stat.f_bavail.saturating_mul(block),
        total_free_space: stat.f_bfree.saturating_mul(block),
        total_size: stat.f_blocks.saturating_mul(block),
    })
}

/// `statvfs` is unavailable on this platform.
#[cfg(not(unix))]
pub fn statvfs_space(_path: &str) -> std::io::Result<SpaceInfo> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "statvfs is not supported on this platform",
    ))
}

const FIXED_TYPES: &[&str] = &[
    "ext3", "ext2", "ext4", "vfat", "fuseblk", "xfs", "jfs", "msdos", "ntfs", "minix", "hfs",
    "hfsplus", "qnx4", "ufs", "btrfs",
];

const NETWORK_DRIVE_TYPES: &[&str] = &["cifs", "nfs", "nfs4", "nfsd", "sshfs"];

/// Upstream `FindDriveType.Find`: the drive type of well-known filesystem
/// types that the generic rules would misclassify.
pub fn find_drive_type(drive_format: &str) -> DriveType {
    match drive_format {
        "afpfs" | "fuse.glusterfs" => DriveType::Network,
        "apfs" | "fuse.mergerfs" | "fuse.shfs" | "nullfs" | "virtiofs" | "zfs" => DriveType::Fixed,
        _ => DriveType::Unknown,
    }
}

/// Parses `/proc/filesystems` into `type -> has a block device` (i.e. not
/// `nodev`). Falls back to upstream's built-in list of fixed types when
/// the content yields nothing.
pub fn parse_proc_filesystems(contents: &str) -> HashMap<String, bool> {
    let mut result: HashMap<String, bool> = contents
        .lines()
        .filter_map(|line| {
            let (flag, name) = line.split_once('\t')?;
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_string(), flag != "nodev"))
        })
        .collect();

    if result.is_empty() {
        result = FIXED_TYPES.iter().map(|t| (t.to_string(), true)).collect();
    }

    result
}

/// Expands `/proc/mounts` octal escapes (`\040` for a space, ...).
fn expand_escapes(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4].iter().all(u8::is_ascii_digit)
        {
            let value = bytes[i + 1..i + 4]
                .iter()
                .fold(0u32, |acc, d| (acc << 3) | u32::from(d - b'0'));
            out.push((value & 0xff) as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses one `/proc/mounts` line (upstream `ProcMountProvider.ParseLine`).
pub fn parse_proc_mount_line(line: &str, filesystems: &HashMap<String, bool>) -> Option<Mount> {
    let split: Vec<String> = line.split(' ').map(expand_escapes).collect();

    if split.len() != 6 {
        tracing::debug!("Unable to parse /proc/mounts line: {line}");
        return None;
    }

    let name = &split[0];
    let mount = &split[1];
    let fs_type = &split[2];

    // Namespaces like 'net:[1234]' and anything else not mounted at a path.
    if !mount.starts_with('/') {
        return None;
    }

    let mut drive_type = find_drive_type(fs_type);

    if name.starts_with("/dev/") || filesystems.get(fs_type.as_str()).copied().unwrap_or(false) {
        // Not always fixed, but lets assume it.
        drive_type = DriveType::Fixed;
    }

    if NETWORK_DRIVE_TYPES.contains(&fs_type.as_str()) {
        drive_type = DriveType::Network;
    }

    Some(Mount {
        name: name.clone(),
        root_directory: mount.clone(),
        drive_format: fs_type.clone(),
        drive_type,
        mount_options: MountOptions::parse(&split[3]),
        volume_label: None,
    })
}

/// Parses the whole of `/proc/mounts`.
pub fn parse_proc_mounts(contents: &str, filesystems: &HashMap<String, bool>) -> Vec<Mount> {
    contents
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| parse_proc_mount_line(line, filesystems))
        .collect()
}

/// Upstream `DiskProvider.IsSpecialMount` (Linux): mounts that are never
/// useful as media / download locations.
pub fn is_special_mount(mount: &Mount) -> bool {
    let root = &mount.root_directory;
    // Could be /var/lib/docker when docker uses zfs. Very unlikely that a
    // useful mount is located in /var/lib.
    root.starts_with("/var/lib/") || root.starts_with("/snap/")
}

/// Upstream `DiskProviderBase.GetMount`: the most specific mount containing
/// `path` (already symlink-resolved).
pub fn find_mount<'a>(mounts: &'a [Mount], path: &str) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| path_equals(&m.root_directory, path) || is_parent_path(&m.root_directory, path))
        .fold(None, |best: Option<&Mount>, m| match best {
            // Keep the first of equally long roots, like LINQ `MaxBy`.
            Some(b) if b.root_directory.len() >= m.root_directory.len() => Some(b),
            _ => Some(m),
        })
}

/// Removes mounts with a duplicate root directory, keeping the first.
pub fn distinct_by_root(mounts: Vec<Mount>) -> Vec<Mount> {
    let mut seen = std::collections::HashSet::new();
    mounts
        .into_iter()
        .filter(|m| seen.insert(m.root_directory.clone()))
        .collect()
}
