use std::{fs, io::Read};

use crate::{
    cursor::{Cursor, Dir},
    tests::util::TempDir,
};

#[test]
fn drop_original() {
    let tmpdir = TempDir::new();
    fs::write(tmpdir.join("file"), "contents").unwrap();
    let dir = Dir::open(tmpdir.path()).unwrap();
    let cloned = dir.try_clone();
    if cfg!(all(target_os = "wasi", target_env = "p1")) {
        assert_eq!(
            cloned.unwrap_err().kind(),
            std::io::ErrorKind::Unsupported,
        );
        return;
    }
    let cloned = cloned.unwrap();
    drop(dir);

    let mut contents = String::new();
    cloned.open_file("file").unwrap().read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "contents");
    cloned.create_dir("created").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "created"
          file "file"
        "#,
    );
}

#[test]
#[cfg_attr(
    all(target_os = "wasi", target_env = "p1"),
    ignore = "WASI cannot duplicate directory descriptors"
)]
fn drop_clone() {
    let tmpdir = TempDir::new();
    let dir = Dir::open(tmpdir.path()).unwrap();
    let cloned = dir.try_clone().unwrap();
    drop(cloned);

    dir.create_dir("created").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "created"
        "#,
    );
}

#[test]
#[cfg_attr(
    all(target_os = "wasi", target_env = "p1"),
    ignore = "WASI cannot duplicate directory descriptors"
)]
fn after_parent_rename() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent");
    fs::write(tmpdir.join("parent/file"), "original").unwrap();

    let dir = Dir::open(tmpdir.join("parent")).unwrap();

    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();
    tmpdir.mkdirp("parent");
    fs::write(tmpdir.join("parent/file"), "decoy").unwrap();

    let cloned = dir.try_clone().unwrap();
    drop(dir);
    let mut contents = String::new();
    cloned.open_file("file").unwrap().read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "original");
    cloned.create_dir("created").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "parent"
            file "parent/file"
          dir "renamed"
            dir "renamed/created"
            file "renamed/file"
        "#,
    );
}
