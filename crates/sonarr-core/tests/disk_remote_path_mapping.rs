//! Port of upstream `NzbDrone.Core.Test/RemotePathMappingsTests/RemotePathMappingServiceFixture.cs`
//! (the pure mapping / validation parts; add / remove go through the
//! database layer).

mod disk_support;

use disk_support::os_agnostic;
use sonarr_core::disk::remote_path_mapping::{
    normalize_mapping, remap_local_to_remote, remap_remote_to_local, validate_mapping,
};
use sonarr_core::disk::{OsPath, RemotePathMapping, RemotePathMappingError};

fn given_mapping() -> Vec<RemotePathMapping> {
    vec![RemotePathMapping {
        id: 1.into(),
        host: "my-server.localdomain".to_string(),
        remote_path: "/mnt/storage/".to_string(),
        local_path: os_agnostic(r"D:\mountedstorage\"),
    }]
}

fn mapping(host: &str, remote: &str, local: &str) -> RemotePathMapping {
    RemotePathMapping {
        host: host.to_string(),
        remote_path: remote.to_string(),
        local_path: local.to_string(),
        ..RemotePathMapping::default()
    }
}

#[test]
fn should_be_able_to_add_new_mapping() {
    let existing = given_mapping();
    for (host, remote, local) in [
        (
            "my-first-server.localdomain",
            "/mnt/storage",
            r"D:\storage1",
        ),
        ("my-server.localdomain", "/mnt/storage2", r"D:\storage2"),
    ] {
        let m = normalize_mapping(&mapping(host, remote, &os_agnostic(local)));
        assert_eq!(
            validate_mapping(&existing, &m, |_| true),
            Ok(()),
            "{host} {remote}"
        );
    }
}

#[test]
fn adding_duplicated_mapping_should_throw() {
    let existing = given_mapping();
    for (host, remote, local) in [
        (
            "my-server.localdomain",
            "/mnt/storage",
            r"D:\mountedstorage",
        ),
        (
            "my-server.localdomain",
            "/mnt/storage",
            r"D:\mountedstorage2",
        ),
    ] {
        let m = normalize_mapping(&mapping(host, remote, &os_agnostic(local)));
        assert_eq!(
            validate_mapping(&existing, &m, |_| true),
            Err(RemotePathMappingError::AlreadyConfigured)
        );
    }
}

#[test]
fn should_reject_invalid_mappings() {
    let local = os_agnostic(r"D:\storage");
    assert_eq!(
        validate_mapping(&[], &mapping(" ", "/mnt", &local), |_| true),
        Err(RemotePathMappingError::InvalidHost)
    );
    assert_eq!(
        validate_mapping(&[], &mapping("h", " /mnt", &local), |_| true),
        Err(RemotePathMappingError::RemotePathStartsWithSpace)
    );
    assert_eq!(
        validate_mapping(&[], &mapping("h", "", &local), |_| true),
        Err(RemotePathMappingError::EmptyRemotePath)
    );
    assert_eq!(
        validate_mapping(&[], &mapping("h", "/mnt", "relative"), |_| true),
        Err(RemotePathMappingError::InvalidLocalPath)
    );
    assert_eq!(
        validate_mapping(&[], &mapping("h", "/mnt", &local), |_| false),
        Err(RemotePathMappingError::LocalPathNotFound)
    );
}

#[test]
fn should_remap_remote_to_local() {
    let mappings = given_mapping();
    for (host, remote, expected) in [
        (
            "my-server.localdomain",
            "/mnt/storage/downloads/tv",
            r"D:\mountedstorage\downloads\tv",
        ),
        (
            "My-Server.localdomain",
            "/mnt/storage/downloads/tv",
            r"D:\mountedstorage\downloads\tv",
        ),
        (
            "my-2server.localdomain",
            "/mnt/storage/downloads/tv",
            "/mnt/storage/downloads/tv",
        ),
        (
            "my-server.localdomain",
            "/mnt/storageabc/downloads/tv",
            "/mnt/storageabc/downloads/tv",
        ),
    ] {
        let result = remap_remote_to_local(&mappings, host, &OsPath::new(remote)).unwrap();
        assert_eq!(result, os_agnostic(expected).as_str(), "{host} {remote}");
    }
}

#[test]
fn should_remap_local_to_remote() {
    let mappings = given_mapping();
    for (host, expected, local) in [
        (
            "my-server.localdomain",
            "/mnt/storage/downloads/tv",
            r"D:\mountedstorage\downloads\tv",
        ),
        (
            "My-Server.localdomain",
            "/mnt/storage/downloads/tv",
            r"D:\mountedstorage\downloads\tv",
        ),
        (
            "my-server.localdomain",
            "/mnt/storage/",
            r"D:\mountedstorage",
        ),
        (
            "my-2server.localdomain",
            "/mnt/storage/downloads/tv",
            "/mnt/storage/downloads/tv",
        ),
        (
            "my-server.localdomain",
            "/mnt/storageabc/downloads/tv",
            "/mnt/storageabc/downloads/tv",
        ),
    ] {
        let result =
            remap_local_to_remote(&mappings, host, &OsPath::new(&os_agnostic(local))).unwrap();
        assert_eq!(result, expected, "{host} {local}");
    }
}

#[test]
fn should_remap_windows_client_paths_to_linux() {
    let mappings = vec![RemotePathMapping {
        host: "nas".to_string(),
        remote_path: r"D:\Downloads\".to_string(),
        local_path: "/downloads/".to_string(),
        ..RemotePathMapping::default()
    }];

    let local = remap_remote_to_local(
        &mappings,
        "nas",
        &OsPath::new(r"d:\downloads\TV\Show.S01E01"),
    )
    .unwrap();
    assert_eq!(local.full_path(), "/downloads/TV/Show.S01E01");

    let remote =
        remap_local_to_remote(&mappings, "nas", &OsPath::new("/downloads/TV/Show.S01E01")).unwrap();
    assert_eq!(remote.full_path(), r"D:\Downloads\TV\Show.S01E01");
}

#[test]
fn should_fix_wrong_slashes_on_add() {
    for (remote, cleaned) in [
        (
            r"\\server\share\with/mixed/slashes",
            r"\\server\share\with\mixed\slashes\",
        ),
        (r"D:/with/forward/slashes", r"D:\with\forward\slashes\"),
        (r"D:/with/mixed\slashes", r"D:\with\mixed\slashes\"),
    ] {
        let m = mapping(
            "my-server.localdomain",
            remote,
            &os_agnostic(r"D:\mountedstorage\downloads\tv"),
        );
        let result = normalize_mapping(&m);
        assert_eq!(result.remote_path, cleaned);
        assert_eq!(
            validate_mapping(&given_mapping(), &result, |_| true),
            Ok(())
        );
    }
}

#[test]
fn empty_mappings_or_paths_are_unchanged() {
    let path = OsPath::new("/mnt/storage/x");
    assert_eq!(remap_remote_to_local(&[], "h", &path).unwrap(), path);
    let empty = OsPath::null();
    assert!(
        remap_remote_to_local(&given_mapping(), "my-server.localdomain", &empty)
            .unwrap()
            .is_empty()
    );
}
