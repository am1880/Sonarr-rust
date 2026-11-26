//! Port of upstream `NzbDrone.Common.Test/PathExtensionFixture.cs` (the
//! cases that apply on Linux, plus the Windows-path cases that upstream
//! runs on every OS).

mod disk_support;

use disk_support::os_agnostic;
use sonarr_core::disk::path_ext::*;
use unicode_normalization::UnicodeNormalization;

const PARENT: &str = r"C:\Test";

fn parent() -> String {
    os_agnostic(PARENT)
}

#[test]
fn clean_path_linux() {
    let cases = [
        ("/test/", "/test"),
        ("//test/", "/test"),
        ("//test//", "/test"),
        ("//test// ", "/test"),
        ("//test//other// ", "/test/other"),
        ("//test//other//file.ext ", "/test/other/file.ext"),
        ("//CAPITAL//lower// ", "/CAPITAL/lower"),
    ];
    for (dirty, clean) in cases {
        assert_eq!(clean_file_path(dirty).unwrap(), clean, "{dirty:?}");
    }
}

/// Upstream runs these on Windows only; Windows-style paths are cleaned
/// with Windows rules here on every OS.
#[test]
fn clean_path_windows_style() {
    let cases = [
        (r"c:\test\", r"c:\test"),
        (r"c:\\test\\", r"c:\test"),
        (r"C:\\Test\\", r"C:\Test"),
        (r"C:\\Test\\Test\", r"C:\Test\Test"),
        (r"\\Testserver\Test\", r"\\Testserver\Test"),
        (r"\\Testserver\\Test\", r"\\Testserver\Test"),
        (r"\\Testserver\Test\file.ext", r"\\Testserver\Test\file.ext"),
        (
            r"\\Testserver\Test\file.ext\\",
            r"\\Testserver\Test\file.ext",
        ),
        (
            r"\\Testserver\Test\file.ext   ",
            r"\\Testserver\Test\file.ext",
        ),
    ];
    for (dirty, clean) in cases {
        assert_eq!(clean_file_path(dirty).unwrap(), clean, "{dirty:?}");
    }
}

#[test]
fn paths_should_be_equal() {
    let cases = [
        (r"C:\", r"C:\"),
        (r"C:\\", r"C:\"),
        (r"C:\Test", r"C:\Test\\"),
        (r"C:\\\\\Test", r"C:\Test\\"),
        (r"C:\Test\\\\", r"C:\Test\\"),
        (r"\\Server\pool", r"\\Server\pool"),
        (r"\\Server\pool\", r"\\Server\pool"),
        (r"\\Server\pool", r"\\Server\pool\"),
        (r"\\Server\pool\", r"\\Server\pool\"),
        (
            r"\\smallcheese\DRIVE_G\TV-C\Simspsons",
            r"\\smallcheese\DRIVE_G\TV-C\Simspsons",
        ),
    ];
    for (first, second) in cases {
        assert!(
            path_equals(&os_agnostic(first), &os_agnostic(second)),
            "{first} == {second}"
        );
        // And with Windows semantics, as given.
        assert!(
            path_equals_with(first, second, true),
            "windows: {first} == {second}"
        );
    }
}

#[test]
fn should_be_equal_windows_only() {
    assert!(path_equals_with(r"c:\", r"C:\", true));
}

#[test]
fn paths_should_not_be_equal() {
    for (first, second) in [
        (r"C:\Test", r"C:\Test2\"),
        (r"C:\Test\Test", r"C:\TestTest\"),
    ] {
        assert!(
            !path_equals(&os_agnostic(first), &os_agnostic(second)),
            "{first} != {second}"
        );
    }
}

#[test]
fn should_return_false_when_not_a_child() {
    assert!(!is_parent_path(
        &parent(),
        &os_agnostic(r"C:\Another Folder")
    ));
}

#[test]
fn should_return_true_when_folder_is_parent_of_another_folder() {
    assert!(is_parent_path(&parent(), &os_agnostic(r"C:\Test\TV")));
}

#[test]
fn should_return_true_when_folder_is_parent_of_a_file() {
    assert!(is_parent_path(
        &parent(),
        &os_agnostic(r"C:\Test\30.Rock.S01E01.Pilot.avi")
    ));
}

#[test]
fn path_should_be_parent() {
    let cases = [
        (r"C:\Test\", r"C:\Test\mydir"),
        (r"C:\Test\", r"C:\Test\mydir\"),
        (r"C:\Test", r"C:\Test\30.Rock.S01E01.Pilot.avi"),
        (r"C:\", r"C:\Test\30.Rock.S01E01.Pilot.avi"),
    ];
    for (p, c) in cases {
        assert!(
            is_parent_path(&os_agnostic(p), &os_agnostic(c)),
            "{p} parent of {c}"
        );
    }
}

#[test]
fn path_should_not_be_parent() {
    let cases = [
        (r"C:\Test2\", r"C:\Test"),
        (r"C:\Test\Test\", r"C:\Test\"),
        (r"C:\Test\", r"C:\Test"),
        (r"C:\Test\", r"C:\Test\"),
    ];
    for (p, c) in cases {
        assert!(
            !is_parent_path(&os_agnostic(p), &os_agnostic(c)),
            "{p} not parent of {c}"
        );
    }
}

#[test]
fn windows_path_should_be_parent() {
    assert!(is_parent_path(r"C:\test\", r"C:\Test\mydir"));
    assert!(is_parent_path(r"C:\test", r"C:\Test\mydir\"));
}

#[test]
fn posix_path_should_be_parent() {
    assert!(is_parent_path("/test", "/test/mydir/"));
    assert!(is_parent_path("/test/", "/test/mydir"));
}

#[test]
fn windows_path_should_return_parent() {
    let cases: [(&str, Option<&str>); 5] = [
        (r"C:\Test\mydir", Some(r"C:\Test")),
        (r"C:\Test\", Some(r"C:\")),
        (r"C:\", None),
        (r"\\server\share", None),
        (r"\\server\share\test", Some(r"\\server\share")),
    ];
    for (path, expected) in cases {
        assert_eq!(get_parent_path(path).as_deref(), expected, "{path}");
    }
}

#[test]
fn unix_path_should_return_parent() {
    let cases: [(&str, Option<&str>); 3] = [
        ("/", None),
        ("/test", Some("/")),
        ("/test/tv", Some("/test")),
    ];
    for (path, expected) in cases {
        assert_eq!(get_parent_path(path).as_deref(), expected, "{path}");
    }
}

#[test]
fn path_should_return_parent_name_windows() {
    let cases: [(&str, Option<&str>); 6] = [
        (r"C:\Test\mydir", Some("Test")),
        (r"C:\Test\", Some(r"C:\")),
        (r"C:\Test", Some(r"C:\")),
        (r"C:\", None),
        (r"\\server\share", None),
        (r"\\server\share\test", Some(r"\\server\share")),
    ];
    for (path, expected) in cases {
        assert_eq!(get_parent_name(path).as_deref(), expected, "{path}");
    }
}

#[test]
fn path_should_return_parent_name_mono() {
    let cases: [(&str, Option<&str>); 3] = [
        ("/", None),
        ("/test", Some("/")),
        ("/test/tv", Some("test")),
    ];
    for (path, expected) in cases {
        assert_eq!(get_parent_name(path).as_deref(), expected, "{path}");
    }
}

#[test]
fn path_should_return_directory_name_windows() {
    let cases = [
        (r"C:\Test\mydir", "mydir"),
        (r"C:\Test\", "Test"),
        (r"C:\Test", "Test"),
        (r"C:\", "C:\\"),
        (r"\\server\share", r"\\server\share"),
        (r"\\server\share\test", "test"),
    ];
    for (path, expected) in cases {
        assert_eq!(
            get_directory_name_component(path).as_deref(),
            Some(expected),
            "{path}"
        );
    }
}

#[test]
fn path_should_return_directory_name_mono() {
    for (path, expected) in [("/", "/"), ("/test", "test"), ("/test/tv", "tv")] {
        assert_eq!(
            get_directory_name_component(path).as_deref(),
            Some(expected),
            "{path}"
        );
    }
}

#[test]
fn path_should_return_parent_for_oversized_path() {
    let path = os_agnostic(
        r"C:\media\2e168617-f2ae-43fb-b88c-3663af1c8eea\downloads\sabnzbd\nzbdrone\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories",
    );
    let parent_path = os_agnostic(
        r"C:\media\2e168617-f2ae-43fb-b88c-3663af1c8eea\downloads\sabnzbd\nzbdrone\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing\With.Alot.Of.Nested.Directories\Some.Real.Big.Thing",
    );

    assert_eq!(get_parent_path(&path), Some(parent_path));
}

#[test]
fn normalize_path_exception_empty() {
    assert!(clean_file_path("").is_err());
    assert!(clean_file_path("   ").is_err());
}

#[test]
fn get_actual_casing_should_return_original_value_in_linux() {
    let path = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(get_actual_casing(&path), path);
}

#[test]
fn get_ancestor_folders_should_return_all_ancestors_in_path_linux() {
    let result = get_ancestor_folders("/Test/TV/Series Title");
    assert_eq!(result, vec!["/", "Test", "TV", "Series Title"]);
}

#[test]
fn is_path_valid_should_be_true() {
    for path in [r"C:\Test\", r"C:\Test", r"C:\Test\TV\", r"C:\Test\TV"] {
        assert!(
            is_path_valid(&os_agnostic(path), PathValidation::CurrentOs),
            "{path}"
        );
    }
}

#[test]
fn is_path_valid_should_be_false_for_path_traversal() {
    for path in [
        r"C:\Test\..\TV",
        r"C:\Test\.\TV",
        r"C:\Test\TV\..",
        r"C:\Test\TV\.",
        r"C:\..\Test\TV",
        r"C:\Test\..\..\..\TV",
    ] {
        assert!(
            !is_path_valid(&os_agnostic(path), PathValidation::CurrentOs),
            "{path}"
        );
    }
}

#[test]
fn contains_path_traversal_should_be_true() {
    for path in [r"C:\Test\..\TV", r"C:\Test\.\TV", r"C:\Test\TV\.."] {
        assert!(contains_path_traversal(&os_agnostic(path)), "{path}");
    }
}

#[test]
fn contains_path_traversal_should_be_false() {
    for path in [
        r"C:\Test\TV",
        r"C:\Test\.hidden\TV",
        r"C:\Test\..hidden\TV",
        r"C:\Test\Series Title (2010)\Season 1",
    ] {
        assert!(!contains_path_traversal(&os_agnostic(path)), "{path}");
    }
}

#[test]
fn contains_path_traversal_should_be_false_on_unix() {
    for path in [
        r"/Test/TV\ Shows",
        r"/Test/TV\ Shows/Series Title\ (2010)",
        r"/Test/TV.",
        r"/Test/TV /Season 1",
    ] {
        assert!(!contains_path_traversal(path), "{path}");
    }
}

#[test]
fn is_path_valid_should_be_false_on_unix() {
    for path in ["", "relative/path"] {
        assert!(
            !is_path_valid(&os_agnostic(path), PathValidation::CurrentOs),
            "{path:?}"
        );
    }
}

#[test]
fn windows_path_should_return_clean_path() {
    let cases = [
        (r"C:\", r"C:\"),
        (r"C:\\", r"C:\"),
        (r"C:\Test", r"C:\Test"),
        (r"C:\Test\", r"C:\Test"),
        (r"\\server\share", r"\\server\share"),
        (r"\\server\share\", r"\\server\share"),
    ];
    for (path, expected) in cases {
        assert_eq!(get_clean_path(path).as_deref(), Some(expected), "{path}");
    }
}

#[test]
fn unix_path_should_return_clean_path() {
    for (path, expected) in [
        ("/", "/"),
        ("//", "/"),
        ("/test", "/test"),
        ("/test/", "/test"),
        ("/test//", "/test"),
    ] {
        assert_eq!(get_clean_path(path).as_deref(), Some(expected), "{path}");
    }
}

#[test]
fn windows_path_should_return_relative_path() {
    let cases = [
        (r"C:\Test\", r"C:\Test\Series Title", "Series Title"),
        (
            r"C:\Test\",
            r"C:\Test\Collection\Series Title",
            r"Collection\Series Title",
        ),
        (
            r"C:\Test\mydir\",
            r"C:\Test\mydir\Collection\Series Title",
            r"Collection\Series Title",
        ),
        (
            r"\\server\share",
            r"\\server\share\Series Title",
            "Series Title",
        ),
        (
            r"\\server\share\mydir\",
            r"\\server\share\mydir\/Collection\Series Title",
            r"Collection\Series Title",
        ),
    ];
    for (p, c, expected) in cases {
        assert_eq!(get_relative_path(p, c).unwrap(), expected, "{p} -> {c}");
    }
}

#[test]
fn unix_path_should_return_relative_path() {
    let cases = [
        ("/test", "/test/Series Title", "Series Title"),
        (
            "/test/",
            "/test/Collection/Series Title",
            "Collection/Series Title",
        ),
        ("/test/mydir", "/test/mydir/Series Title", "Series Title"),
        (
            "/test/mydir/",
            "/test/mydir/Collection/Series Title",
            "Collection/Series Title",
        ),
        (
            "/test/mydir/",
            r"/test/mydir/\Collection/Series Title",
            "Collection/Series Title",
        ),
    ];
    for (p, c, expected) in cases {
        assert_eq!(get_relative_path(p, c).unwrap(), expected, "{p} -> {c}");
    }
}

#[test]
fn relative_path_should_fail_when_not_a_child() {
    assert!(get_relative_path("/test", "/other/file").is_err());
}

#[test]
fn should_be_equal_with_different_unicode_representations() {
    let path = os_agnostic("C:\\Test\\file\u{e9}.mkv");
    let nfc: String = path.nfc().collect();
    let nfd: String = path.nfd().collect();
    assert_ne!(nfc, nfd);
    assert!(path_equals(&nfc, &nfd));
}

#[test]
fn path_extension_helpers() {
    assert_eq!(get_path_extension("/a/b.mkv"), ".mkv");
    assert_eq!(get_path_extension("/a/b."), "");
    assert_eq!(get_extension("/a.b/file"), "");
    assert_eq!(get_extension("/a/file.MKV"), ".MKV");
    assert_eq!(get_file_name("/a/b/c.mkv"), "c.mkv");
    assert_eq!(get_file_name_without_extension("/a/b/c.d.mkv"), "c.d");
    assert_eq!(get_directory_name("/a/b/c.mkv").as_deref(), Some("/a/b"));
    assert_eq!(get_directory_name("/a").as_deref(), Some("/"));
    assert_eq!(get_directory_name("/"), None);
    assert_eq!(combine("/a", "b"), "/a/b");
    assert_eq!(combine("/a/", "b"), "/a/b");
    assert_eq!(combine("/a", "/b"), "/b");
    assert_eq!(combine("/a", ""), "/a");
}

#[test]
fn longest_common_path() {
    let paths = vec![
        "/tv/Series/Season 1/a.mkv".to_string(),
        "/tv/Series/Season 2/b.mkv".to_string(),
    ];
    assert_eq!(
        get_longest_common_path(&paths).as_deref(),
        Some("/tv/Series")
    );
}

#[test]
fn ancestor_path() {
    assert_eq!(
        get_ancestor_path("/tv/Series/Season 1/a.mkv", "Series").as_deref(),
        Some("/tv/Series")
    );
    assert_eq!(
        get_ancestor_path("/tv/Series/Season 1/a.mkv", "Missing"),
        None
    );
}
