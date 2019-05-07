use crate::{DirEntry, Error, WalkDir, tests::util::TempDir};

use super::doctest_helper::{output_tree, setup_tree};

#[test]
fn iterators_have_oibits() {
    use std::iter::FusedIterator;

    fn check(mut iter: impl FusedIterator + Send + Sync) {
        while iter.next().is_some() {}
        assert!(iter.next().is_none());
    }

    let tmpdir = TempDir::new();
    let walk = || WalkDir::new(tmpdir.path()).into_iter();
    check(walk());
    check(walk().filter_entry(|_| false));
    check(walk().try_filter_entry(|_| Ok::<_, Error>(false)));
}

#[cfg(any(unix, windows))]
#[test]
fn long_paths() {
    use crate::cursor::Dir;

    if !Dir::supports_relative() {
        return;
    }
    #[cfg(unix)]
    let path_limit = libc::PATH_MAX as usize;
    #[cfg(windows)]
    let path_limit = windows_sys::Win32::Foundation::MAX_PATH as usize;

    let tmpdir = TempDir::new();
    let component = "a".repeat(200);
    let depth = path_limit.div_ceil(component.len() + 1) + 1;
    let mut deepest = tmpdir.path().to_path_buf();
    let mut dir = Dir::open(tmpdir.path()).unwrap();
    // Build the tree using parent handles so setup can cross the limit too.
    for _ in 0..depth {
        dir.create_dir(&component).unwrap();
        dir = dir.open_dir(&component).unwrap();
        deepest.push(&component);
    }
    // The ASCII suffix has the same length in bytes and UTF-16 code units.
    let relative = deepest.strip_prefix(tmpdir.path()).unwrap();
    assert!(relative.as_os_str().len() > path_limit);
    dir.open_file_with(
        "leaf",
        crate::OpenOptions::new().write(true).create_new(true),
    )
    .unwrap();

    let entries = WalkDir::new(tmpdir.path())
        .into_iter()
        .collect::<Result<Vec<_>, Error>>()
        .unwrap();
    assert_eq!(entries.len(), depth + 2);
    let leaf = entries.last().unwrap();
    assert!(leaf.file_type().is_file());
    assert_eq!(leaf.depth(), depth + 1);
    assert_eq!(leaf.path(), deepest.join("leaf"));
    assert_eq!(leaf.relative_path(), relative.join("leaf"));
}

#[test]
fn sorted_contents_first() {
    let tmpdir = setup_tree(
        "
a/
  deep/
    leaf
  c
  b
z
",
    )
    .unwrap();

    let walk = WalkDir::new(tmpdir.path())
        .min_depth(1)
        .max_depth(2)
        .max_open(1)
        .contents_first(true)
        .sort_by(|a: &DirEntry, b: &DirEntry| {
            assert_eq!(a.depth(), b.depth());
            a.file_name().cmp(b.file_name())
        });
    insta::assert_snapshot!(
        output_tree(walk),
        @r#"
            b
            c
            deep/
          a/
          z
        "#,
    );
}

#[test]
fn sorting_followed_links() {
    skip_if_no_symlinks!();
    let tree = setup_tree(
        "
target/
  leaf
project/
  a.txt
  z-link -> ../target/
",
    )
    .unwrap();
    let root = tree.path().join("project");
    let link = root.join("z-link");
    let walk = WalkDir::new(root).follow_links(true).sort_by(move |a, b| {
        for entry in [a, b] {
            if entry.file_name() == "z-link" {
                assert_eq!(entry.path(), link);
                assert!(entry.path_is_symlink());
                assert!(entry.file_type().is_dir());
                assert!(entry.metadata().unwrap().is_dir());
            }
        }
        b.file_type().is_dir().cmp(&a.file_type().is_dir())
    });

    insta::assert_snapshot!(output_tree(walk), @r#"
    project/
      z-link/
        leaf
      a.txt
    "#);
}

#[test]
fn contents_first_root_symlink() {
    // https://github.com/BurntSushi/walkdir/issues/163
    skip_if_no_symlinks!();
    let tree = setup_tree(
        "
dir/
  mdir/
    ndir/
  afile
link -> dir/
",
    )
    .unwrap();

    let walk = WalkDir::new(tree.path().join("link"))
        .contents_first(true)
        .sort_by(|a, b| b.file_name().cmp(a.file_name()));

    insta::assert_snapshot!(output_tree(walk), @r#"
        ndir/
      mdir/
      afile
    link
    "#);
}

#[test]
fn dangling_root_symlink_with_follow_root_links_disabled() {
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.symlink_file("missing", "link");
    let link = tmpdir.join("link");
    let mut walk = WalkDir::new(&link)
        .follow_links(true)
        .follow_root_links(false)
        .into_iter();

    let entry = walk.next().unwrap().unwrap();
    assert_eq!(entry.path(), link);
    assert_eq!(entry.depth(), 0);
    assert!(entry.path_is_symlink());
    assert!(entry.file_type().is_symlink());
    assert!(entry.metadata().unwrap().is_symlink());
    assert!(walk.next().is_none());
}

#[test]
fn inverted_depth_bounds_yield_no_entries() {
    let tmpdir = setup_tree("child/\n  leaf\n").unwrap();

    for walk in [
        WalkDir::new(tmpdir.path()).min_depth(2).max_depth(1),
        WalkDir::new(tmpdir.path()).max_depth(1).min_depth(2),
    ] {
        assert!(walk.into_iter().next().is_none());
    }
}

#[test]
fn filter_entry_prunes_only_entered_directories() {
    let tmpdir = setup_tree(
        "
project/
  .hidden-dir/
    child
  .hidden-file
  visible
",
    )
    .unwrap();
    let root = tmpdir.path().join("project");
    let walk = |contents_first, max_depth| {
        WalkDir::new(&root)
            .contents_first(contents_first)
            .max_depth(max_depth)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| !entry.is_hidden())
            .filter_entry(|_| true)
    };

    let preorder = output_tree(walk(false, usize::MAX));
    insta::assert_snapshot!(preorder, @r#"
    project/
      visible
    "#);
    assert_eq!(output_tree(walk(false, 1)), preorder);

    insta::assert_snapshot!(output_tree(walk(true, usize::MAX)), @r#"
        child
      visible
    project/
    "#);
}

#[test]
fn filter_entry_rejects_directories_in_contents_first_order() {
    // https://github.com/BurntSushi/walkdir/issues/171
    let tmpdir = setup_tree(
        "
bar/
  bar.txt
foo/
  foo.txt
",
    )
    .unwrap();

    let walk = WalkDir::new(tmpdir.path())
        .contents_first(true)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| !entry.file_type().is_dir());

    insta::assert_snapshot!(output_tree(walk), @r#"
        bar.txt
        foo.txt
    "#);
}

#[test]
#[cfg(target_os = "linux")]
fn filter_entry_rejects_cross_filesystem_symlink() {
    use std::{fs, os::unix::fs::MetadataExt};

    skip_if_no_symlinks!();

    let Ok(target) = fs::metadata("/dev/pts") else {
        eprintln!("skipping test because /dev/pts is unavailable");
        return;
    };
    let tmpdir = setup_tree(
        "
a -> /dev/pts/
b
c
",
    )
    .unwrap();
    if target.dev() == fs::metadata(tmpdir.path()).unwrap().dev() {
        eprintln!("skipping test because /dev/pts is on the same filesystem");
        return;
    }

    let mut rejected_link = false;
    let walk = WalkDir::new(tmpdir.path())
        .follow_links(true)
        .same_file_system(true)
        .min_depth(1)
        .max_depth(2)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.file_name() != "a" {
                return true;
            }
            assert!(entry.path_is_symlink());
            assert!(entry.file_type().is_dir());
            rejected_link = true;
            false
        });

    insta::assert_snapshot!(output_tree(walk), @r#"
      b
      c
    "#);
    assert!(rejected_link);
}

#[test]
fn hidden_filter_keeps_dot_roots() {
    // The WASI runner starts at a preopened root, which has no visible parent.
    let roots: &[&str] = if cfg!(target_os = "wasi") {
        &[".", "./"]
    } else {
        &[".", "..", "./", "../"]
    };
    for &root in roots {
        let entry = WalkDir::new(root)
            .max_depth(0)
            .into_iter()
            .filter_entry(|entry| !entry.is_hidden())
            .next()
            .transpose()
            .unwrap();
        assert!(entry.is_some(), "root {root:?} was marked hidden");
    }
}

#[test]
fn filter_entry_passes_through_errors() {
    let tmpdir = TempDir::new();
    let missing = tmpdir.join("missing");
    let mut iter = WalkDir::new(&missing)
        .into_iter()
        .filter_entry(|_| panic!("the predicate received an error"));
    let err = iter.next().unwrap().unwrap_err();
    assert_eq!(err.path(), Some(missing.as_path()));
    assert_eq!(err.depth(), 0);
    assert!(iter.next().is_none());
}

#[test]
fn filter_entry_then_try_filter_entry() {
    let tree = setup_tree(
        "
project/
  .hidden/
    hidden.txt
  rejected/
    rejected.txt
  tail.txt
",
    )
    .unwrap();

    let walk = WalkDir::new(tree.path().join("project"))
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| !entry.is_hidden())
        .try_filter_entry(|entry| -> Result<bool, Error> {
            assert!(!entry.is_hidden());
            Ok(entry.file_name() != "rejected")
        });

    insta::assert_snapshot!(output_tree(walk), @r#"
    project/
      tail.txt
    "#);
}

#[test]
fn try_filter_entry_then_filter_entry() {
    let tree = setup_tree(
        "
project/
  blocked/
    blocked.txt
  rejected/
    rejected.txt
  skipped.txt
  tail.txt
",
    )
    .unwrap();

    let mut walk = WalkDir::new(tree.path().join("project"))
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .try_filter_entry(|entry| -> anyhow::Result<bool> {
            anyhow::ensure!(
                entry.file_name() != "blocked",
                "predicate failed"
            );
            Ok(true)
        })
        .filter_entry(|entry| {
            assert_ne!(entry.file_name(), "blocked");
            entry.file_name() != "rejected"
        })
        .try_filter_entry(|entry| Ok(entry.file_name() != "skipped.txt"));

    let err = walk.next().unwrap().unwrap_err();
    assert_eq!(err.to_string(), "predicate failed");
    let remaining = walk.map(|entry| Ok(entry.unwrap()));
    insta::assert_snapshot!(output_tree(remaining), @"  tail.txt");
}

#[test]
fn try_filter_entry_converts_traversal_errors() {
    let tmpdir = TempDir::new();
    let missing = tmpdir.join("missing");
    let mut walk = WalkDir::new(&missing).into_iter().try_filter_entry(
        |_| -> anyhow::Result<bool> {
            panic!("the predicate received a traversal error")
        },
    );

    let err = walk.next().unwrap().unwrap_err().downcast::<Error>().unwrap();
    assert_eq!(err.path(), Some(missing.as_path()));
    assert!(walk.next().is_none());
}

#[test]
fn relative_path_through_followed_link() {
    use std::path::Path;

    skip_if_no_symlinks!();
    let tree = setup_tree(
        "
target/
  leaf
project/
  link -> ../target/
",
    )
    .unwrap();
    let root = tree.path().join("project").join(".");
    let mut walk = WalkDir::new(root).follow_links(true).into_iter();
    for expected in ["", "link", "link/leaf"] {
        let entry = walk.next().unwrap().unwrap();
        assert_eq!(entry.relative_path(), Path::new(expected));
    }
    assert!(walk.next().is_none());
}

#[test]
fn followed_link_metadata() {
    skip_if_no_symlinks!();
    let tmpdir = TempDir::new();
    tmpdir.touch("target");
    tmpdir.symlink_file("target", "link");
    let link = tmpdir.join("link");

    for followed in [false, true] {
        let entry = WalkDir::new(&link)
            .follow_links(followed)
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        assert!(entry.path_is_symlink());
        assert_eq!(entry.path(), link);
        assert_eq!(entry.file_type().is_file(), followed);
        let metadata = entry.metadata().unwrap();
        assert_eq!(metadata.is_file(), followed);
        assert_eq!(metadata.is_symlink(), !followed);
    }
}
