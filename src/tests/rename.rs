use std::{fs, path::Path};

use crate::{
    cursor::{Cursor, Dir},
    tests::util::TempDir,
};

#[test]
fn relative_paths() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source/nested");
    tmpdir.mkdirp("destination/nested");
    tmpdir.touch("source/nested/file");

    // Exercise directory handles owned by traversal cursors, too.
    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();
    source
        .rename(
            Path::new("nested").join("file"),
            &destination,
            Path::new("nested").join("renamed.txt"),
        )
        .unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
            dir "destination/nested"
              file "destination/nested/renamed.txt"
          dir "source"
            dir "source/nested"
        "#,
    );
}

#[test]
fn same_directory_and_replacement() {
    let tmpdir = TempDir::new();
    fs::write(tmpdir.join("source"), "source contents").unwrap();
    fs::write(tmpdir.join("destination"), "destination contents").unwrap();

    let dir = Dir::open(tmpdir.path()).unwrap();
    dir.rename("source", &dir, "renamed").unwrap();
    dir.rename("renamed", &dir, "renamed").unwrap();
    dir.rename("renamed", &dir, "destination").unwrap();
    assert_eq!(
        fs::read(tmpdir.join("destination")).unwrap(),
        b"source contents"
    );
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          file "destination"
        "#,
    );
}

#[test]
fn directory_tree() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source/tree/nested");
    tmpdir.mkdirp("destination");
    tmpdir.touch_all(&["source/tree/file", "source/tree/nested/child"]);

    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();
    source.rename("tree", &destination, "renamed").unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
            dir "destination/renamed"
              file "destination/renamed/file"
              dir "destination/renamed/nested"
                file "destination/renamed/nested/child"
          dir "source"
        "#,
    );
}

#[test]
fn absolute_paths() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source");
    tmpdir.mkdirp("destination");
    tmpdir.touch_all(&["source/one", "source/two", "source/three"]);

    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();
    source
        .rename("one", &destination, tmpdir.join("destination/one"))
        .unwrap();
    source.rename(tmpdir.join("source/two"), &destination, "two").unwrap();
    source
        .rename(
            tmpdir.join("source/three"),
            &destination,
            tmpdir.join("destination/three"),
        )
        .unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
            file "destination/one"
            file "destination/three"
            file "destination/two"
          dir "source"
        "#,
    );
}

#[test]
fn errors_leave_entries_unchanged() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source/directory");
    tmpdir.mkdirp("destination/directory");
    tmpdir.touch_all(&["source/file", "destination/file"]);

    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();
    for (from, to) in [
        ("missing", "renamed"),
        ("file", ""),
        ("", "renamed"),
        ("fi\0le", "renamed"),
        ("file", "rena\0med"),
        ("file", "directory"),
    ] {
        assert!(
            source.rename(from, &destination, to).is_err(),
            "{from:?} -> {to:?}"
        );
    }
    assert!(
        source
            .rename("file", &destination, Path::new("missing").join("file"))
            .is_err()
    );
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
            dir "destination/directory"
            file "destination/file"
          dir "source"
            dir "source/directory"
            file "source/file"
        "#,
    );
}

#[test]
fn symlinks() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source");
    tmpdir.mkdirp("destination");
    tmpdir.mkdirp("target-directory");
    tmpdir.touch_all(&["target-file", "target-directory/child"]);
    tmpdir.symlink_file("target-file", "source/file-link");
    tmpdir.symlink_file("missing", "source/broken-link");
    tmpdir.symlink_dir("target-directory", "source/directory-link");

    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();

    for name in ["file-link", "broken-link", "directory-link"] {
        let target = fs::read_link(tmpdir.join("source").join(name)).unwrap();
        source.rename(name, &destination, name).unwrap();
        assert_eq!(
            fs::read_link(tmpdir.join("destination").join(name)).unwrap(),
            target
        );
    }
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
            symlink "destination/broken-link"
            symlink "destination/directory-link"
            symlink "destination/file-link"
          dir "source"
          dir "target-directory"
            file "target-directory/child"
          file "target-file"
        "#,
    );
}

#[test]
fn after_parents_renamed() {
    if !Dir::supports_relative() {
        return;
    }
    #[cfg(windows)]
    if crate::tests::util::is_wine() {
        // Wine uses cached paths for renames, even after a parent has moved.
        // Keep the regression enabled on native Windows.
        // https://github.com/wine-mirror/wine/blob/wine-10.0/server/fd.c
        eprintln!("skipping rename after a parent rename under Wine");
        return;
    }

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("source");
    tmpdir.mkdirp("destination");
    fs::write(tmpdir.join("source/file"), "original").unwrap();
    let source = Dir::open(tmpdir.join("source")).unwrap();
    let destination = Dir::open(tmpdir.join("destination")).unwrap();

    fs::rename(tmpdir.join("source"), tmpdir.join("source-renamed")).unwrap();
    fs::rename(tmpdir.join("destination"), tmpdir.join("destination-renamed"))
        .unwrap();
    tmpdir.mkdirp("source");
    tmpdir.mkdirp("destination");
    fs::write(tmpdir.join("source/file"), "decoy").unwrap();

    source.rename("file", &destination, "moved").unwrap();
    assert_eq!(
        fs::read(tmpdir.join("destination-renamed/moved")).unwrap(),
        b"original"
    );
    assert_eq!(fs::read(tmpdir.join("source/file")).unwrap(), b"decoy");
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"
        dir "."
          dir "destination"
          dir "destination-renamed"
            file "destination-renamed/moved"
          dir "source"
            file "source/file"
          dir "source-renamed"
        "#,
    );
}
