use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[cfg(any(unix, windows))]
use crate::Permissions;
use crate::{cursor::Dir, tests::util::TempDir};

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn dir_set_permissions() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("directory");
    tmpdir.mkdirp("nested");
    tmpdir.touch_all(&["file", "nested/file"]);

    // Exercise directory operations while a traversal cursor owns the handle.
    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in [
        PathBuf::from("file"),
        Path::new("nested").join("file"),
        PathBuf::from("directory"),
    ] {
        let path = tmpdir.join(&name);
        let original = dir.metadata(&name).unwrap().permissions();
        let original_std = fs::metadata(&path).unwrap().permissions();
        for readonly in [true, false] {
            let mut permissions = original.clone();
            permissions.set_readonly(readonly);
            dir.set_permissions(&name, permissions).unwrap();
            let actual = dir.metadata(&name).unwrap().permissions();

            let mut expected_std = original_std.clone();
            expected_std.set_readonly(readonly);
            fs::set_permissions(&path, expected_std).unwrap();
            let expected = dir.metadata(&name).unwrap().permissions();

            fs::set_permissions(&path, original_std.clone()).unwrap();
            assert_eq!(
                actual,
                expected,
                "{}: readonly={readonly}",
                name.display()
            );
        }
    }
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn dir_set_permissions_absolute_path() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("directory");
    tmpdir.touch("file");

    let dir = Dir::open(tmpdir.join("directory")).unwrap();
    let path = tmpdir.join("file");
    let original_std = fs::metadata(&path).unwrap().permissions();
    let original = crate::metadata(&path).unwrap().permissions();

    let mut permissions = original.clone();
    permissions.set_readonly(true);
    dir.set_permissions(&path, permissions.clone()).unwrap();

    let actual = crate::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, original_std).unwrap();
    assert_eq!(actual, permissions);
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn dir_set_permissions_errors() {
    let tmpdir = TempDir::new();
    tmpdir.touch("file");

    let dir = Dir::open(tmpdir.path()).unwrap();
    let permissions = dir.metadata("file").unwrap().permissions();
    assert_eq!(
        dir.set_permissions("missing", permissions.clone())
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        dir.set_permissions("fi\0le", permissions).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn dir_set_permissions_follows_symlink() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.touch("file");
    tmpdir.symlink_file("file", "link");

    let dir = Dir::open(tmpdir.path()).unwrap();
    let original_std =
        fs::metadata(tmpdir.join("file")).unwrap().permissions();
    let original = dir.metadata("file").unwrap().permissions();

    let mut permissions = original.clone();
    permissions.set_readonly(true);
    dir.set_permissions("link", permissions.clone()).unwrap();

    let actual = dir.metadata("file").unwrap().permissions();
    fs::set_permissions(tmpdir.join("file"), original_std).unwrap();
    assert_eq!(actual, permissions);
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn dir_set_permissions_after_rename() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent");
    tmpdir.touch("parent/file");

    let original_std =
        fs::metadata(tmpdir.join("parent/file")).unwrap().permissions();
    let dir = Dir::open(tmpdir.join("parent")).unwrap();
    let original = dir.metadata("file").unwrap().permissions();
    let mut permissions = original.clone();
    permissions.set_readonly(true);

    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();

    tmpdir.mkdirp("parent");
    tmpdir.touch("parent/file");

    let replacement =
        crate::metadata(&tmpdir.join("parent/file")).unwrap().permissions();
    dir.set_permissions("file", permissions.clone()).unwrap();

    let actual =
        crate::metadata(&tmpdir.join("renamed/file")).unwrap().permissions();
    fs::set_permissions(tmpdir.join("renamed/file"), original_std).unwrap();

    assert_eq!(actual, permissions);
    assert_eq!(
        crate::metadata(&tmpdir.join("parent/file")).unwrap().permissions(),
        replacement
    );
}

#[cfg(unix)]
#[test]
fn dir_set_permissions_unix_mode() {
    use crate::os::unix::PermissionsExt;

    let tmpdir = TempDir::new();
    tmpdir.touch("file");

    let dir = Dir::open(tmpdir.path()).unwrap();
    let original = dir.metadata("file").unwrap().permissions();
    for mode in [0o600, 0o440, 0o751] {
        dir.set_permissions("file", Permissions::from_mode(mode)).unwrap();
        let actual = dir.metadata("file").unwrap().permissions().mode();
        dir.set_permissions("file", original.clone()).unwrap();
        assert_eq!(actual & 0o7777, mode);
    }
}

#[cfg(windows)]
#[test]
fn dir_set_permissions_windows_attributes() {
    use std::os::windows::fs::MetadataExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN,
    };

    use crate::os::windows::PermissionsExt;

    let tmpdir = TempDir::new();
    tmpdir.touch("file");

    let path = tmpdir.join("file");
    let dir = Dir::open(tmpdir.path()).unwrap();
    let original = dir.metadata("file").unwrap().permissions();
    let before = fs::metadata(&path).unwrap();

    let mask = FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN;
    dir.set_permissions("file", Permissions::from_file_attributes(mask))
        .unwrap();

    let changed = fs::metadata(&path).unwrap();
    dir.set_permissions("file", Permissions::from_file_attributes(0)).unwrap();

    let cleared = fs::metadata(&path).unwrap();
    dir.set_permissions("file", original).unwrap();

    assert_eq!(changed.file_attributes() & mask, mask);
    assert_eq!(cleared.file_attributes() & FILE_ATTRIBUTE_HIDDEN, 0);
    assert_eq!(changed.modified().unwrap(), before.modified().unwrap());
    assert_eq!(cleared.modified().unwrap(), before.modified().unwrap());
    assert_eq!(changed.created().unwrap(), before.created().unwrap());
    assert_eq!(cleared.created().unwrap(), before.created().unwrap());
}

#[cfg(windows)]
#[test]
fn dir_set_permissions_windows_clears_readonly() {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Storage::FileSystem::FILE_WRITE_ATTRIBUTES;

    let tmpdir = TempDir::new();
    tmpdir.touch("file");
    let path = tmpdir.join("file");
    let dir = Dir::open(tmpdir.path()).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();

    // Wine can remove attribute-write access when setting readonly. Check
    // that the environment allows the handle access this operation needs.
    match fs::OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).open(&path)
    {
        Ok(handle) => drop(handle),
        Err(err) => {
            fs::set_permissions(&path, original).unwrap();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
            eprintln!(
                "skipping: attribute-write access to readonly file denied"
            );
            return;
        }
    }

    let mut permissions = dir.metadata("file").unwrap().permissions();
    permissions.set_readonly(false);
    let result = dir.set_permissions("file", permissions);
    let actual = fs::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, original).unwrap();
    result.unwrap();
    assert!(!actual.readonly());
}

#[test]
fn readonly_matches_std_without_modifying_file() {
    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, "contents").unwrap();

    let metadata = crate::metadata(&path).unwrap();
    let original = metadata.permissions();
    let original_std = fs::metadata(&path).unwrap().permissions();
    let mut actual = original.clone();
    let mut expected = original_std.clone();
    assert_eq!(actual, original);

    for readonly in [true, false, true] {
        actual.set_readonly(readonly);
        expected.set_readonly(readonly);
        assert_eq!(actual.readonly(), expected.readonly());
        assert_eq!(metadata.permissions(), original);
        assert_eq!(fs::metadata(&path).unwrap().permissions(), original_std);
    }
}

#[cfg(unix)]
#[test]
fn unix_permissions_ext_matches_std() {
    use std::os::unix::fs::PermissionsExt as StdPermissionsExt;

    use crate::os::unix::PermissionsExt;

    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, "contents").unwrap();
    let actual = crate::metadata(&path).unwrap().permissions();
    let expected = fs::metadata(&path).unwrap().permissions();
    assert_eq!(actual.mode(), expected.mode());

    for mode in [
        0,
        0o200,
        0o020,
        0o002,
        0o444,
        0o755,
        0o6754,
        0o107777,
        0o047777,
        u32::MAX,
    ] {
        let mut actual = Permissions::from_mode(mode);
        let mut expected = fs::Permissions::from_mode(mode);
        assert_eq!(actual.mode(), expected.mode());
        assert_eq!(actual.readonly(), expected.readonly());

        for readonly in [true, false, true] {
            actual.set_readonly(readonly);
            expected.set_readonly(readonly);
            assert_eq!(actual.mode(), expected.mode());
            assert_eq!(actual.readonly(), expected.readonly());
        }

        actual.set_mode(mode ^ 0o755);
        expected.set_mode(mode ^ 0o755);
        assert_eq!(actual.mode(), expected.mode());
        assert_eq!(actual.readonly(), expected.readonly());
        assert_eq!(actual, Permissions::from_mode(expected.mode()));
    }
    assert_ne!(Permissions::from_mode(0o600), Permissions::from_mode(0o640));
}

#[cfg(windows)]
#[test]
fn windows_permissions_ext_preserves_attributes() {
    use std::os::windows::fs::MetadataExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
    };

    use crate::os::windows::PermissionsExt;

    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, "contents").unwrap();

    let expected = fs::metadata(&path).unwrap();
    let mut actual = crate::metadata(&path).unwrap().permissions();
    let attributes = expected.file_attributes();
    assert_eq!(actual.file_attributes(), attributes);
    assert_eq!(actual, Permissions::from_file_attributes(attributes));

    let mut expected_permissions = expected.permissions();
    for readonly in [true, false, true] {
        actual.set_readonly(readonly);
        expected_permissions.set_readonly(readonly);
        assert_eq!(actual.readonly(), expected_permissions.readonly());
        assert_eq!(
            actual.file_attributes() & !FILE_ATTRIBUTE_READONLY,
            attributes & !FILE_ATTRIBUTE_READONLY
        );
    }

    let attributes = FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN;
    actual.set_file_attributes(attributes);
    actual.set_readonly(true);
    assert_eq!(
        actual,
        Permissions::from_file_attributes(
            attributes | FILE_ATTRIBUTE_READONLY
        )
    );

    actual.set_readonly(false);
    assert_eq!(actual.file_attributes(), attributes);
    assert_ne!(
        actual,
        Permissions::from_file_attributes(FILE_ATTRIBUTE_ARCHIVE)
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions(),
        expected.permissions()
    );
}
