use std::{
    cmp::Ordering,
    ffi::OsStr,
    fmt,
    iter::FusedIterator,
    path::{Path, PathBuf},
};

use crate::{
    Error, FileType, Metadata,
    cursor::{self, Cursor, CursorBuilder},
};

/// A builder for an iterator that recursively walks a directory.
///
/// Entries are yielded in depth-first order, with directories before their
/// contents by default. Use [`WalkDir::contents_first`] to reverse that
/// order within each subtree, or [`WalkDir::sort_by`] to order siblings.
/// The entries `.` and `..` are omitted when reading a directory. Unless
/// sorting is used, the order of entries yielded is platform specific and
/// generally unspecified.
///
/// Errors are yielded as they occur, and iteration continues. In the default
/// traversal order, a directory is yielded before it is opened for traversal.
/// If that open fails, the next item is the error. Dropping the iterator frees
/// its traversal resources.
///
/// By default, the iterator includes the root at depth `0`. Use
/// [`WalkDir::min_depth`] to start yielding entries below the root.
///
/// # Symbolic link loops
///
/// When following symbolic links, the iterator detects links to ancestor
/// directories and yields an error. Traversal assumes that hard links do
/// not form directory loops. Following symbolic links is disabled by default,
/// but can be enabled with [`WalkDir::follow_links`].
///
/// # Lower level API
///
/// Consider using [`Cursor`] for an API that allocates less and provides
/// facilities for file system operations using open directory handles. Indeed,
/// the `WalkDir` API is a convenience wrapper around the lower level `Cursor`
/// API.
///
/// Note that for this higher level API, traversal itself is still robust
/// with respect to changes to directories (like renames) during traversal.
/// It's also robust with respect to long path names. So if all you need is
/// traversal, this higher level API is perfectly adequate.
///
/// # Example: depth restriction
///
/// This walk yields `src`, `bin`, and `tool` at depths `1`, `2`, and `3`
/// relative to `project`.
///
/// ```
/// # mod doctest_helper {
/// #     include!(concat!(
/// #         env!("CARGO_MANIFEST_DIR"),
/// #         "/src/tests/doctest_helper.rs",
/// #     ));
/// # }
/// # use doctest_helper::{output_tree, setup_tree};
/// use walkdir::WalkDir;
///
/// let tree = setup_tree("
/// project/
///   src/
///     bin/
///       tool/
///         main.rs
/// ")?;
///
/// let walk = WalkDir::new(tree.path().join("project"))
///     .min_depth(1)
///     .max_depth(3);
/// let expected = "
///   src/
///     bin/
///       tool/
/// ";
/// assert_eq!(output_tree(walk), expected.trim_start_matches('\n'));
/// # Ok::<(), anyhow::Error>(())
/// ```
///
/// # Example: ignore hidden files and directories
///
/// Use [`IntoIter::filter_entry`] to skip hidden files and prune hidden
/// directories. This skips `.secret` and the entire `.cache` subtree.
///
/// ```
/// # mod doctest_helper {
/// #     include!(concat!(
/// #         env!("CARGO_MANIFEST_DIR"),
/// #         "/src/tests/doctest_helper.rs",
/// #     ));
/// # }
/// # use doctest_helper::{output_tree, setup_tree};
/// use walkdir::WalkDir;
///
/// let tree = setup_tree("
/// project/
///   .cache/
///     index.txt
///   .secret
///   src/
///     main.rs
/// ")?;
///
/// let walk = WalkDir::new(tree.path().join("project"))
///     .into_iter()
///     .filter_entry(|entry| !entry.is_hidden());
/// assert_eq!(output_tree(walk), "\
/// project/
///   src/
///     main.rs
/// ");
/// # Ok::<(), anyhow::Error>(())
/// ```
#[derive(Debug)]
pub struct WalkDir {
    root: PathBuf,
    builder: CursorBuilder,
}

impl WalkDir {
    /// Creates a builder for a recursive iterator starting at `root`.
    ///
    /// By default, a directory is the first item yielded and a file is the
    /// only item yielded. A root symlink is followed for traversal by
    /// default. See [`WalkDir::follow_root_links`].
    pub fn new<P: AsRef<Path>>(root: P) -> WalkDir {
        WalkDir {
            root: root.as_ref().to_path_buf(),
            builder: Cursor::builder(),
        }
    }

    /// Yields a directory's contents before the directory itself.
    ///
    /// The default is to yield directories before opening them for traversal,
    /// which allows pruning. Use contents-first order when deleting a tree
    /// so children are visited before their parent directory.
    ///
    /// If descent into a directory fails, contents-first order yields the
    /// error followed by the directory.
    ///
    /// # Example
    ///
    /// The output lists entries in visitation order, with indentation that
    /// shows each entry's depth.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   src/
    ///     bin/
    ///       main.rs
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project"))
    ///     .contents_first(true);
    /// let expected = "
    ///       main.rs
    ///     bin/
    ///   src/
    /// project/
    /// ";
    /// assert_eq!(output_tree(walk), expected.trim_start_matches('\n'));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn contents_first(mut self, yes: bool) -> WalkDir {
        self.builder = self.builder.contents_first(yes);
        self
    }

    /// Sets the minimum depth of entries yielded by the iterator.
    ///
    /// The root is at depth `0` and its direct children are at depth `1`.
    /// Shallower directories are still traversed up to the maximum depth.
    /// If the minimum exceeds the maximum, iteration yields no successful
    /// entries. Any traversal errors are still yielded.
    ///
    /// # Example
    ///
    /// A minimum depth of `1` skips the root, `project`, and yields its
    /// descendants. The output indentation still measures depth from `project`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   src/
    ///     lib.rs
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project")).min_depth(1);
    /// let expected = "
    ///   src/
    ///     lib.rs
    /// ";
    /// assert_eq!(output_tree(walk), expected.trim_start_matches('\n'));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn min_depth(mut self, depth: usize) -> WalkDir {
        self.builder = self.builder.min_depth(depth);
        self
    }

    /// Sets the maximum depth of entries yielded by the iterator.
    ///
    /// Directories at this depth are yielded without reading their contents.
    /// If the maximum is below the minimum, iteration yields no successful
    /// entries. Any traversal errors are still yielded.
    ///
    /// # Example
    ///
    /// The `setup_tree` helper creates the directory tree in a temporary
    /// directory. A maximum depth of `1` yields only `project` and `src`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   src/
    ///     bin/
    ///       main.rs
    ///     lib.rs
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project")).max_depth(1);
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   src/
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn max_depth(mut self, depth: usize) -> WalkDir {
        self.builder = self.builder.max_depth(depth);
        self
    }

    /// Follows symbolic links when enabled. By default, this is disabled.
    ///
    /// The yielded [`DirEntry`] describes the target while its path still
    /// names the link. Broken links yield errors.
    /// At the root, [`WalkDir::follow_root_links`] takes precedence.
    ///
    /// A link to an ancestor directory yields both its directory entry and
    /// a loop error. By default, the entry comes first. With
    /// [`WalkDir::contents_first`] enabled, the error comes first. Depth
    /// limits still apply to the entry, and traversal continues after the
    /// error.
    ///
    /// # Example: following symbolic links
    ///
    /// The link `project/alias` points to the sibling directory `target`.
    /// Walking `project` with `follow_links(true)` visits the target's child
    /// as `project/alias/child.txt`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// target/
    ///   child.txt
    /// project/
    ///   alias -> ../target/
    /// ");
    /// # if tree.as_ref().is_err_and(doctest_helper::symlinks_unavailable) {
    /// #     return Ok(());
    /// # }
    /// let tree = tree?;
    ///
    /// let project = tree.path().join("project");
    /// let walk = WalkDir::new(&project).follow_links(true);
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   alias/
    ///     child.txt
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    ///
    /// # Example: loop detection
    ///
    /// The link `project/src/back` points back to `project`. [`Error::path`]
    /// identifies the link, and [`Error::loop_ancestor`] identifies the
    /// ancestor it points to.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   src/
    ///     back -> ../
    /// ");
    /// # if tree.as_ref().is_err_and(doctest_helper::symlinks_unavailable) {
    /// #     return Ok(());
    /// # }
    /// let tree = tree?;
    ///
    /// let project = tree.path().join("project");
    /// let mut walk = WalkDir::new(&project).follow_links(true).into_iter();
    /// assert_eq!(output_tree(walk.by_ref().take(3)), "\
    /// project/
    ///   src/
    ///     back/
    /// ");
    ///
    /// let err = walk.next().unwrap().unwrap_err();
    /// assert_eq!(err.path(), Some(project.join("src/back").as_path()));
    /// assert_eq!(err.loop_ancestor(), Some(project.as_path()));
    /// assert!(walk.next().is_none());
    ///
    /// let mut walk = WalkDir::new(&project)
    ///     .follow_links(true)
    ///     .contents_first(true)
    ///     .into_iter();
    /// let err = walk.next().unwrap().unwrap_err();
    /// assert_eq!(err.path(), Some(project.join("src/back").as_path()));
    /// assert_eq!(err.loop_ancestor(), Some(project.as_path()));
    /// let expected = "
    ///     back/
    ///   src/
    /// project/
    /// ";
    /// assert_eq!(output_tree(walk), expected.trim_start_matches('\n'));
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn follow_links(mut self, yes: bool) -> WalkDir {
        self.builder = self.builder.follow_links(yes);
        self
    }

    /// Follows a symbolic link at the traversal root. Enabled by default.
    ///
    /// When disabled, a root symlink is a leaf and its entry describes the
    /// link itself, even if [`WalkDir::follow_links`] is enabled. This also
    /// allows a dangling root symlink to be yielded.
    ///
    /// When enabled, [`WalkDir::follow_links`] controls whether the root
    /// entry describes the link or its target.
    ///
    /// # Example
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// target/
    ///   child.txt
    /// alias -> target/
    /// ");
    /// # if tree.as_ref().is_err_and(doctest_helper::symlinks_unavailable) {
    /// #     return Ok(());
    /// # }
    /// let tree = tree?;
    ///
    /// let walk = WalkDir::new(tree.path().join("alias"))
    ///     .follow_links(true)
    ///     .follow_root_links(false);
    /// assert_eq!(output_tree(walk), "\
    /// alias
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn follow_root_links(mut self, yes: bool) -> WalkDir {
        self.builder = self.builder.follow_root_links(yes);
        self
    }

    /// Sets the maximum number of open file descriptors used by traversal.
    ///
    /// The default, `usize::MAX`, places no effective limit. The limit is
    /// clamped to at least `1`, or `2` when following symbolic links.
    /// Following links uses two descriptors per open directory and may
    /// open one extra descriptor to resolve a link or check for loops.
    ///
    /// To enforce the limit, the iterator buffers remaining entries in a
    /// directory before closing it. Traversal uses full paths for children
    /// of a closed directory, which can fail if an ancestor has been
    /// renamed or removed. See [`CursorBuilder::max_open`] for details.
    ///
    /// # Example
    ///
    /// With `max_open(1)`, the walk still yields every entry through depth
    /// `4`. The output matches the input tree.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let layout = "\
    /// project/
    ///   src/
    ///     bin/
    ///       tool/
    ///         main.rs
    /// ";
    /// let tree = setup_tree(layout)?;
    /// let walk = WalkDir::new(tree.path().join("project")).max_open(1);
    /// assert_eq!(output_tree(walk), layout);
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn max_open(mut self, count: usize) -> WalkDir {
        self.builder = self.builder.max_open(count);
        self
    }

    /// Keeps traversal on the same filesystem as the root when enabled.
    ///
    /// Directories on other filesystems are yielded without their contents.
    /// This option is supported on Unix, Windows and WASI Preview 1. On
    /// other platforms, enabling this option yields an error when traversal
    /// attempts to descend into the root directory.
    ///
    /// # Example
    ///
    /// This example uses the existing `/dev/pts` mount. It runs when `/dev`
    /// and `/dev/pts` are on different filesystems and the entries shown
    /// below are available.
    ///
    /// ```text
    /// dev/
    ///   pts/ (mount point)
    ///     ptmx
    ///   null
    /// ```
    ///
    /// Sort `pts` and `null` ahead of the other children of `/dev`. The
    /// walk yields `pts` and moves on to `null`, skipping `pts/ptmx`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::output_tree;
    /// # #[cfg(unix)]
    /// # let has_mount = {
    /// #     use std::{fs, os::unix::fs::MetadataExt, path::Path};
    /// #     let dev = fs::symlink_metadata("/dev");
    /// #     let pts = fs::symlink_metadata("/dev/pts");
    /// #     matches!((dev, pts), (Ok(dev), Ok(pts))
    /// #         if dev.is_dir() && pts.is_dir() && dev.dev() != pts.dev())
    /// #         && Path::new("/dev/pts/ptmx").exists()
    /// #         && Path::new("/dev/null").exists()
    /// # };
    /// # #[cfg(not(unix))]
    /// # let has_mount = false;
    /// # if !has_mount {
    /// #     return;
    /// # }
    /// use walkdir::WalkDir;
    ///
    /// let walk = WalkDir::new("/dev")
    ///     .same_file_system(true)
    ///     .sort_by_key(|entry| match entry.file_name().to_str() {
    ///         Some("pts") => 0,
    ///         Some("null") => 1,
    ///         _ => 2,
    ///     });
    /// assert_eq!(output_tree(walk.into_iter().take(3)), "\
    /// dev/
    ///   pts/
    ///   null
    /// ");
    /// ```
    pub fn same_file_system(mut self, yes: bool) -> WalkDir {
        self.builder = self.builder.same_file_system(yes);
        self
    }

    /// Sets a function for sorting the immediate children of each directory.
    ///
    /// When following links, the comparator sees the target's file type
    /// and metadata. Entries that compare equal may be yielded in any order.
    ///
    /// # Example
    ///
    /// Visit directories before their sibling files, and sort each group by
    /// name in reverse order.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   a.txt
    ///   src/
    ///     a.rs
    ///     z.rs
    ///   z.txt
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project")).sort_by(|a, b| {
    ///     b.file_type()
    ///         .is_dir()
    ///         .cmp(&a.file_type().is_dir())
    ///         .then_with(|| b.file_name().cmp(a.file_name()))
    /// });
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   src/
    ///     z.rs
    ///     a.rs
    ///   z.txt
    ///   a.txt
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by<F>(mut self, mut cmp: F) -> WalkDir
    where
        F: FnMut(&DirEntry, &DirEntry) -> Ordering + Send + Sync + 'static,
    {
        self.builder = self.builder.sort_batch(move |batch| {
            let mut entries: Vec<_> =
                batch.into_iter().map(|inner| DirEntry { inner }).collect();
            entries.sort_unstable_by(&mut cmp);
            entries.into_iter().map(|entry| entry.inner).collect()
        });
        self
    }

    /// Sorts the immediate children of each directory by file name.
    ///
    /// # Example
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   z.txt
    ///   src/
    ///     z.rs
    ///     a.rs
    ///   a.txt
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project"))
    ///     .sort_by_file_name();
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   a.txt
    ///   src/
    ///     a.rs
    ///     z.rs
    ///   z.txt
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by_file_name(mut self) -> WalkDir {
        self.builder = self.builder.sort_by_file_name();
        self
    }

    /// Sorts the immediate children of each directory by a key.
    ///
    /// The key may be computed multiple times for each entry. Entries with
    /// equal keys may be yielded in any order. See [`WalkDir::sort_by`] for
    /// how symlinks are handled.
    ///
    /// # Example
    ///
    /// Visit directories before their sibling files.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   report.txt
    ///   src/
    ///     main.rs
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project"))
    ///     .sort_by_key(|entry| !entry.file_type().is_dir());
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   src/
    ///     main.rs
    ///   report.txt
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by_key<K, F>(self, mut key: F) -> WalkDir
    where
        F: FnMut(&DirEntry) -> K + Send + Sync + 'static,
        K: Ord,
    {
        self.sort_by(move |a, b| key(a).cmp(&key(b)))
    }
}

impl IntoIterator for WalkDir {
    type Item = Result<DirEntry, Error>;
    type IntoIter = IntoIter;

    fn into_iter(self) -> IntoIter {
        IntoIter { cursor: self.builder.build(self.root) }
    }
}

/// An iterator for recursively descending into a directory.
///
/// Construct one with [`WalkDir`] and call [`IntoIterator::into_iter`] to
/// use iterator adapters such as [`IntoIter::filter_entry`].
#[derive(Debug)]
pub struct IntoIter {
    cursor: Cursor,
}

impl Iterator for IntoIter {
    type Item = Result<DirEntry, Error>;

    fn next(&mut self) -> Option<Result<DirEntry, Error>> {
        self.cursor.next().map(|result| {
            result.map(|entry| DirEntry::new(entry.into_dir_entry()))
        })
    }
}

impl FusedIterator for IntoIter {}

impl IntoIter {
    /// Skips a directory's remaining contents.
    ///
    /// After yielding a directory, this skips opening it in the default
    /// order and has no effect in contents-first order. After yielding a
    /// file, this skips the remainder of its enclosing directory. See
    /// [`Cursor::skip_current_dir`] for details.
    ///
    /// # Example
    ///
    /// Skip hidden files and use `skip_current_dir` to prune hidden
    /// directories such as `.git`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   .env
    ///   .git/
    ///     config
    ///   src/
    ///     lib.rs
    /// ")?;
    ///
    /// let mut walker = WalkDir::new(tree.path().join("project"))
    ///     .sort_by_file_name()
    ///     .into_iter();
    /// let mut visible = vec![];
    /// while let Some(entry) = walker.next() {
    ///     let entry = entry?;
    ///     if entry.is_hidden() {
    ///         if entry.file_type().is_dir() {
    ///             walker.skip_current_dir();
    ///         }
    ///         continue;
    ///     }
    ///     visible.push(Ok(entry));
    /// }
    /// assert_eq!(output_tree(visible), "\
    /// project/
    ///   src/
    ///     lib.rs
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn skip_current_dir(&mut self) {
        self.cursor.skip_current_dir();
    }

    /// Yields only entries that satisfy the predicate. In the default
    /// traversal order, rejecting a directory skips opening it for traversal.
    ///
    /// Errors are yielded without calling the predicate. Entries outside
    /// the configured depth range are excluded before this filter runs.
    /// With [`WalkDir::contents_first`], a directory's contents have already
    /// been visited by the time the predicate sees the directory.
    /// Use [`IntoIter::try_filter_entry`] for a predicate that can fail.
    ///
    /// # Example
    ///
    /// Filtering hidden entries skips `.env` and prunes the `.git` subtree.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   .env
    ///   .git/
    ///     config
    ///   src/
    ///     lib.rs
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project"))
    ///     .into_iter()
    ///     .filter_entry(|entry| !entry.is_hidden());
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   src/
    ///     lib.rs
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn filter_entry<P>(self, predicate: P) -> FilterEntry<P>
    where
        P: FnMut(&DirEntry) -> bool,
    {
        FilterEntry { iter: self, predicate }
    }

    /// Yields entries accepted by a predicate that can fail.
    ///
    /// The predicate returns `Ok(true)` to yield the entry and `Ok(false)`
    /// to skip it, as in [`IntoIter::filter_entry`]. A predicate error is
    /// yielded and also skips pending descent into that entry. In
    /// contents-first order, the directory's contents have already been
    /// visited. Iteration can continue after an error.
    ///
    /// Traversal errors are converted to the predicate's error type and
    /// yielded without calling the predicate.
    ///
    /// # Example
    ///
    /// Keep directories and empty files.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::{Error, WalkDir};
    ///
    /// let tree = setup_tree("
    /// project/
    ///   empty.txt
    ///   src/
    ///     main.rs
    /// ")?;
    /// let root = tree.path().join("project");
    /// std::fs::write(root.join("src/main.rs"), "fn main() {}")?;
    ///
    /// let walk = WalkDir::new(root)
    ///     .sort_by_file_name()
    ///     .into_iter()
    ///     .try_filter_entry(|entry| -> Result<bool, Error> {
    ///         Ok(entry.file_type().is_dir() || entry.metadata()?.len() == 0)
    ///     });
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   empty.txt
    ///   src/
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn try_filter_entry<P, E>(self, predicate: P) -> TryFilterEntry<P>
    where
        P: FnMut(&DirEntry) -> Result<bool, E>,
        E: From<Error>,
    {
        TryFilterEntry { iter: self, predicate }
    }

    fn next_filtered<E: From<Error>>(
        &mut self,
        mut predicate: impl FnMut(&DirEntry) -> Result<bool, E>,
    ) -> Option<Result<DirEntry, E>> {
        loop {
            let entry = match self.next()? {
                Ok(entry) => entry,
                Err(err) => return Some(Err(err.into())),
            };
            let decision = predicate(&entry);
            if matches!(decision, Ok(true)) {
                return Some(Ok(entry));
            }
            self.cursor.skip_entry_subtree();
            if let Err(err) = decision {
                return Some(Err(err));
            }
        }
    }
}

/// An iterator that yields entries accepted by a predicate.
///
/// Create one by calling [`IntoIter::filter_entry`]. A rejected directory
/// is pruned when traversing directories before their contents.
#[derive(Debug)]
pub struct FilterEntry<P> {
    iter: IntoIter,
    predicate: P,
}

impl<P: FnMut(&DirEntry) -> bool> Iterator for FilterEntry<P> {
    type Item = Result<DirEntry, Error>;

    fn next(&mut self) -> Option<Result<DirEntry, Error>> {
        self.iter.next_filtered(|entry| Ok((self.predicate)(entry)))
    }
}

impl<P: FnMut(&DirEntry) -> bool> FusedIterator for FilterEntry<P> {}

impl<P: FnMut(&DirEntry) -> bool> FilterEntry<P> {
    /// Skips the remainder of the current directory.
    ///
    /// See [`IntoIter::skip_current_dir`] for the behavior of this method.
    ///
    /// # Example
    ///
    /// After yielding `logs/stop.txt`, skip the rest of `logs` and continue
    /// with `src`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   .env
    ///   logs/
    ///     stop.txt
    ///     unread.txt
    ///   src/
    ///     lib.rs
    /// ")?;
    ///
    /// let mut walk = WalkDir::new(tree.path().join("project"))
    ///     .sort_by_file_name()
    ///     .into_iter()
    ///     .filter_entry(|entry| !entry.is_hidden());
    /// let mut entries = vec![];
    /// while let Some(result) = walk.next() {
    ///     let entry = result?;
    ///     if entry.file_type().is_file() && entry.file_name() == "stop.txt" {
    ///         walk.skip_current_dir();
    ///     }
    ///     entries.push(Ok(entry));
    /// }
    /// assert_eq!(output_tree(entries), "\
    /// project/
    ///   logs/
    ///     stop.txt
    ///   src/
    ///     lib.rs
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn skip_current_dir(&mut self) {
        self.iter.skip_current_dir();
    }

    /// Adds another predicate to this iterator's filter.
    ///
    /// The new predicate is called only for entries accepted by the
    /// existing predicate. See [`IntoIter::filter_entry`] for details.
    ///
    /// # Example
    ///
    /// First skip hidden entries, then skip entries named `target`.
    /// The walk prunes both `.cache` and `target`.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::{output_tree, setup_tree};
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   .cache/
    ///     index.txt
    ///   .env
    ///   src/
    ///     lib.rs
    ///   target/
    ///     build.log
    /// ")?;
    ///
    /// let walk = WalkDir::new(tree.path().join("project"))
    ///     .into_iter()
    ///     .filter_entry(|entry| !entry.is_hidden())
    ///     .filter_entry(|entry| entry.file_name() != "target");
    /// assert_eq!(output_tree(walk), "\
    /// project/
    ///   src/
    ///     lib.rs
    /// ");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn filter_entry<Q>(
        self,
        mut predicate: Q,
    ) -> FilterEntry<impl FnMut(&DirEntry) -> bool>
    where
        Q: FnMut(&DirEntry) -> bool,
    {
        let FilterEntry { iter, predicate: mut first } = self;
        iter.filter_entry(move |entry| first(entry) && predicate(entry))
    }

    /// Adds a fallible predicate after the existing predicate.
    ///
    /// The new predicate runs only for entries accepted by the existing
    /// predicate. See [`IntoIter::try_filter_entry`] for error handling.
    pub fn try_filter_entry<Q, E>(
        self,
        mut predicate: Q,
    ) -> TryFilterEntry<impl FnMut(&DirEntry) -> Result<bool, E>>
    where
        Q: FnMut(&DirEntry) -> Result<bool, E>,
        E: From<Error>,
    {
        let FilterEntry { iter, predicate: mut first } = self;
        iter.try_filter_entry(move |entry| {
            if first(entry) { predicate(entry) } else { Ok(false) }
        })
    }
}

/// An iterator that yields entries accepted by a predicate that can fail.
///
/// Create one by calling [`IntoIter::try_filter_entry`] or
/// [`FilterEntry::try_filter_entry`]. The predicate's error type is also
/// the iterator's error type.
#[derive(Debug)]
pub struct TryFilterEntry<P> {
    iter: IntoIter,
    predicate: P,
}

impl<P, E> Iterator for TryFilterEntry<P>
where
    P: FnMut(&DirEntry) -> Result<bool, E>,
    E: From<Error>,
{
    type Item = Result<DirEntry, E>;

    fn next(&mut self) -> Option<Result<DirEntry, E>> {
        self.iter.next_filtered(&mut self.predicate)
    }
}

impl<P, E> FusedIterator for TryFilterEntry<P>
where
    P: FnMut(&DirEntry) -> Result<bool, E>,
    E: From<Error>,
{
}

impl<P, E> TryFilterEntry<P>
where
    P: FnMut(&DirEntry) -> Result<bool, E>,
    E: From<Error>,
{
    /// Skips the remainder of the current directory.
    ///
    /// See [`IntoIter::skip_current_dir`] for the behavior of this method.
    pub fn skip_current_dir(&mut self) {
        self.iter.skip_current_dir();
    }

    /// Adds an infallible predicate after the existing predicate.
    ///
    /// The new predicate runs only when the existing predicate returns
    /// `Ok(true)`.
    pub fn filter_entry<Q>(
        self,
        mut predicate: Q,
    ) -> TryFilterEntry<impl FnMut(&DirEntry) -> Result<bool, E>>
    where
        Q: FnMut(&DirEntry) -> bool,
    {
        let TryFilterEntry { iter, predicate: mut first } = self;
        iter.try_filter_entry(move |entry| {
            Ok(first(entry)? && predicate(entry))
        })
    }

    /// Adds another fallible predicate with the same error type.
    ///
    /// The new predicate runs only when the existing predicate returns
    /// `Ok(true)`. See [`IntoIter::try_filter_entry`] for error handling.
    pub fn try_filter_entry<Q>(
        self,
        mut predicate: Q,
    ) -> TryFilterEntry<impl FnMut(&DirEntry) -> Result<bool, E>>
    where
        Q: FnMut(&DirEntry) -> Result<bool, E>,
    {
        let TryFilterEntry { iter, predicate: mut first } = self;
        iter.try_filter_entry(move |entry| {
            if first(entry)? { predicate(entry) } else { Ok(false) }
        })
    }
}

/// An owned directory entry yielded by [`IntoIter`].
///
/// Its path and file name can be borrowed, and its file type is stored for
/// cheap access. When [`WalkDir::follow_links`] is enabled, a symlink entry
/// keeps the link's path and file name and describes the target's type and
/// metadata.
#[cfg_attr(
    unix,
    doc = "\nOn Unix, use [`crate::os::unix::DirEntryExt`] for the inode."
)]
#[derive(Clone)]
pub struct DirEntry {
    pub(crate) inner: cursor::DirEntry<'static>,
}

impl DirEntry {
    fn new(entry: cursor::DirEntry<'_>) -> DirEntry {
        DirEntry { inner: entry.into_owned() }
    }

    /// Returns the full path of this entry, including the traversal root.
    ///
    /// For a symlink, this is the link's own path. Use
    /// [`std::fs::read_link`] to read the target path.
    pub fn path(&self) -> &Path {
        self.inner.path()
    }

    /// Borrows this entry's path relative to the traversal root.
    ///
    /// The root entry has an empty relative path. Paths below the root
    /// retain the names of any symbolic links followed during traversal.
    ///
    /// # Example
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::setup_tree;
    /// use std::path::Path;
    /// use walkdir::WalkDir;
    ///
    /// let tree = setup_tree("
    /// project/
    ///   src/
    ///     lib.rs
    /// ")?;
    ///
    /// let mut walk = WalkDir::new(tree.path().join("project")).into_iter();
    /// assert_eq!(walk.next().unwrap()?.relative_path(), Path::new(""));
    /// assert_eq!(walk.next().unwrap()?.relative_path(), Path::new("src"));
    /// assert_eq!(
    ///     walk.next().unwrap()?.relative_path(),
    ///     Path::new("src/lib.rs"),
    /// );
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn relative_path(&self) -> &Path {
        self.inner.relative_path()
    }

    /// Returns the full path of this entry, transferring ownership.
    pub fn into_path(self) -> PathBuf {
        self.inner.into_path()
    }

    /// Returns whether this entry's path names a symbolic link.
    ///
    /// This also returns `true` for a followed link whose
    /// [`DirEntry::file_type`] describes its target.
    pub fn path_is_symlink(&self) -> bool {
        self.inner.path_is_symlink()
    }

    /// Returns the metadata for this entry.
    ///
    /// For a followed symlink this describes the target. On Windows,
    /// metadata is stored with the entry. On other platforms, this queries
    /// the entry's path and can fail if the path is inaccessible or gone.
    pub fn metadata(&self) -> Result<Metadata, Error> {
        let result = cfg_select_expr! {
            windows => Ok(Metadata(self.inner.inner.metadata())),
            _ => Metadata::from_path(self.path(), self.inner.follow_link),
        };
        result.map_err(|err| {
            Error::from_path(self.depth(), self.path().to_path_buf(), err)
        })
    }

    /// Returns the stored file type for this entry.
    ///
    /// This describes the target for a followed symlink.
    pub fn file_type(&self) -> FileType {
        self.inner.file_type()
    }

    /// Returns the file name of this entry.
    ///
    /// If it has no file name, as with a filesystem root, returns its path.
    pub fn file_name(&self) -> &OsStr {
        self.inner.file_name()
    }

    /// Returns whether this entry is hidden.
    ///
    /// File names beginning with `.` are hidden on every platform. Paths
    /// like `.` and `..` have no file name, and thus aren't hidden by this
    /// rule. On Windows, the hidden file attribute also marks an entry as
    /// hidden.
    pub fn is_hidden(&self) -> bool {
        self.inner.is_hidden()
    }

    /// Returns the depth of this entry relative to the traversal root.
    ///
    /// The root has depth `0` and its direct children have depth `1`.
    pub fn depth(&self) -> usize {
        self.inner.depth()
    }
}

impl fmt::Debug for DirEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DirEntry").field(&self.path()).finish()
    }
}
