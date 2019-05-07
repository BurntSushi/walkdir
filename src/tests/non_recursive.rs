use std::path::Path;

use crate::{cursor::Dir, tests::util::TempDir};

#[test]
fn empty() {
    let tmpdir = TempDir::new();
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @"",
    );
}

#[test]
fn one_dir() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a");

    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @r#"dir "a""#,
    );
}

#[test]
fn one_file() {
    let tmpdir = TempDir::new();
    tmpdir.touch("a");

    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @r#"file "a""#,
    );
}

#[test]
fn one_dir_file() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("foo");
    tmpdir.touch("foo/a");

    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @r#"dir "foo""#,
    );
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(tmpdir.join("foo"))),
        @r#"file "a""#,
    );
}

#[test]
fn many_files() {
    let tmpdir = TempDir::new();
    tmpdir.touch_all(&["a", "b", "c", "d"]);

    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @r#"
    file "a"
    file "b"
    file "c"
    file "d"
    "#,
    );
}

#[test]
fn many_mixed() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("b");
    tmpdir.mkdirp("d");
    tmpdir.touch_all(&["a", "c"]);

    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(open(&tmpdir)),
        @r#"
    file "a"
    dir "b"
    file "c"
    dir "d"
    "#,
    );
}

#[test]
fn symlink() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.touch("a");
    tmpdir.symlink_file("a", "a-link");
    tmpdir.symlink_file("missing", "dangling");

    insta::assert_snapshot!(
        tmpdir.snapshot().readonly(true).non_recursive(open(&tmpdir)),
        @r#"
    file "a" readonly=false
    symlink "a-link" readonly=false
    symlink "dangling" readonly=false
    "#,
    );
}

#[test]
fn openat() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("foo");
    tmpdir.touch("foo/a");

    let root = open(&tmpdir);
    let foo = root.open_dir("foo").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(foo),
        @r#"file "a""#,
    );
}

#[track_caller]
fn open(path: impl AsRef<Path>) -> Dir {
    Dir::open(path).unwrap()
}
