use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::{
    cursor::{Cursor, Dir},
    tests::util::TempDir,
};

#[test]
fn relative_and_absolute_paths() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("nested");
    tmpdir.touch_all(&["file", "nested/file", "absolute", "keep"]);

    let dir = Dir::open(tmpdir.path()).unwrap();
    for path in [
        PathBuf::from("file"),
        Path::new("nested").join("file"),
        tmpdir.join("absolute"),
    ] {
        dir.remove_file(&path).unwrap();
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          file "keep"
          dir "nested"
        "#,
    );
}

#[test]
fn errors_match_std() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("empty");
    tmpdir.mkdirp("nonempty");
    tmpdir.touch("nonempty/child");
    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in ["missing", "empty", "nonempty", "fi\0le"] {
        let expected = fs::remove_file(tmpdir.join(name)).unwrap_err();
        let actual = dir.remove_file(name).unwrap_err();
        assert_eq!(actual.kind(), expected.kind(), "{name:?}");
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "empty"
          dir "nonempty"
            file "nonempty/child"
        "#,
    );
}

#[test]
fn symlinks_match_std() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.touch("target");
    tmpdir.mkdirp("directory");
    tmpdir.touch("directory/child");
    tmpdir.symlink_file("target", "file-link");
    tmpdir.symlink_file("target", "std-file-link");
    tmpdir.symlink_file("missing", "broken-link");
    tmpdir.symlink_file("missing", "std-broken-link");
    tmpdir.symlink_dir("directory", "directory-link");
    tmpdir.symlink_dir("directory", "std-directory-link");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in ["file-link", "broken-link", "directory-link"] {
        let expected_path = tmpdir.join(format!("std-{name}"));
        let expected = fs::remove_file(&expected_path).map_err(|e| e.kind());
        let actual = dir.remove_file(name).map_err(|e| e.kind());
        assert_eq!(actual, expected, "{name}");
    }
    let snapshot =
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path()));
    if cfg!(windows) {
        insta::assert_snapshot!(snapshot, @r#"
        dir "."
          dir "directory"
            file "directory/child"
          symlink "directory-link"
          symlink "std-directory-link"
          file "target"
        "#);
    } else {
        insta::assert_snapshot!(snapshot, @r#"
        dir "."
          dir "directory"
            file "directory/child"
          file "target"
        "#);
    }
}

#[test]
fn after_parent_rename() {
    if !Dir::supports_relative() {
        return;
    }
    #[cfg(windows)]
    if crate::tests::util::is_wine() {
        // Wine deletes using a cached path that can become stale after a
        // parent rename. Keep this regression enabled on native Windows.
        // https://github.com/wine-mirror/wine/blob/master/server/fd.c#L969
        eprintln!("skipping deletion after a parent rename under Wine");
        return;
    }

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent");
    tmpdir.touch("parent/file");
    let dir = Dir::open(tmpdir.join("parent")).unwrap();
    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();
    tmpdir.mkdirp("parent");
    tmpdir.touch("parent/file");

    dir.remove_file("file").unwrap();
    drop(dir);
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "parent"
            file "parent/file"
          dir "renamed"
        "#,
    );
}

#[test]
fn open_handle_remains_usable() {
    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, "contents").unwrap();
    let dir = Dir::open(tmpdir.path()).unwrap();
    let mut file = dir.open_file("file").unwrap();

    dir.remove_file("file").unwrap();
    drop(dir);
    let mut contents = String::new();
    file.read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "contents");
    drop(file);
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"dir ".""#,
    );
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn readonly_matches_std() {
    let tmpdir = TempDir::new();
    tmpdir.touch_all(&["ours", "std"]);

    let original = fs::metadata(tmpdir.join("ours")).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    for name in ["ours", "std"] {
        fs::set_permissions(tmpdir.join(name), readonly.clone()).unwrap();
    }

    let dir = Dir::open(tmpdir.path()).unwrap();
    let actual = dir.remove_file("ours").map_err(|e| e.kind());
    let expected = fs::remove_file(tmpdir.join("std")).map_err(|e| e.kind());
    drop(dir);
    // Snapshot readonly metadata before restoring permissions for cleanup.
    let snapshot = tmpdir
        .snapshot()
        .readonly(true)
        .recursive(&mut Cursor::new(tmpdir.path()));
    for name in ["ours", "std"] {
        let path = tmpdir.join(name);
        if path.exists() {
            fs::set_permissions(path, original.clone()).unwrap();
        }
    }
    // Older std versions reject readonly files on Windows without trying
    // POSIX deletion. Our implementation can succeed in that case.
    if cfg!(windows)
        && actual.is_ok()
        && expected == Err(std::io::ErrorKind::PermissionDenied)
    {
        insta::assert_snapshot!(snapshot, @r#"
        dir "." readonly=false
          file "std" readonly=true
        "#);
    } else {
        assert_eq!(actual, expected);
        if actual.is_ok() {
            insta::assert_snapshot!(snapshot, @r#"dir "." readonly=false"#);
        } else {
            insta::assert_snapshot!(snapshot, @r#"
            dir "." readonly=false
              file "ours" readonly=true
              file "std" readonly=true
            "#);
        }
    }
}
