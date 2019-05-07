use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::{
    cursor::{Cursor, Dir},
    tests::util::TempDir,
};

const SUPPORTS_SAME_FILE_SYSTEM: bool =
    cfg!(any(unix, windows, all(target_os = "wasi", target_env = "p1")));

#[test]
fn build_at_file_and_invalid_names() {
    let tmpdir = TempDir::new();
    tmpdir.touch("leaf");
    let parent = || Dir::open(tmpdir.path()).unwrap();

    let mut cursor = Cursor::builder().build_at(parent(), "leaf");
    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.depth(), 0);
    assert_eq!(entry.path(), Path::new("leaf"));
    assert_eq!(entry.dir_entry().file_name(), "leaf");
    assert!(entry.dir_entry().file_type().is_file());
    assert!(entry.parent().unwrap().metadata("leaf").unwrap().is_file());
    assert!(cursor.next().is_none());

    let absolute = tmpdir.join("leaf");
    let invalid_names =
        ["", ".", "..", "./leaf", "leaf/", "dir/leaf", "leaf\0"];
    for name in
        invalid_names.into_iter().map(Path::new).chain([absolute.as_path()])
    {
        let mut cursor = Cursor::builder().build_at(parent(), name);
        let err = cursor.next().unwrap().unwrap_err();
        assert_eq!(
            err.io_error().unwrap().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(err.path(), Some(name));
        assert_eq!(err.depth(), 0);
        assert!(cursor.next().is_none());
    }

    let mut cursor = Cursor::builder().build_at(parent(), "missing");
    let err = cursor.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(Path::new("missing")));
    assert_eq!(err.depth(), 0);
    assert!(cursor.next().is_none());
}

#[test]
fn build_at_reopens_relative_to_renamed_parent() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent/root/a");
    tmpdir.mkdirp("parent/root/b");
    tmpdir.touch_all(&["parent/root/a/leaf", "parent/root/b/leaf"]);
    let parent = Dir::open(tmpdir.join("parent")).unwrap();
    let mut cursor = Cursor::builder()
        .max_open(2)
        .same_file_system(SUPPORTS_SAME_FILE_SYSTEM)
        .contents_first(true)
        .sort_by(|a, b| a.path().cmp(b.path()))
        .build_at(parent, "root");

    std::fs::rename(tmpdir.join("parent"), tmpdir.join("moved")).unwrap();
    for (path, has_parent) in [
        ("root/a/leaf", true),
        ("root/a", false),
        ("root/b/leaf", true),
        ("root/b", false),
        ("root", true),
    ] {
        let entry = cursor.next().unwrap().unwrap();
        let path = Path::new(path);
        assert_eq!(entry.path(), path);
        assert_eq!(
            entry.dir_entry().relative_path(),
            path.strip_prefix("root").unwrap(),
        );
        assert_eq!(entry.parent().is_some(), has_parent);
    }
    assert!(cursor.next().is_none());
}

#[test]
fn build_at_detects_loops_through_evicted_directories() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/child");
    tmpdir.symlink_dir("root", "root/child/back-to-root");
    tmpdir.symlink_dir(tmpdir.path(), "root/child/back-to-parent");
    let mut cursor = Cursor::builder()
        .max_open(3)
        .follow_links(true)
        .build_at(Dir::open(tmpdir.path()).unwrap(), "root");
    let mut loops = vec![];
    let mut previous = PathBuf::new();
    while let Some(result) = cursor.next() {
        match result {
            Ok(entry) => previous = entry.path().to_path_buf(),
            Err(err) => {
                let path = err.path().unwrap();
                assert_eq!(path, previous);
                let ancestor = err.loop_ancestor().unwrap();
                loops.push((path.to_path_buf(), ancestor.to_path_buf()));
            }
        }
    }
    loops.sort_unstable();
    assert_eq!(
        loops,
        [
            ("root/child/back-to-parent".into(), ".".into()),
            ("root/child/back-to-root".into(), "root".into()),
        ],
    );
}

#[test]
fn removed_root_after_yield() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    let root = tmpdir.join("root");
    let mut cursor = Cursor::new(&root);
    assert_eq!(cursor.next().unwrap().unwrap().path(), root);
    std::fs::remove_dir(&root).unwrap();

    let err = cursor.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(root.as_path()));
    assert_eq!(err.depth(), 0);
    assert_eq!(err.io_error().unwrap().kind(), std::io::ErrorKind::NotFound);
    assert!(cursor.next().is_none());
    assert!(cursor.next().is_none());
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut Cursor::new(tmpdir.path())),
        @r#"dir ".""#,
    );
}

#[test]
fn removed_child_after_yield() {
    for skip in [false, true] {
        let tmpdir = TempDir::new();
        tmpdir.mkdirp("child");
        tmpdir.touch("sibling");
        let child = tmpdir.join("child");

        let mut cursor = Cursor::builder()
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.path());
        assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.path());
        assert_eq!(cursor.next().unwrap().unwrap().path(), child);

        std::fs::remove_dir(&child).unwrap();
        if skip {
            cursor.skip_current_dir();
            cursor.skip_current_dir();
        } else {
            let err = cursor.next().unwrap().unwrap_err();
            assert_eq!(err.path(), Some(child.as_path()));
            assert_eq!(err.depth(), 1);
            assert_eq!(
                err.io_error().unwrap().kind(),
                std::io::ErrorKind::NotFound,
            );
        }
        assert_eq!(
            cursor.next().unwrap().unwrap().path(),
            tmpdir.join("sibling")
        );
        assert!(cursor.next().is_none());
    }
}

#[test]
fn child_replaced_by_symlink_after_yield() {
    let wasi = cfg!(all(target_os = "wasi", target_env = "p1"));
    if !wasi {
        skip_if_no_symlinks!();
    }

    for follow_links in [false, true] {
        if wasi && follow_links {
            continue;
        }
        for max_open in [1, usize::MAX] {
            let tmpdir = TempDir::new();
            tmpdir.mkdirp("child");
            tmpdir.touch("sibling");
            let child = tmpdir.join("child");

            let mut cursor = Cursor::builder()
                .follow_links(follow_links)
                .max_open(max_open)
                .sort_by(|a, b| a.path().cmp(b.path()))
                .build(tmpdir.path());
            assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.path());
            assert_eq!(cursor.next().unwrap().unwrap().path(), child);

            std::fs::remove_dir(&child).unwrap();
            tmpdir.symlink_dir(tmpdir.path(), "child");
            assert!(child.is_dir());

            let err = cursor.next().unwrap().unwrap_err();
            assert_eq!(err.path(), Some(child.as_path()));
            assert_eq!(err.depth(), 1);
            if follow_links {
                assert_eq!(err.loop_ancestor(), Some(tmpdir.path()));
            } else {
                assert!(err.io_error().is_some());
            }
            assert_eq!(
                cursor.next().unwrap().unwrap().path(),
                tmpdir.join("sibling"),
            );
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
fn empty() {
    let tmpdir = TempDir::new();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor(tmpdir.path())),
        @r#"dir ".""#,
    );
}

#[test]
fn root_file_name() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child/grandchild");
    tmpdir.touch("child/grandchild/leaf");

    let mut cursor = cursor(tmpdir.path().join("child/grandchild"));
    insta::assert_snapshot!(
        tmpdir
            .snapshot()
            .file_name(true)
            .root_file_name(true)
            .recursive(&mut cursor),
        @r#"
    dir "child/grandchild" file_name="grandchild"
      file "child/grandchild/leaf" file_name="leaf"
    "#,
    );
}

#[test]
fn hidden_names() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp(".hidden-dir");
    tmpdir.touch_all(&[".hidden-dir/visible", ".hidden-file", "visible"]);

    let mut actual = BTreeMap::new();
    let mut cursor = Cursor::new(tmpdir.path());
    while let Some(entry) = cursor.next() {
        let entry = entry.unwrap();
        let depth = entry.depth();
        let entry = entry.into_dir_entry();
        let hidden = entry.is_hidden();
        let owned = entry.into_owned();
        assert_eq!(owned.depth(), depth);
        assert_eq!(owned.is_hidden(), hidden);
        actual.insert(
            owned.path().strip_prefix(tmpdir.path()).unwrap().to_path_buf(),
            hidden,
        );
    }
    assert_eq!(
        actual,
        BTreeMap::from([
            (PathBuf::new(), false),
            (PathBuf::from(".hidden-dir"), true),
            (PathBuf::from(".hidden-dir/visible"), false),
            (PathBuf::from(".hidden-file"), true),
            (PathBuf::from("visible"), false),
        ]),
    );

    let mut cursor = Cursor::new(tmpdir.join(".hidden-dir"));
    assert!(cursor.next().unwrap().unwrap().dir_entry().is_hidden());
}

#[cfg(windows)]
#[test]
fn hidden_file_attribute() {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

    use crate::{Permissions, cursor::Dir, os::windows::PermissionsExt};

    let tmpdir = TempDir::new();
    tmpdir.touch_all(&["hidden", "visible"]);
    let dir = Dir::open(tmpdir.path()).unwrap();
    dir.set_permissions(
        "hidden",
        Permissions::from_file_attributes(FILE_ATTRIBUTE_HIDDEN),
    )
    .unwrap();

    let mut cursor = Cursor::new(tmpdir.path());
    let mut found = false;
    while let Some(entry) = cursor.next() {
        let entry = entry.unwrap().into_dir_entry();
        if entry.file_name() == "hidden" {
            assert!(entry.is_hidden());
            found = true;
        } else if entry.file_name() == "visible" {
            assert!(!entry.is_hidden());
        }
    }
    assert!(found);
}

#[test]
fn nested() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child/grandchild");
    tmpdir.touch("child/grandchild/leaf");

    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor(tmpdir.path())),
        @r#"
        dir "."
          dir "child"
            dir "child/grandchild"
              file "child/grandchild/leaf"
        "#,
    );
}

#[test]
fn siblings() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a");
    tmpdir.mkdirp("b");
    tmpdir.touch("a/leaf-a");
    tmpdir.touch("b/leaf-b");

    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor(tmpdir.path())),
        @r#"
        dir "."
          dir "a"
            file "a/leaf-a"
          dir "b"
            file "b/leaf-b"
        "#,
    );
}

#[test]
fn full_paths() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/empty");
    tmpdir.mkdirp("empty");
    tmpdir.touch_all(&["root-file", "a/first", "a/deep/leaf", "b/last"]);

    let mut cursor = cursor(tmpdir.path());
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor),
        @r#"
        dir "."
          dir "a"
            dir "a/deep"
              file "a/deep/leaf"
            file "a/first"
          dir "b"
            dir "b/empty"
            file "b/last"
          dir "empty"
          file "root-file"
        "#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn follow_links() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.mkdirp("target/sub");
    tmpdir.touch_all(&["root/plain", "target/sub/leaf"]);
    tmpdir.symlink_dir("target", "root/dir-link");
    tmpdir.symlink_file("target/sub/leaf", "root/file-link");
    tmpdir.symlink_file("root/file-link", "root/chain");

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let builder = || {
                    let builder = Cursor::builder()
                        .contents_first(contents_first)
                        .same_file_system(true);
                    if sorted {
                        builder.sort_by(|a, b| a.path().cmp(b.path()))
                    } else {
                        builder
                    }
                };
                let mut cursor = builder().follow_links(true).build(tmpdir.join("root"));
                insta::assert_snapshot!(
                    tmpdir.snapshot().file_name(true).recursive(&mut cursor),
                    @r#"
                    dir "root"
                      file "root/chain" file_name="chain"
                      dir "root/dir-link" file_name="dir-link"
                        dir "root/dir-link/sub" file_name="sub"
                          file "root/dir-link/sub/leaf" file_name="leaf"
                      file "root/file-link" file_name="file-link"
                      file "root/plain" file_name="plain"
                    "#,
                );
                for builder in [builder(), builder().follow_links(false)] {
                    insta::assert_snapshot!(
                        tmpdir.snapshot().recursive(&mut builder.build(tmpdir.join("root"))),
                        @r#"
                        dir "root"
                          symlink "root/chain"
                          symlink "root/dir-link"
                          symlink "root/file-link"
                          file "root/plain"
                        "#,
                    );
                }
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn follow_links_root() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("target/sub");
    tmpdir.touch("target/sub/leaf");
    tmpdir.symlink_dir("target", "link");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for follow_links in [false, true] {
                let mut cursor = Cursor::builder()
                    .follow_links(follow_links)
                    .contents_first(contents_first)
                    .same_file_system(true)
                    .build(tmpdir.join("link"));
                let snapshot = tmpdir.snapshot().sort(false);
                if !follow_links && contents_first {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                            file "link/sub/leaf"
                          dir "link/sub"
                        symlink "link"
                        "#,
                    );
                } else if !follow_links {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                        symlink "link"
                          dir "link/sub"
                            file "link/sub/leaf"
                        "#,
                    );
                } else if contents_first {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                            file "link/sub/leaf"
                          dir "link/sub"
                        dir "link"
                        "#,
                    );
                } else {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                        dir "link"
                          dir "link/sub"
                            file "link/sub/leaf"
                        "#,
                    );
                }
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn follow_links_metadata() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    std::fs::write(tmpdir.join("target"), b"contents").unwrap();
    tmpdir.symlink_file("target", "link");
    for follow_links in [false, true] {
        // Check both a root link and a link with an open parent handle.
        for root in [tmpdir.join("link"), tmpdir.path().to_path_buf()] {
            let mut cursor =
                Cursor::builder().follow_links(follow_links).build(root);
            let mut owned_link = None;
            while let Some(result) = cursor.next() {
                let entry = result.unwrap();
                let is_link = entry.path() == tmpdir.join("link");
                assert_eq!(entry.dir_entry().path_is_symlink(), is_link);
                let metadata = entry.metadata().unwrap();
                assert_eq!(metadata.is_symlink(), is_link && !follow_links);
                if is_link {
                    assert_eq!(entry.dir_entry().file_name(), "link");
                    assert_eq!(
                        entry.dir_entry().file_type().is_file(),
                        follow_links
                    );
                    assert_eq!(metadata.is_file(), follow_links);
                    if follow_links {
                        assert_eq!(metadata.len(), 8);
                    }
                    if let Some(parent) = entry.parent() {
                        assert!(
                            parent
                                .symlink_metadata("link")
                                .unwrap()
                                .is_symlink()
                        );
                        assert!(parent.metadata("link").unwrap().is_file());
                    }
                    owned_link = Some(entry.into_dir_entry().into_owned());
                }
            }
            assert!(owned_link.unwrap().path_is_symlink());
        }
    }
}

#[test]
fn root_file() {
    let tmpdir = TempDir::new();
    tmpdir.touch("file");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            let mut cursor = Cursor::builder()
                .contents_first(contents_first)
                .build(tmpdir.join("file"));
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"file "file""#,
            );
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
fn follow_links_broken() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.symlink_file("missing", "root/broken");
    tmpdir.touch("root/z");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .follow_links(true)
                    .contents_first(contents_first);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }
                let mut cursor = builder.build(tmpdir.join("root"));
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "root"
                      error "./root/broken: i/o error for operation: NotFound"
                      file "root/z"
                    "#,
                );
                assert!(cursor.next().is_none());
            }
        }
        for follow_links in [false, true] {
            let mut cursor = Cursor::builder()
                .follow_links(follow_links)
                .max_depth(0)
                .build(tmpdir.join("root/broken"));
            let err = cursor.next().unwrap().unwrap_err();
            assert_eq!(err.path(), Some(tmpdir.join("root/broken").as_path()));
            assert_eq!(err.depth(), 0);
            assert_eq!(err.io_error().unwrap().kind(), std::io::ErrorKind::NotFound);
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
fn follow_links_loop() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/child");
    tmpdir.touch_all(&["root/child/leaf", "root/z"]);
    tmpdir.symlink_dir("root", "root/child/back");
    tmpdir.symlink_dir("root/child", "root/child/self");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .follow_links(true)
                    .contents_first(contents_first)
                    .same_file_system(true)
                    .max_depth(2);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }

                let mut cursor = builder.build(tmpdir.join("root"));
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "root"
                      dir "root/child"
                        dir "root/child/back"
                        error "./root/child/back: file system loop found to ./root"
                        file "root/child/leaf"
                        dir "root/child/self"
                        error "./root/child/self: file system loop found to ./root/child"
                      file "root/z"
                    "#,
                );
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn follow_links_root_ancestor() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.symlink_dir(tmpdir.path(), "root/parent");
    tmpdir.touch("root/z");
    for contents_first in [false, true] {
        let mut cursor = Cursor::builder()
            .follow_links(true)
            .contents_first(contents_first)
            .max_depth(1)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.join("root"));
        if !contents_first {
            assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
            assert_eq!(
                cursor.next().unwrap().unwrap().path(),
                tmpdir.join("root/parent"),
            );
        }
        let err = cursor.next().unwrap().unwrap_err();
        assert_eq!(err.depth(), 1);
        assert_eq!(err.path(), Some(tmpdir.join("root/parent").as_path()));
        assert_eq!(
            err.loop_ancestor(),
            Some(tmpdir.path().canonicalize().unwrap().as_path())
        );
        assert!(err.io_error().is_none());
        if contents_first {
            insta::assert_snapshot!(
                tmpdir.snapshot().sort(false).recursive(&mut cursor),
                @r#"
                  dir "root/parent"
                  file "root/z"
                dir "root"
                "#,
            );
        } else {
            insta::assert_snapshot!(
                tmpdir.snapshot().sort(false).recursive(&mut cursor),
                @r#"  file "root/z""#,
            );
        }
    }
}

#[test]
fn follow_links_depth() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.mkdirp("target/sub");
    tmpdir.touch("target/sub/leaf");
    tmpdir.symlink_dir("target", "root/link");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            let mut cursor = Cursor::builder()
                .follow_links(true)
                .contents_first(contents_first)
                .min_depth(1)
                .max_depth(1)
                .build(tmpdir.join("root"));
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"  dir "root/link""#,
            );
            let mut cursor = Cursor::builder()
                .follow_links(true)
                .contents_first(contents_first)
                .max_depth(0)
                .build(tmpdir.join("root/link"));
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"dir "root/link""#,
            );
        }
    }
}

#[test]
fn follow_links_skip() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.mkdirp("target/sub");
    tmpdir.touch_all(&["target/sub/leaf", "root/z"]);
    tmpdir.symlink_dir("target", "root/a");
    tmpdir.symlink_dir("target", "root/b");
    let mut cursor = Cursor::builder()
        .follow_links(true)
        .sort_by(|a, b| a.path().cmp(b.path()))
        .build(tmpdir.join("root"));
    assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("root/a"));
    assert!(entry.dir_entry().path_is_symlink());
    assert!(entry.dir_entry().file_type().is_dir());
    cursor.skip_current_dir();
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"
          dir "root/b"
            dir "root/b/sub"
              file "root/b/sub/leaf"
          file "root/z"
        "#,
    );
}

#[test]
fn follow_links_cycle() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.symlink_file("root/b", "root/a");
    tmpdir.symlink_file("root/a", "root/b");
    tmpdir.touch("root/z");
    for contents_first in [false, true] {
        let mut cursor = Cursor::builder()
            .follow_links(true)
            .contents_first(contents_first)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.join("root"));
        if !contents_first {
            assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
        }
        let mut error_paths = vec![];
        for _ in 0..2 {
            let err = cursor.next().unwrap().unwrap_err();
            assert_eq!(err.depth(), 1);
            error_paths.push(err.path().unwrap().to_path_buf());
            assert!(err.io_error().is_some());
            assert!(err.loop_ancestor().is_none());
        }
        error_paths.sort_unstable();
        assert_eq!(
            error_paths,
            [tmpdir.join("root/a"), tmpdir.join("root/b")]
        );
        if contents_first {
            insta::assert_snapshot!(
                tmpdir.snapshot().sort(false).recursive(&mut cursor),
                @r#"
                  file "root/z"
                dir "root"
                "#,
            );
        } else {
            insta::assert_snapshot!(
                tmpdir.snapshot().sort(false).recursive(&mut cursor),
                @r#"  file "root/z""#,
            );
        }
    }
}

#[test]
fn follow_links_error_below_min_depth() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.symlink_file("missing", "broken");
    let mut cursor = Cursor::builder()
        .follow_links(true)
        .min_depth(2)
        .max_depth(1)
        .build(tmpdir.path());
    let err = cursor.next().unwrap().unwrap_err();
    assert_eq!(err.depth(), 1);
    assert_eq!(err.path(), Some(tmpdir.join("broken").as_path()));
    assert_eq!(err.io_error().unwrap().kind(), std::io::ErrorKind::NotFound);
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor),
        @"",
    );
}

#[cfg(any(unix, windows))]
#[test]
fn follow_links_after_rename() {
    if !Dir::supports_relative() {
        return;
    }
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/child");
    tmpdir.mkdirp("target");
    tmpdir.touch("target/leaf");
    let dir_target = Path::new("..").join("..").join("target");
    let file_target = dir_target.join("leaf");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&dir_target, tmpdir.join("root/child/dir-link")).unwrap();
        symlink(&file_target, tmpdir.join("root/child/file-link")).unwrap();
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        symlink_dir(&dir_target, tmpdir.join("root/child/dir-link")).unwrap();
        symlink_file(&file_target, tmpdir.join("root/child/file-link"))
            .unwrap();
    }
    let mut cursor =
        Cursor::builder().follow_links(true).build(tmpdir.join("root"));
    assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
    assert_eq!(
        cursor.next().unwrap().unwrap().path(),
        tmpdir.join("root/child")
    );
    std::fs::rename(tmpdir.join("root"), tmpdir.join("moved")).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor),
        @r#"
            dir "root/child/dir-link"
              file "root/child/dir-link/leaf"
            file "root/child/file-link"
        "#,
    );
}

// Regression test for: https://github.com/BurntSushi/walkdir/issues/166
#[test]
#[cfg(target_os = "linux")]
fn follow_links_same_file_system() {
    skip_if_no_symlinks!();
    use std::os::unix::fs::MetadataExt;

    let tmpdir = TempDir::new();
    let Ok(target) = std::fs::metadata("/dev/pts") else {
        eprintln!("skipping test because /dev/pts is unavailable");
        return;
    };
    if target.dev() == std::fs::metadata(tmpdir.path()).unwrap().dev() {
        eprintln!("skipping test because /dev/pts is on the same filesystem");
        return;
    }
    tmpdir.symlink_dir("/dev/pts", "link");
    let mut cursor = Cursor::builder()
        .follow_links(true)
        .same_file_system(true)
        .max_depth(2)
        .build(tmpdir.path());
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor),
        @r#"
        dir "."
          dir "link"
        "#,
    );
}

#[test]
#[cfg(target_os = "linux")]
fn follow_links_same_file_system_filter() {
    use std::os::unix::fs::MetadataExt;

    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    let Ok(target) = std::fs::metadata("/dev/pts") else {
        eprintln!("skipping test because /dev/pts is unavailable");
        return;
    };
    if target.dev() == std::fs::metadata(tmpdir.path()).unwrap().dev() {
        eprintln!("skipping test because /dev/pts is on the same filesystem");
        return;
    }

    tmpdir.symlink_dir("/dev/pts", "a");
    tmpdir.touch("b");
    tmpdir.touch("c");

    let mut cursor = Cursor::builder()
        .follow_links(true)
        .same_file_system(true)
        .max_depth(2)
        .sort_by(|a, b| a.dir_entry().path().cmp(&b.dir_entry().path()))
        .build(tmpdir.path());

    // Skip over the root.
    let ent = cursor.next().unwrap().unwrap();
    assert_eq!(ent.depth(), 0);

    // Since we sorted by file name, the first
    // entry after the root should be the symlink.
    let ent = cursor.next().unwrap().unwrap();
    assert_eq!(ent.dir_entry().path(), tmpdir.path().join("a"));
    assert!(ent.dir_entry().path_is_symlink());

    // Now try to skip the current directory.
    // This should just skip the symlink, but
    // continue traversing `tmpdir.path()`.
    cursor.skip_current_dir();

    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut cursor),
        @r#"
    file "b"
    file "c"
    "#,
    );
}

#[test]
fn contents_first_empty() {
    let tmpdir = TempDir::new();
    let mut cursor =
        Cursor::builder().contents_first(true).build(tmpdir.path());
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"dir ".""#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn contents_first_nested() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child/grandchild");
    tmpdir.touch("child/grandchild/leaf");

    let builder = Cursor::builder().contents_first(true);
    let mut cursor = builder.build(tmpdir.join("child"));
    // Each directory has one child, so the traversal order is deterministic.
    let snapshot =
        tmpdir.snapshot().file_name(true).root_file_name(true).sort(false);
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor),
        @r#"
            file "child/grandchild/leaf" file_name="leaf"
          dir "child/grandchild" file_name="grandchild"
        dir "child" file_name="child"
        "#,
    );
    assert!(cursor.next().is_none());
    assert!(cursor.next().is_none());

    let builder = Cursor::builder().contents_first(false);
    insta::assert_snapshot!(
        snapshot.recursive(&mut builder.build(tmpdir.join("child"))),
        @r#"
        dir "child" file_name="child"
          dir "child/grandchild" file_name="grandchild"
            file "child/grandchild/leaf" file_name="leaf"
        "#,
    );
}

#[test]
fn contents_first_siblings() {
    use std::{collections::HashSet, fs};

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/empty");
    tmpdir.mkdirp("empty");
    tmpdir.touch_all(&["root-file", "a/first", "a/deep/leaf", "b/last"]);

    let builder = Cursor::builder().contents_first(true);
    let mut cursor = builder.build(tmpdir.path());
    let mut seen = HashSet::new();
    while let Some(result) = cursor.next() {
        let entry = result.unwrap();
        if let Some(parent) = entry.parent() {
            let metadata = parent
                .symlink_metadata(entry.dir_entry().file_name())
                .unwrap();
            assert_eq!(
                metadata.is_dir(),
                entry.dir_entry().file_type().is_dir()
            );
        } else {
            assert_eq!(entry.depth(), 0);
        }
        if entry.dir_entry().file_type().is_dir() {
            // Sibling order is unspecified, but every child must be visited
            // before its directory.
            for child in fs::read_dir(entry.path()).unwrap() {
                assert!(seen.contains(&child.unwrap().path()));
            }
        }
        assert!(seen.insert(entry.path().to_path_buf()));
    }
    assert!(cursor.next().is_none());

    let builder = Cursor::builder().contents_first(true);
    insta::assert_snapshot!(
        tmpdir.snapshot().recursive(&mut builder.build(tmpdir.path())),
        @r#"
        dir "."
          dir "a"
            dir "a/deep"
              file "a/deep/leaf"
            file "a/first"
          dir "b"
            dir "b/empty"
            file "b/last"
          dir "empty"
          file "root-file"
        "#,
    );
}

#[test]
fn sorting() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("b");
    tmpdir.mkdirp("a/empty");
    tmpdir.touch_all(&["z", "c", "a/z", "a/b", "b/z", "b/a"]);

    let root = tmpdir.path().to_path_buf();
    let mut cursor = Cursor::builder()
        .sort_by(move |a, b| {
            assert_eq!(a.depth(), b.depth());
            assert_eq!(a.path().parent(), b.path().parent());
            for entry in [a, b] {
                let relative = entry.path().strip_prefix(&root).unwrap();
                assert_eq!(entry.depth(), relative.components().count(),);
                assert_eq!(
                    entry.path().file_name().unwrap(),
                    entry.dir_entry().file_name(),
                );
                let metadata = entry
                    .parent()
                    .unwrap()
                    .symlink_metadata(entry.dir_entry().file_name())
                    .unwrap();
                assert_eq!(
                    metadata.is_dir(),
                    entry.dir_entry().file_type().is_dir(),
                );
            }
            a.path().cmp(b.path())
        })
        .build(tmpdir.path());
    let snapshot = tmpdir.snapshot().sort(false);
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor),
        @r#"
        dir "."
          dir "a"
            file "a/b"
            dir "a/empty"
            file "a/z"
          dir "b"
            file "b/a"
            file "b/z"
          file "c"
          file "z"
        "#,
    );
    assert!(cursor.next().is_none());

    let mut reverse = Cursor::builder()
        .sort_by(|a, b| b.path().cmp(a.path()))
        .build(tmpdir.path());
    insta::assert_snapshot!(
        snapshot.recursive(&mut reverse),
        @r#"
        dir "."
          file "z"
          file "c"
          dir "b"
            file "b/z"
            file "b/a"
          dir "a"
            file "a/z"
            dir "a/empty"
            file "a/b"
        "#,
    );
    assert!(reverse.next().is_none());

    let mut contents_first = Cursor::builder()
        .sort_by(|a, b| b.path().cmp(a.path()))
        .contents_first(true)
        .build(tmpdir.path());
    insta::assert_snapshot!(
        snapshot.recursive(&mut contents_first),
        @r#"
          file "z"
          file "c"
            file "b/z"
            file "b/a"
          dir "b"
            file "a/z"
            dir "a/empty"
            file "a/b"
          dir "a"
        dir "."
        "#,
    );
    assert!(contents_first.next().is_none());
}

#[test]
fn sorting_by_metadata() {
    use std::{collections::HashMap, fs};

    let tmpdir = TempDir::new();
    for (name, contents) in [("a", "aaa"), ("b", "b"), ("c", "cc"), ("d", "d")]
    {
        fs::write(tmpdir.join(name), contents).unwrap();
    }
    let mut lengths = HashMap::new();
    let mut cursor = Cursor::builder()
        .sort_by(move |a, b| {
            let mut len = |entry: &crate::cursor::CursorEntry<'_>| {
                *lengths.entry(entry.path().to_path_buf()).or_insert_with(
                    || {
                        entry
                            .parent()
                            .unwrap()
                            .metadata(entry.dir_entry().file_name())
                            .unwrap()
                            .len()
                    },
                )
            };
            len(a).cmp(&len(b)).then_with(|| a.path().cmp(b.path()))
        })
        .build(tmpdir.path());
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"
        dir "."
          file "b"
          file "d"
          file "c"
          file "a"
        "#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn sorting_followed_links() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root");
    tmpdir.mkdirp("target");
    tmpdir.touch("root/a-file");
    std::fs::write(tmpdir.join("target/leaf"), b"target").unwrap();
    tmpdir.symlink_file("target/leaf", "root/b-link");
    tmpdir.symlink_dir("target", "root/z-dir");

    insta::allow_duplicates! {
        for max_open in [1, usize::MAX] {
            let mut cursor = Cursor::builder()
                .follow_links(true)
                .max_open(max_open)
                .sort_by(|a, b| {
                    for entry in [a, b] {
                        let name = entry.dir_entry().file_name();
                        let metadata = entry.metadata().unwrap();
                        assert_eq!(metadata.is_dir(), entry.dir_entry().file_type().is_dir());
                        if name == "b-link" {
                            assert!(entry.dir_entry().path_is_symlink());
                            assert_eq!(metadata.len(), 6);
                        }
                        if name == "z-dir" {
                            assert!(entry.dir_entry().path_is_symlink());
                            assert!(metadata.is_dir());
                        }
                    }
                    b.dir_entry().file_type().is_dir()
                        .cmp(&a.dir_entry().file_type().is_dir())
                        .then_with(|| a.path().cmp(b.path()))
                })
                .build(tmpdir.join("root"));
            insta::assert_snapshot!(
                tmpdir.snapshot().sort(false).recursive(&mut cursor),
                @r#"
                dir "root"
                  dir "root/z-dir"
                    file "root/z-dir/leaf"
                  file "root/a-file"
                  file "root/b-link"
                "#,
            );
        }
    }
}

#[test]
fn sorting_empty() {
    let tmpdir = TempDir::new();
    let mut cursor = Cursor::builder()
        .sort_by(|_, _| panic!("empty directories have no entries to compare"))
        .build(tmpdir.path());
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"dir ".""#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn max_open() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/deep/leaf", "a/z", "b/leaf", "z"]);

    insta::allow_duplicates! {
        for max_open in [0, 1, 2, 3, usize::MAX] {
            for contents_first in [false, true] {
                for sorted in [false, true] {
                    let mut builder = Cursor::builder()
                        .max_open(max_open)
                        .contents_first(contents_first)
                        .same_file_system(SUPPORTS_SAME_FILE_SYSTEM);
                    if sorted {
                        builder = builder.sort_by(|a, b| {
                            assert!(a.parent().is_some());
                            assert!(b.parent().is_some());
                            a.path().cmp(b.path())
                        });
                    }

                    let mut cursor = builder.build(tmpdir.path());
                    insta::assert_snapshot!(
                        tmpdir.snapshot().recursive(&mut cursor),
                        @r#"
                        dir "."
                          dir "a"
                            dir "a/deep"
                              file "a/deep/leaf"
                            file "a/z"
                          dir "b"
                            file "b/leaf"
                          file "z"
                        "#,
                    );
                    assert!(cursor.next().is_none());
                }
            }
        }
    }
}

#[test]
fn max_open_parent() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/deep/leaf", "a/z", "b/leaf", "z"]);

    insta::allow_duplicates! {
        for max_open in [0, 1] {
            for contents_first in [false, true] {
                let mut cursor = Cursor::builder()
                    .max_open(max_open)
                    .contents_first(contents_first)
                    .sort_by(|a, b| a.path().cmp(b.path()))
                    .build(tmpdir.path());
                let snapshot = tmpdir.snapshot().parent(true).sort(false);

                if contents_first {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                              file "a/deep/leaf" parent=true
                            dir "a/deep" parent=false
                            file "a/z" parent=false
                          dir "a" parent=false
                            file "b/leaf" parent=true
                          dir "b" parent=false
                          file "z" parent=false
                        dir "." parent=false
                        "#,
                    );
                } else {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                        dir "." parent=false
                          dir "a" parent=true
                            dir "a/deep" parent=true
                              file "a/deep/leaf" parent=true
                            file "a/z" parent=false
                          dir "b" parent=false
                            file "b/leaf" parent=true
                          file "z" parent=false
                        "#,
                    );
                }
            }
        }
    }
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "same-file does not support WASI")]
fn max_open_follow_links_parent() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.touch("a/deep/leaf");

    // There is only one child at each level, so the order is deterministic.
    insta::allow_duplicates! {
        for max_open in [0, 1, 2, 3, 4, 5] {
            for builder in [
                Cursor::builder().max_open(max_open).follow_links(true),
                Cursor::builder().follow_links(true).max_open(max_open),
            ] {
                let mut cursor = builder
                    .contents_first(true)
                    .build(tmpdir.path());
                let snapshot = tmpdir.snapshot().parent(true).sort(false);
                if max_open < 4 {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                              file "a/deep/leaf" parent=true
                            dir "a/deep" parent=false
                          dir "a" parent=false
                        dir "." parent=false
                        "#,
                    );
                } else {
                    insta::assert_snapshot!(
                        snapshot.recursive(&mut cursor),
                        @r#"
                              file "a/deep/leaf" parent=true
                            dir "a/deep" parent=true
                          dir "a" parent=false
                        dir "." parent=false
                        "#,
                    );
                }
            }
        }
    }
}

#[test]
fn max_open_follow_links() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/child/deep");
    tmpdir.mkdirp("target");
    tmpdir.touch_all(&["target/leaf", "root/child/deep/leaf", "root/z"]);
    tmpdir.symlink_dir("target", "root/alias");
    tmpdir.symlink_dir("root", "root/child/deep/back");
    tmpdir.symlink_dir("root/child/deep", "root/child/deep/self");
    tmpdir.symlink_file("target/leaf", "root/child/deep/file-link");

    insta::allow_duplicates! {
        for max_open in [1, 2, usize::MAX] {
            for contents_first in [false, true] {
                for sorted in [false, true] {
                    let mut builder = Cursor::builder()
                        .max_open(max_open)
                        .follow_links(true)
                        .contents_first(contents_first)
                        .same_file_system(true)
                        .max_depth(3);
                    if sorted {
                        builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                    }

                    let mut cursor = builder.build(tmpdir.join("root"));
                    insta::assert_snapshot!(
                        tmpdir.snapshot().recursive(&mut cursor),
                        @r#"
                        dir "root"
                          dir "root/alias"
                            file "root/alias/leaf"
                          dir "root/child"
                            dir "root/child/deep"
                              dir "root/child/deep/back"
                              error "./root/child/deep/back: file system loop found to ./root"
                              file "root/child/deep/file-link"
                              file "root/child/deep/leaf"
                              dir "root/child/deep/self"
                              error "./root/child/deep/self: file system loop found to ./root/child/deep"
                          file "root/z"
                        "#,
                    );
                    assert!(cursor.next().is_none());
                }
            }
        }
    }
}

#[test]
fn max_open_depth() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep/hidden");
    tmpdir.touch_all(&["a/file", "a/deep/hidden/leaf", "z"]);

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            let mut cursor = Cursor::builder()
                .max_open(1)
                .min_depth(2)
                .max_depth(2)
                .contents_first(contents_first)
                .sort_by(|a, b| a.path().cmp(b.path()))
                .build(tmpdir.path());
            insta::assert_snapshot!(
                tmpdir.snapshot().parent(true).sort(false).recursive(&mut cursor),
                @r#"
                    dir "a/deep" parent=true
                    file "a/file" parent=true
                "#,
            );
        }
    }
}

#[test]
fn max_open_skip() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/deep/leaf", "a/z", "a/zz", "b/leaf", "z"]);

    for contents_first in [false, true] {
        let mut cursor = Cursor::builder()
            .max_open(1)
            .contents_first(contents_first)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.path());

        // Advance to a file whose parent stream has already been closed.
        loop {
            let entry = cursor.next().unwrap().unwrap();
            if entry.path() == tmpdir.join("a/z") {
                assert!(entry.parent().is_none());
                break;
            }
        }
        cursor.skip_current_dir();

        let snapshot = tmpdir.snapshot().parent(true).sort(false);
        if contents_first {
            insta::assert_snapshot!(
                snapshot.recursive(&mut cursor),
                @r#"
                  dir "a" parent=false
                    file "b/leaf" parent=true
                  dir "b" parent=false
                  file "z" parent=false
                dir "." parent=false
                "#,
            );
        } else {
            insta::assert_snapshot!(
                snapshot.recursive(&mut cursor),
                @r#"
                  dir "b" parent=false
                    file "b/leaf" parent=true
                  file "z" parent=false
                "#,
            );
        }
    }
}

#[test]
fn max_open_after_rename() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/a");
    tmpdir.mkdirp("root/b");
    tmpdir.touch_all(&["root/a/leaf", "root/b/leaf", "root/z"]);

    let mut cursor = Cursor::builder()
        .max_open(1)
        .sort_by(|a, b| a.path().cmp(b.path()))
        .build(tmpdir.join("root"));
    assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);

    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("root/a"));
    assert!(entry.parent().is_some());

    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("root/a/leaf"));
    assert!(entry.parent().is_some());
    assert!(entry.metadata().unwrap().is_file());

    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("root/b"));
    assert!(entry.parent().is_none());
    // Wait until root/a is closed so Windows allows renaming root.
    std::fs::rename(tmpdir.join("root"), tmpdir.join("moved")).unwrap();
    let err = cursor.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(tmpdir.join("root/b").as_path()));
    assert_eq!(err.depth(), 1);
    assert_eq!(err.io_error().unwrap().kind(), std::io::ErrorKind::NotFound);

    // The closed root's remaining file is still buffered, but metadata now
    // needs the stale full path and fails.
    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("root/z"));
    assert!(entry.parent().is_none());
    assert_eq!(
        entry.metadata().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    insta::assert_snapshot!(tmpdir.snapshot().recursive(&mut cursor), @"");
}

#[test]
fn max_open_metadata() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("root/a");
    tmpdir.touch("root/a/leaf");
    std::fs::write(tmpdir.join("target"), b"contents").unwrap();
    tmpdir.symlink_file("target", "root/z");

    for contents_first in [false, true] {
        let mut cursor = Cursor::builder()
            .max_open(1)
            .follow_links(true)
            .contents_first(contents_first)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.join("root"));

        loop {
            let entry = cursor.next().unwrap().unwrap();
            if entry.path() == tmpdir.join("root/z") {
                assert!(entry.parent().is_none());
                assert!(entry.dir_entry().path_is_symlink());
                assert!(entry.dir_entry().file_type().is_file());
                let metadata = entry.metadata().unwrap();
                assert!(metadata.is_file());
                assert_eq!(metadata.len(), 8);
                break;
            }
        }

        if contents_first {
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"dir "root""#,
            );
        } else {
            insta::assert_snapshot!(tmpdir.snapshot().recursive(&mut cursor), @"");
        }
    }
}

#[test]
#[cfg(target_os = "linux")]
fn max_open_file_descriptors() {
    use std::{fs::File, os::fd::AsRawFd, process::Command};

    const CASE: &str = "WALKDIR_TEST_MAX_OPEN";

    let Ok(case) = std::env::var(CASE) else {
        // Isolate the descriptor limit from other tests running in parallel.
        for count in [0, 1, 2, 3, 4, 5, 10] {
            for follow_links in [false, true] {
                let output = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "tests::recursive::max_open_file_descriptors",
                        "--nocapture",
                    ])
                    .env(CASE, format!("{count}:{follow_links}"))
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{count}:{follow_links}\n{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr),
                );
            }
        }
        return;
    };

    let (count, follow_links) = case.split_once(':').unwrap();
    let count = count.parse::<usize>().unwrap();
    let follow_links = follow_links.parse::<bool>().unwrap();
    let budget = if follow_links { count.max(2) + 1 } else { count.max(1) };

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/b/c/d/e");
    tmpdir.touch_all(&["a/b/c/d/e/leaf", "a/b/z", "a/z", "z"]);
    tmpdir.symlink_dir(tmpdir.path(), "a/b/c/d/e/back");

    let highest = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .parse::<i32>()
                .unwrap()
        })
        .max()
        .unwrap();

    let mut fillers = vec![];
    let highest = loop {
        let file = File::open("/dev/null").unwrap();
        let fd = file.as_raw_fd();
        fillers.push(file);
        if fd > highest {
            break fd;
        }
    };

    let mut original = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: original points to writable storage for the limit.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut original) },
        0
    );
    struct RestoreLimit(libc::rlimit);
    impl Drop for RestoreLimit {
        fn drop(&mut self) {
            // SAFETY: Restore the original soft limit without changing the
            // hard limit. This only affects this test's subprocess.
            assert_eq!(
                unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &self.0) },
                0
            );
        }
    }
    let _restore = RestoreLimit(original);

    let limit = libc::rlimit {
        rlim_cur: (highest as usize + 1 + budget) as libc::rlim_t,
        rlim_max: original.rlim_max,
    };
    // SAFETY: limit is initialized and only reduces this process's soft limit.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);

    for sorted in [false, true] {
        for contents_first in [false, true] {
            for builder in [
                Cursor::builder().max_open(count).follow_links(follow_links),
                Cursor::builder().follow_links(follow_links).max_open(count),
                Cursor::builder()
                    .follow_links(!follow_links)
                    .max_open(count)
                    .follow_links(follow_links),
            ] {
                let mut builder = builder
                    .contents_first(contents_first)
                    .same_file_system(true);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }
                let mut cursor = builder.build(tmpdir.path());
                let (mut entries, mut loops) = (0, 0);
                while let Some(result) = cursor.next() {
                    match result {
                        Ok(_) => entries += 1,
                        Err(err) => {
                            assert!(err.loop_ancestor().is_some(), "{err:?}");
                            loops += 1;
                        }
                    }
                }
                assert_eq!(entries, 11);
                assert_eq!(loops, if follow_links { 1 } else { 0 });
            }
        }
    }
}

#[test]
fn skip_current_dir_root() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child/deep");
    tmpdir.touch_all(&["root-file", "child/deep/leaf"]);
    insta::allow_duplicates! {
        for sorted in [false, true] {
            let mut builder = Cursor::builder();
            if sorted {
                builder = builder.sort_by(|_, _| {
                    panic!("skipped directory must not be sorted")
                });
            }
            let mut cursor = builder.build(tmpdir.path());
            // Does nothing, sincee `next` hasn't been called yet.
            cursor.skip_current_dir();
            let root = cursor.next().unwrap().unwrap();
            assert_eq!(root.path(), tmpdir.path());
            assert_eq!(root.depth(), 0);
            // Skips the root directory.
            cursor.skip_current_dir();
            // Calling again is a no-op.
            cursor.skip_current_dir();
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @"",
            );
            // Calling yet again is a no-op.
            cursor.skip_current_dir();
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
fn skip_current_dir_nested() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/deep");
    tmpdir.touch_all(&["a/hidden", "a/deep/hidden", "b/deep/leaf", "tail"]);
    let skipped = tmpdir.join("a");
    let mut cursor = Cursor::builder()
        .same_file_system(SUPPORTS_SAME_FILE_SYSTEM)
        .sort_by(move |a, b| {
            assert_ne!(a.path().parent(), Some(skipped.as_path()));
            assert_ne!(b.path().parent(), Some(skipped.as_path()));
            a.path().cmp(b.path())
        })
        .build(tmpdir.path());
    assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), tmpdir.join("a"));
    assert_eq!(entry.depth(), 1);
    cursor.skip_current_dir();
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"
          dir "b"
            dir "b/deep"
              file "b/deep/leaf"
          file "tail"
        "#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn skip_hidden_entries() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp(".hidden-dir");
    tmpdir.mkdirp("visible-dir");
    tmpdir.touch_all(&[
        ".hidden-dir/visible-file",
        "visible-dir/.hidden-file",
        "visible-dir/visible-file",
    ]);

    // Visit the hidden file first to check that its sibling is still yielded.
    let mut cursor = Cursor::builder()
        .sort_by(|a, b| {
            a.dir_entry().file_name().cmp(b.dir_entry().file_name())
        })
        .build(tmpdir.path());
    let mut visible = vec![];
    while let Some(result) = cursor.next() {
        let entry = result.unwrap().into_dir_entry();
        if entry.is_hidden() {
            if entry.file_type().is_dir() {
                cursor.skip_current_dir();
            }
            continue;
        }
        visible.push(entry.path().to_path_buf());
    }
    assert_eq!(
        visible,
        [
            tmpdir.path().to_path_buf(),
            tmpdir.join("visible-dir"),
            tmpdir.join("visible-dir/visible-file"),
        ],
    );
}

#[test]
fn skip_current_dir_after_file() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch_all(&["child/z", "child/a", "child/m"]);
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .contents_first(contents_first)
                    .min_depth(0)
                    .same_file_system(SUPPORTS_SAME_FILE_SYSTEM);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }
                let mut cursor = builder.build(tmpdir.path());
                if !contents_first {
                    assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
                    let entry = cursor.next().unwrap().unwrap();
                    assert_eq!(entry.path(), tmpdir.join("child"));
                    assert_eq!(entry.depth(), 1);
                }
                // There is only one directory at each level. Its first
                // file can have any name, independent of sibling order.
                let entry = cursor.next().unwrap().unwrap();
                assert!(entry.dir_entry().file_type().is_file());
                assert_eq!(entry.depth(), 2);
                assert_eq!(entry.path().parent(), Some(tmpdir.join("child").as_path()));
                cursor.skip_current_dir();
                if contents_first {
                    insta::assert_snapshot!(
                        tmpdir.snapshot().sort(false).recursive(&mut cursor),
                        @r#"
                          dir "child"
                        dir "."
                        "#,
                    );
                } else {
                    insta::assert_snapshot!(
                        tmpdir.snapshot().recursive(&mut cursor),
                        @"",
                    );
                }
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn skip_current_dir_after_file_min_depth() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch_all(&["child/z", "child/a", "child/m"]);
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .contents_first(contents_first)
                    .min_depth(2)
                    .same_file_system(SUPPORTS_SAME_FILE_SYSTEM);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }
                let mut cursor = builder.build(tmpdir.path());
                // There is only one directory at each level. Its first
                // file can have any name, independent of sibling order.
                let entry = cursor.next().unwrap().unwrap();
                assert!(entry.dir_entry().file_type().is_file());
                assert_eq!(entry.depth(), 2);
                assert_eq!(entry.path().parent(), Some(tmpdir.join("child").as_path()));
                cursor.skip_current_dir();
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @"",
                );
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn skip_current_dir_after_completed_directory() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/leaf", "b/leaf", "tail"]);
    let mut cursor = Cursor::builder()
        .contents_first(true)
        .sort_by(|a, b| a.path().cmp(b.path()))
        .build(tmpdir.path());
    assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.join("a/leaf"));
    assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.join("a"));
    cursor.skip_current_dir();
    insta::assert_snapshot!(
        tmpdir.snapshot().sort(false).recursive(&mut cursor),
        @r#"
            file "b/leaf"
          dir "b"
          file "tail"
        dir "."
        "#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn skip_current_dir_at_max_depth() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/hidden", "b/hidden"]);
    for contents_first in [false, true] {
        let mut cursor = Cursor::builder()
            .contents_first(contents_first)
            .max_depth(1)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.path());
        if !contents_first {
            assert_eq!(cursor.next().unwrap().unwrap().depth(), 0);
        }
        assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.join("a"));
        cursor.skip_current_dir();
        cursor.skip_current_dir();
        assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.join("b"));
        if contents_first {
            assert_eq!(cursor.next().unwrap().unwrap().path(), tmpdir.path());
        }
        assert!(cursor.next().is_none());
    }
}

#[test]
fn min_depth() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/empty");
    tmpdir.touch_all(&["root-file", "a/leaf", "a/deep/leaf", "b/leaf"]);

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                for same_file_system in [false, true] {
                    if same_file_system && !SUPPORTS_SAME_FILE_SYSTEM {
                        continue;
                    }
                    let mut builder = Cursor::builder()
                        .min_depth(2)
                        .contents_first(contents_first)
                        .same_file_system(same_file_system);
                    if sorted {
                        builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                    }
                    let mut cursor = builder.build(tmpdir.path());
                    insta::assert_snapshot!(
                        tmpdir.snapshot().recursive(&mut cursor),
                        @r#"
                            dir "a/deep"
                              file "a/deep/leaf"
                            file "a/leaf"
                            dir "b/empty"
                            file "b/leaf"
                        "#,
                    );
                    assert!(cursor.next().is_none());
                }
            }
        }
    }
}

#[test]
fn max_depth() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/empty");
    tmpdir.touch_all(&["root-file", "a/leaf", "a/deep/leaf", "b/leaf"]);

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .max_depth(1)
                    .contents_first(contents_first)
                    .same_file_system(SUPPORTS_SAME_FILE_SYSTEM);
                if sorted {
                    builder = builder.sort_by(|a, b| {
                        assert_eq!(a.depth(), 1);
                        assert_eq!(b.depth(), 1);
                        a.path().cmp(b.path())
                    });
                }
                let mut cursor = builder.build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "."
                      dir "a"
                      dir "b"
                      file "root-file"
                    "#,
                );
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn depth_range() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/deep");
    tmpdir.mkdirp("b/empty");
    tmpdir.touch_all(&["root-file", "a/leaf", "a/deep/leaf", "b/leaf"]);
    let snapshot = tmpdir.snapshot().sort(false);
    let builder = || Cursor::builder().sort_by(|a, b| a.path().cmp(b.path()));
    let mut cursor = builder().min_depth(1).max_depth(2).build(tmpdir.path());
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor),
        @r#"
          dir "a"
            dir "a/deep"
            file "a/leaf"
          dir "b"
            dir "b/empty"
            file "b/leaf"
          file "root-file"
        "#,
    );
    assert!(cursor.next().is_none());

    let mut cursor = builder()
        .contents_first(true)
        .min_depth(1)
        .max_depth(2)
        .build(tmpdir.path());
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor),
        @r#"
            dir "a/deep"
            file "a/leaf"
          dir "a"
            dir "b/empty"
            file "b/leaf"
          dir "b"
          file "root-file"
        "#,
    );
    assert!(cursor.next().is_none());

    let mut cursor = builder()
        .contents_first(true)
        .min_depth(2)
        .max_depth(2)
        .build(tmpdir.path());
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor),
        @r#"
            dir "a/deep"
            file "a/leaf"
            dir "b/empty"
            file "b/leaf"
        "#,
    );
    assert!(cursor.next().is_none());
}

#[test]
fn max_depth_zero() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch("child/leaf");
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            let mut cursor = Cursor::builder()
                .max_depth(0)
                .contents_first(contents_first)
                .same_file_system(true)
                .sort_by(|_, _| panic!("root-only traversal must not sort children"))
                .build(tmpdir.path());
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"dir ".""#,
            );
            assert!(cursor.next().is_none());
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
fn depth_range_empty() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch_all(&["root-file", "child/leaf"]);
    insta::allow_duplicates! {
        for (min, max) in [(3, 1), (1, 0), (usize::MAX, usize::MAX)] {
            for contents_first in [false, true] {
                let mut cursor = Cursor::builder()
                    .max_depth(max)
                    .min_depth(min)
                    .contents_first(contents_first)
                    .sort_by(|a, b| a.path().cmp(b.path()))
                    .build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @"",
                );
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[cfg(any(unix, windows, all(target_os = "wasi", target_env = "p1")))]
#[test]
fn same_file_system() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a/empty");
    tmpdir.mkdirp("b");
    tmpdir.touch_all(&["a/leaf", "b/leaf", "root-file"]);

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let mut builder = Cursor::builder()
                    .same_file_system(true)
                    .contents_first(contents_first);
                if sorted {
                    builder = builder.sort_by(|a, b| a.path().cmp(b.path()));
                }
                let mut cursor = builder.build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "."
                      dir "a"
                        dir "a/empty"
                        file "a/leaf"
                      dir "b"
                        file "b/leaf"
                      file "root-file"
                    "#,
                );
                assert!(cursor.next().is_none());
            }
        }
    }
}

#[test]
fn same_file_system_after_rename() {
    if !Dir::supports_relative() {
        return;
    }
    for same_file_system in [false, true] {
        if same_file_system && !SUPPORTS_SAME_FILE_SYSTEM {
            continue;
        }
        #[cfg(windows)]
        if same_file_system && crate::tests::util::is_wine() {
            // Wine can report volume serial 0 for a handle opened relative
            // to a directory whose ancestor was renamed. Native Windows
            // still exercises the filesystem check below.
            eprintln!("skipping filesystem check after rename under Wine");
            continue;
        }
        let tmpdir = TempDir::new();
        tmpdir.mkdirp("root/child");
        tmpdir.touch("root/child/leaf");

        let mut cursor = Cursor::builder()
            .same_file_system(same_file_system)
            .build(tmpdir.join("root"));
        let root = cursor.next().unwrap().unwrap();
        assert_eq!(root.depth(), 0);
        assert_eq!(
            cursor.next().unwrap().unwrap().path(),
            tmpdir.join("root/child"),
        );

        std::fs::rename(tmpdir.join("root"), tmpdir.join("moved")).unwrap();
        let leaf = cursor.next().unwrap().unwrap();
        assert_eq!(leaf.path(), tmpdir.join("root/child/leaf"));
        assert!(leaf.metadata().unwrap().is_file());
        assert!(cursor.next().is_none());
    }
}

#[test]
#[cfg(target_os = "linux")]
fn same_file_system_boundary() {
    use std::{fs, os::unix::fs::MetadataExt, path::Path};

    let (Ok(root), Ok(boundary), Ok(_), Ok(_)) = (
        fs::metadata("/dev"),
        fs::metadata("/dev/pts"),
        fs::metadata("/dev/pts/ptmx"),
        fs::metadata("/dev/null"),
    ) else {
        eprintln!("skipping test because /dev/pts is unavailable");
        return;
    };
    if root.dev() == boundary.dev() {
        eprintln!("skipping test because /dev/pts is on the same filesystem");
        return;
    }
    let priority = |entry: &crate::cursor::CursorEntry<'_>| {
        if entry.path() == Path::new("/dev/pts") {
            0
        } else if entry.path() == Path::new("/dev/null") {
            1
        } else {
            2
        }
    };
    // Visit the boundary and then a file, without walking unrelated /dev
    // directories whose contents depend on the host.
    for (contents_first, skip) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let mut cursor = Cursor::builder()
            .same_file_system(true)
            .contents_first(contents_first)
            .sort_by(move |a, b| {
                priority(a)
                    .cmp(&priority(b))
                    .then_with(|| a.path().cmp(b.path()))
            })
            .build("/dev");
        if !contents_first {
            assert_eq!(
                cursor.next().unwrap().unwrap().path(),
                Path::new("/dev"),
            );
        }
        let entry = cursor.next().unwrap().unwrap();
        assert_eq!(entry.path(), Path::new("/dev/pts"));
        assert_eq!(entry.depth(), 1);
        assert!(entry.dir_entry().file_type().is_dir());
        assert!(entry.parent().unwrap().metadata("pts").unwrap().is_dir());
        if skip {
            cursor.skip_current_dir();
            cursor.skip_current_dir();
        }
        let entry = cursor.next().unwrap().unwrap();
        assert_eq!(entry.path(), Path::new("/dev/null"));
        assert_eq!(entry.depth(), 1);
    }

    let mut cursor = Cursor::builder()
        .same_file_system(false)
        .sort_by(move |a, b| {
            priority(a).cmp(&priority(b)).then_with(|| a.path().cmp(b.path()))
        })
        .build("/dev");
    assert_eq!(cursor.next().unwrap().unwrap().path(), Path::new("/dev"));
    assert_eq!(cursor.next().unwrap().unwrap().path(), Path::new("/dev/pts"));
    let entry = cursor.next().unwrap().unwrap();
    assert!(entry.path().starts_with("/dev/pts"));
    assert_eq!(entry.depth(), 2);
}

#[test]
#[cfg_attr(target_os = "wasi", ignore = "WASI cannot change permissions")]
fn snapshot_fields() {
    use std::fs;

    struct RestorePermissions {
        path: PathBuf,
        permissions: fs::Permissions,
    }

    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            fs::set_permissions(&self.path, self.permissions.clone()).unwrap();
        }
    }

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("a");
    tmpdir.touch_all(&["a/readonly", "a/writable"]);
    let path = tmpdir.join("a/readonly");
    let permissions = fs::symlink_metadata(&path).unwrap().permissions();
    let _restore = RestorePermissions {
        path: path.clone(),
        permissions: permissions.clone(),
    };
    let mut permissions = permissions;
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();

    let snapshot = tmpdir.snapshot().readonly(true).file_name(true);
    insta::assert_snapshot!(
        snapshot.recursive(&mut cursor(tmpdir.path())),
        @r#"
    dir "." readonly=false
      dir "a" file_name="a" readonly=false
        file "a/readonly" file_name="readonly" readonly=true
        file "a/writable" file_name="writable" readonly=false
    "#,
    );
    insta::assert_snapshot!(
        snapshot.non_recursive(crate::cursor::Dir::open(tmpdir.join("a")).unwrap()),
        @r#"
    file "readonly" readonly=true
    file "writable" readonly=false
    "#,
    );
}

#[test]
fn missing_root_path() {
    let tmpdir = TempDir::new();
    let root = tmpdir.join("missing");
    let mut walk = cursor(&root);
    let err = walk.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(root.as_path()));
    assert_eq!(err.depth(), 0);
    assert_eq!(err.io_error().unwrap().kind(), std::io::ErrorKind::NotFound);
    assert!(walk.next().is_none());
    insta::allow_duplicates! {
        for contents_first in [false, true] {
            let mut cursor =
                Cursor::builder()
                    .contents_first(contents_first)
                    .min_depth(1)
                    .max_depth(0)
                    .same_file_system(true)
                    .sort_by(|_, _| panic!("missing directory cannot be sorted"))
                    .build(&root);
            insta::assert_snapshot!(
                tmpdir.snapshot().recursive(&mut cursor),
                @r#"error "./missing: i/o error for operation: NotFound""#,
            );
            assert!(cursor.next().is_none());
        }
    }
}

#[test]
#[cfg(unix)]
fn paths_after_failed_descent() {
    use std::{fs, os::unix::fs::PermissionsExt};

    struct RestorePermissions {
        path: PathBuf,
        permissions: fs::Permissions,
    }

    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            fs::set_permissions(&self.path, self.permissions.clone()).unwrap();
        }
    }

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("blocked");
    tmpdir.touch_all(&["a", "z"]);
    let blocked = tmpdir.join("blocked");
    let _restore = RestorePermissions {
        path: blocked.clone(),
        permissions: fs::metadata(&blocked).unwrap().permissions(),
    };
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0)).unwrap();
    if crate::cursor::Dir::open(&blocked).is_ok() {
        // Some users can open the directory despite its permissions.
        return;
    }
    let entries = crate::WalkDir::new(tmpdir.path())
        .into_iter()
        .filter_entry(|entry| entry.file_name() != "blocked")
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(entries.len(), 3);

    let mut cursor = Cursor::builder().contents_first(true).build(&blocked);
    let err = cursor.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(blocked.as_path()));
    assert_eq!(err.depth(), 0);
    let entry = cursor.next().unwrap().unwrap();
    assert_eq!(entry.path(), blocked);
    assert_eq!(entry.depth(), 0);
    assert!(entry.dir_entry().file_type().is_dir());
    assert!(cursor.next().is_none());

    insta::allow_duplicates! {
        for contents_first in [false, true] {
            for sorted in [false, true] {
                let builder = || {
                    let builder = Cursor::builder()
                        .contents_first(contents_first)
                        .same_file_system(true);
                    if sorted {
                        builder.sort_by(|a, b| a.path().cmp(b.path()))
                    } else {
                        builder
                    }
                };
                let mut cursor = builder().build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "."
                      file "a"
                      dir "blocked"
                      error "./blocked: i/o error for operation: PermissionDenied"
                      file "z"
                    "#,
                );
                assert!(cursor.next().is_none());

                let mut cursor = builder().max_depth(1).build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"
                    dir "."
                      file "a"
                      dir "blocked"
                      file "z"
                    "#,
                );
                assert!(cursor.next().is_none());

                let mut cursor = builder().min_depth(2).build(tmpdir.path());
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"  error "./blocked: i/o error for operation: PermissionDenied""#,
                );
                assert!(cursor.next().is_none());

                let mut cursor = builder().max_depth(0).build(&blocked);
                insta::assert_snapshot!(
                    tmpdir.snapshot().recursive(&mut cursor),
                    @r#"dir "blocked""#,
                );
                assert!(cursor.next().is_none());
            }

            let mut cursor = Cursor::builder()
                .contents_first(contents_first)
                .sort_by(|a, b| a.path().cmp(b.path()))
                .build(tmpdir.path());
            loop {
                match cursor.next() {
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        assert_eq!(err.path(), Some(blocked.as_path()));
                        break;
                    }
                    None => panic!("expected a failed descent"),
                }
            }
            cursor.skip_current_dir();
            if contents_first {
                cursor.skip_current_dir();
                let entry = cursor.next().unwrap().unwrap();
                assert_eq!(entry.path(), blocked);
                assert!(entry.dir_entry().file_type().is_dir());
                cursor.skip_current_dir();
                insta::assert_snapshot!(
                    tmpdir.snapshot().sort(false).recursive(&mut cursor),
                    @r#"
                      file "z"
                    dir "."
                    "#,
                );
            }
            assert!(cursor.next().is_none());
        }
    }
}

fn cursor(path: impl Into<PathBuf>) -> Cursor {
    Cursor::new(path)
}
