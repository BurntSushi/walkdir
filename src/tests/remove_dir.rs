use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    cursor::{Cursor, Dir},
    tests::util::TempDir,
};

#[test]
fn relative_and_absolute_paths() {
    let tmpdir = TempDir::new();
    for path in ["empty", "nested/child", "absolute", "keep"] {
        tmpdir.mkdirp(path);
    }
    tmpdir.touch("keep/file");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for path in [
        PathBuf::from("empty"),
        Path::new("nested").join("child"),
        tmpdir.join("absolute"),
    ] {
        dir.remove_dir(&path).unwrap();
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "keep"
            file "keep/file"
          dir "nested"
        "#,
    );
}

#[test]
fn errors_match_std() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("nonempty");
    tmpdir.touch_all(&["file", "nonempty/child"]);

    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in ["missing", "file", "nonempty", "di\0r"] {
        let expected = fs::remove_dir(tmpdir.join(name)).unwrap_err();
        let actual = dir.remove_dir(name).unwrap_err();
        assert_eq!(actual.kind(), expected.kind(), "{name:?}");
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          file "file"
          dir "nonempty"
            file "nonempty/child"
        "#,
    );
}

#[test]
fn empty_path_preserves_parent() {
    let tmpdir = TempDir::new();
    let dir = Dir::open(tmpdir.path()).unwrap();
    assert!(dir.remove_dir("").is_err());
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"dir ".""#,
    );
}

#[test]
fn symlinks_match_std() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.touch("target-file");
    tmpdir.mkdirp("target-directory");
    tmpdir.touch("target-directory/child");
    tmpdir.symlink_file("target-file", "file-link");
    tmpdir.symlink_file("target-file", "std-file-link");
    tmpdir.symlink_dir("target-directory", "directory-link");
    tmpdir.symlink_dir("target-directory", "std-directory-link");
    tmpdir.symlink_dir("missing", "broken-link");
    tmpdir.symlink_dir("missing", "std-broken-link");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in ["file-link", "directory-link", "broken-link"] {
        let expected = fs::remove_dir(tmpdir.join(format!("std-{name}")))
            .map_err(|e| e.kind());
        let actual = dir.remove_dir(name).map_err(|e| e.kind());
        assert_eq!(actual, expected, "{name}");
    }
    let snapshot =
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path()));
    if cfg!(windows) {
        insta::assert_snapshot!(snapshot, @r#"
        dir "."
          symlink "file-link"
          symlink "std-file-link"
          dir "target-directory"
            file "target-directory/child"
          file "target-file"
        "#);
    } else {
        insta::assert_snapshot!(snapshot, @r#"
        dir "."
          symlink "broken-link"
          symlink "directory-link"
          symlink "file-link"
          symlink "std-broken-link"
          symlink "std-directory-link"
          symlink "std-file-link"
          dir "target-directory"
            file "target-directory/child"
          file "target-file"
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
        // Wine deletes using cached paths after a parent rename. Keep this
        // regression enabled on native Windows.
        // https://github.com/wine-mirror/wine/blob/master/server/fd.c#L969
        eprintln!("skipping deletion after a parent rename under Wine");
        return;
    }

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent/child");
    let dir = Dir::open(tmpdir.join("parent")).unwrap();
    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();
    tmpdir.mkdirp("parent/child");
    tmpdir.touch("parent/child/keep");

    dir.remove_dir("child").unwrap();
    drop(dir);
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "parent"
            dir "parent/child"
              file "parent/child/keep"
          dir "renamed"
        "#,
    );
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn readonly_matches_std() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("ours");
    tmpdir.mkdirp("std");
    let original = fs::metadata(tmpdir.join("ours")).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    for name in ["ours", "std"] {
        fs::set_permissions(tmpdir.join(name), readonly.clone()).unwrap();
    }

    let dir = Dir::open(tmpdir.path()).unwrap();
    let actual = dir.remove_dir("ours").map_err(|e| e.kind());
    let expected = fs::remove_dir(tmpdir.join("std")).map_err(|e| e.kind());
    drop(dir);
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
    assert_eq!(actual, expected);
    if actual.is_ok() {
        insta::assert_snapshot!(snapshot, @r#"dir "." readonly=false"#);
    } else {
        insta::assert_snapshot!(snapshot, @r#"
        dir "." readonly=false
          dir "ours" readonly=true
          dir "std" readonly=true
        "#);
    }
}
