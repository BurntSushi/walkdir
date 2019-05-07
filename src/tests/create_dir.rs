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
    tmpdir.mkdirp("nested");

    let dir = Dir::open(tmpdir.path()).unwrap();
    dir.create_dir("created").unwrap();

    dir.create_dir(Path::new("nested").join("child")).unwrap();
    dir.create_dir(tmpdir.join("absolute")).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "absolute"
          dir "created"
          dir "nested"
            dir "nested/child"
        "#,
    );
}

#[test]
fn errors_leave_entries_unchanged() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("existing");
    tmpdir.touch("file");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for path in [
        PathBuf::from("existing"),
        PathBuf::from("file"),
        PathBuf::from("."),
        PathBuf::from(""),
        PathBuf::from("di\0r"),
        Path::new("missing").join("child"),
        Path::new("file").join("child"),
    ] {
        assert!(dir.create_dir(&path).is_err(), "{path:?}");
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "existing"
          file "file"
        "#,
    );
}

#[test]
fn symlinks() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("target-directory");
    tmpdir.touch("target-file");
    tmpdir.symlink_file("target-file", "file-link");
    tmpdir.symlink_file("missing", "broken-link");
    tmpdir.symlink_dir("target-directory", "directory-link");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for name in ["file-link", "broken-link", "directory-link"] {
        let expected = fs::create_dir(tmpdir.join(name)).unwrap_err();
        let actual = dir.create_dir(name).unwrap_err();
        assert_eq!(actual.kind(), expected.kind(), "{name}");
    }
    dir.create_dir(Path::new("directory-link").join("child")).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          symlink "broken-link"
          symlink "directory-link"
          symlink "file-link"
          dir "target-directory"
            dir "target-directory/child"
          file "target-file"
        "#,
    );
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(
            &mut Cursor::builder().follow_links(true).build(tmpdir.path()),
        ),
        @r#"
    dir "."
      error "./broken-link: i/o error for operation: NotFound"
      dir "directory-link"
        dir "directory-link/child"
      file "file-link"
      dir "target-directory"
        dir "target-directory/child"
      file "target-file"
    "#,
    );
}

#[test]
fn after_parent_rename() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent");
    let dir = Dir::open(tmpdir.join("parent")).unwrap();
    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();
    tmpdir.mkdirp("parent");

    dir.create_dir("child").unwrap();
    dir.open_dir("child").unwrap().create_dir("nested").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "parent"
          dir "renamed"
            dir "renamed/child"
              dir "renamed/child/nested"
        "#,
    );
}

#[cfg(unix)]
#[test]
fn permissions_match_std() {
    use std::os::unix::fs::MetadataExt;

    let tmpdir = TempDir::new();
    let dir = Dir::open(tmpdir.path()).unwrap();
    dir.create_dir("ours").unwrap();
    fs::create_dir(tmpdir.join("std")).unwrap();
    assert_eq!(
        fs::metadata(tmpdir.join("ours")).unwrap().mode(),
        fs::metadata(tmpdir.join("std")).unwrap().mode(),
    );
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "ours"
          dir "std"
        "#,
    );
}
