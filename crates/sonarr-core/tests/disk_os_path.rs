//! Port of upstream `NzbDrone.Common.Test/OsPathFixture.cs`.

use sonarr_core::disk::{OsPath, OsPathKind};

#[test]
fn should_auto_detect_kind() {
    let cases = [
        (r"C:\rooted\windows\path\", OsPathKind::Windows),
        (r"C:\rooted\windows\path", OsPathKind::Windows),
        (r"C:\", OsPathKind::Windows),
        (r"C:", OsPathKind::Windows),
        (r"\\rooted\unc\path\", OsPathKind::Windows),
        (r"\\rooted\unc\path", OsPathKind::Windows),
        (r"\relative\windows\path\", OsPathKind::Windows),
        (r"\relative\windows\path", OsPathKind::Windows),
        (r"relative\windows\path\", OsPathKind::Windows),
        (r"relative\windows\path", OsPathKind::Windows),
        (r"relative\", OsPathKind::Windows),
        (r"relative", OsPathKind::Unknown),
        ("/rooted/linux/path/", OsPathKind::Unix),
        ("/rooted/linux/path", OsPathKind::Unix),
        ("/", OsPathKind::Unix),
        ("linux/path", OsPathKind::Unix),
        (r"Castle:unrooted+linux+path", OsPathKind::Unknown),
    ];

    for (path, kind) in cases {
        let result = OsPath::new(path);
        assert_eq!(result.kind(), kind, "{path}");
        assert_eq!(
            result.is_windows_path(),
            kind == OsPathKind::Windows,
            "{path}"
        );
        assert_eq!(result.is_unix_path(), kind == OsPathKind::Unix, "{path}");
    }
}

#[test]
fn should_add_directory_slash() {
    let os_path = OsPath::new(r"C:\rooted\windows\path\");
    assert_eq!(os_path.directory().to_string(), r"C:\rooted\windows\");
}

#[test]
fn should_return_parent_directory() {
    let cases: [(&str, Option<&str>); 7] = [
        (r"C:\rooted\windows\path", Some(r"C:\rooted\windows\")),
        (r"C:\rooted\windows\path\", Some(r"C:\rooted\windows\")),
        (r"C:\rooted", Some(r"C:\")),
        (r"C:", None),
        ("/rooted/linux/path", Some("/rooted/linux/")),
        ("/rooted", Some("/")),
        ("/", None),
    ];

    for (path, expected) in cases {
        let os_path = OsPath::new(path);
        assert_eq!(os_path.directory(), OsPath::from_option(expected), "{path}");
    }
}

#[test]
fn should_return_empty_as_parent_of_root_unc() {
    let os_path = OsPath::new(r"\\unc");
    assert!(os_path.directory().is_empty());
}

#[test]
fn should_detect_rooted_ospaths() {
    for path in [
        r"C:\rooted\windows\path",
        r"C:",
        r"\\blaat",
        "/rooted/linux/path",
        "/",
    ] {
        assert!(OsPath::new(path).is_rooted(), "{path}");
    }
}

#[test]
fn should_detect_unrooted_ospaths() {
    for path in [
        r"\rooted\windows\path",
        r"rooted\windows\path",
        r"path",
        "linux/path",
        r"Castle:unrooted+linux+path",
        r"C:unrooted+linux+path",
    ] {
        assert!(!OsPath::new(path).is_rooted(), "{path}");
    }
}

#[test]
fn should_return_filename() {
    let cases: [(&str, Option<&str>); 9] = [
        (r"C:\rooted\windows\path", Some("path")),
        (r"C:", Some("C:")),
        (r"\\blaat", Some("blaat")),
        ("/rooted/linux/path", Some("path")),
        ("/", None),
        (r"\rooted\windows\path\", Some("path")),
        (r"rooted\windows\path", Some("path")),
        (r"path", Some("path")),
        ("linux/path", Some("path")),
    ];

    for (path, expected) in cases {
        assert_eq!(OsPath::new(path).file_name().as_deref(), expected, "{path}");
    }
}

#[test]
fn should_compare_windows_ospathkind_case_insensitive() {
    let left = OsPath::new(r"C:\rooted\Windows\path");
    let right = OsPath::new(r"C:\rooted\windows\path");
    assert_eq!(left, right);
}

#[test]
fn should_compare_unix_ospathkind_case_sensitive() {
    let left = OsPath::new("/rooted/Linux/path");
    let right = OsPath::new("/rooted/linux/path");
    assert_ne!(left, right);
}

#[test]
fn should_not_ignore_trailing_slash_during_compare() {
    let left = OsPath::new("/rooted/linux/path/");
    let right = OsPath::new("/rooted/linux/path");
    assert_ne!(left, right);
}

#[test]
fn should_combine_path() {
    let cases = [
        (r"C:\Test", r"sub", r"C:\Test\sub"),
        (r"C:\Test", r"sub\test", r"C:\Test\sub\test"),
        (r"C:\Test\", r"\sub", r"C:\Test\sub"),
        (r"C:\Test", r"sub\", r"C:\Test\sub\"),
        (r"C:\Test", r"C:\Test2\sub", r"C:\Test2\sub"),
        (r"/Test", r"sub", r"/Test/sub"),
        (r"/Test", r"sub/", r"/Test/sub/"),
        (r"/Test/", r"sub/test/", r"/Test/sub/test/"),
        (r"/Test/", r"/Test2/", r"/Test2/"),
        (r"C:\Test", "", r"C:\Test"),
    ];

    for (left, right, expected) in cases {
        let result = OsPath::new(left).join(&OsPath::new(right)).unwrap();
        assert_eq!(result.full_path(), expected, "{left} + {right}");
    }
}

#[test]
fn should_not_combine_paths_of_different_platforms() {
    assert!(OsPath::new(r"C:\Test").join(&OsPath::new("/sub")).is_err());
}

#[test]
fn should_fix_slashes_windows() {
    let os_path = OsPath::new(r"C:/on/windows/transmission\uses/forward/slashes");
    assert_eq!(os_path.kind(), OsPathKind::Windows);
    assert_eq!(
        os_path.full_path(),
        r"C:\on\windows\transmission\uses\forward\slashes"
    );
}

#[test]
fn should_fix_slashes_unix() {
    let os_path = OsPath::new(r"/just/a/test\to\verify the/slashes\");
    assert_eq!(os_path.kind(), OsPathKind::Unix);
    assert_eq!(os_path.full_path(), "/just/a/test/to/verify the/slashes/");
}

#[test]
fn should_fix_double_slashes_unix() {
    let os_path = OsPath::new("/just/a//test////to/verify the/slashes/");
    assert_eq!(os_path.kind(), OsPathKind::Unix);
    assert_eq!(os_path.full_path(), "/just/a/test/to/verify the/slashes/");
}

#[test]
fn should_combine_mixed_slashes() {
    let left = OsPath::new("C:/on/windows/transmission");
    let right = OsPath::with_kind("uses/forward/slashes", OsPathKind::Unknown);

    let os_path = left.join(&right).unwrap();

    assert_eq!(os_path.kind(), OsPathKind::Windows);
    assert_eq!(
        os_path.full_path(),
        r"C:\on\windows\transmission\uses\forward\slashes"
    );
}

#[test]
fn should_create_relative_path() {
    let cases = [
        (r"C:\Test\Data\", r"C:\Test\Data\Sub\Folder", r"Sub\Folder"),
        (
            r"C:\Test\Data\",
            r"C:\Test\Data2\Sub\Folder",
            r"..\Data2\Sub\Folder",
        ),
        ("/parent/folder", "/parent/folder/Sub/Folder", "Sub/Folder"),
    ];

    for (parent, child, expected) in cases {
        let result = OsPath::new(child)
            .relative_to(&OsPath::new(parent))
            .unwrap();
        assert_eq!(result.kind(), OsPathKind::Unknown);
        assert_eq!(result.full_path(), expected, "{child} - {parent}");
    }
}

#[test]
fn should_parse_null_as_empty() {
    let result = OsPath::from_option(None);
    assert!(result.full_path().is_empty());
    assert!(result.is_empty());
}

#[test]
fn should_evaluate_contains() {
    let cases = [
        (r"C:\Test\", r"C:\Test", true),
        (r"C:\Test\", r"C:\Test\Contains\", true),
        (r"C:\Test\", r"C:\Other\", false),
    ];

    for (parent, child, expected) in cases {
        assert_eq!(
            OsPath::new(parent).contains(&OsPath::new(child)),
            expected,
            "{parent} contains {child}"
        );
    }
}
