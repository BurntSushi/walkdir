use std::{
    cmp::Ordering,
    fmt, io,
    path::{Path, PathBuf},
};

use same_file::Handle;

use crate::{
    cursor::dir::{Dir, DirCursor, DirCursorBuffer, DirEntry, imp},
    error::{Error, ErrorContext, ErrorContextIO},
    metadata::Metadata,
};

/// A builder for configuring the behavior of a [`Cursor`].
///
/// While [`CursorBuilder::new`] can be used to create a new builder, it's
/// often nicer to use [`Cursor::builder`] instead. This will cut down on the
/// number of imports one needs.
///
/// # Example
///
/// This example shows how to follow symlinks:
///
/// ```no_run
/// use walkdir::cursor::Cursor;
///
/// let mut cursor = Cursor::builder().follow_links(true).build("./src");
/// while let Some(result) = cursor.next() {
///     let entry = result?;
///     println!("{}", entry.dir_entry().path().display());
/// }
/// # Ok::<(), walkdir::Error>(())
/// ```
#[derive(Debug, Default)]
pub struct CursorBuilder {
    opt: Options,
}

impl CursorBuilder {
    /// Create a new builder for configuring a [`Cursor`]'s behavior.
    ///
    /// A builder is only needed when you need a non-default configuration.
    /// For a default configuration, use the convenience constructor,
    /// [`Cursor::new`], instead.
    pub fn new() -> CursorBuilder {
        CursorBuilder::default()
    }

    /// Creates a new `Cursor` that starts its directory traversal at the given
    /// root path.
    ///
    /// It is legal to pass a path to a regular file instead of a directory.
    /// In the case of a regular file, the `Cursor` will yield exactly one
    /// entry corresponding to that file.
    pub fn build<P: Into<PathBuf>>(self, root: P) -> Cursor {
        self.build_inner(None, root.into())
    }

    /// Creates a `Cursor` starting at a named entry in `parent`.
    ///
    /// The cursor takes ownership of `parent`. The root entry has depth `0`
    /// and exposes `parent` through [`CursorEntry::parent`]. For a valid
    /// `name`, entry and error paths are relative to `parent` and begin
    /// with `name`.
    /// When [`Dir::supports_relative`] returns `true`, the cursor can keep
    /// resolving paths through `parent` after it is renamed.
    ///
    /// When following symbolic links, loop checks include `parent` and the
    /// directories on the traversal stack, but not ancestors above `parent`.
    /// A link to one of those ancestors may be traversed; a loop error may
    /// appear only when a later link points back to an open directory.
    /// [`CursorBuilder::build`] also checks ancestors above its root.
    ///
    /// # Errors
    ///
    /// The name must be a single file name without NUL bytes. An invalid
    /// name causes the first call to [`Cursor::next`] to yield an invalid
    /// input error at depth `0` with the supplied name as its path.
    /// Errors looking up or opening the root are also yielded during
    /// traversal.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::{Cursor, Dir};
    ///
    /// let parent = Dir::open("project")?;
    /// let mut cursor = Cursor::builder().build_at(parent, "src");
    /// while let Some(result) = cursor.next() {
    ///     println!("{}", result?.dir_entry().path().display());
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn build_at<P: Into<PathBuf>>(self, parent: Dir, name: P) -> Cursor {
        self.build_inner(Some(parent), name.into())
    }

    fn build_inner(mut self, parent: Option<Dir>, root: PathBuf) -> Cursor {
        let minimum = if self.opt.follow_links { 2 } else { 1 };
        if parent.is_some()
            && Dir::supports_relative()
            && self.opt.max_open != usize::MAX
        {
            self.opt.max_open = self.opt.max_open.saturating_sub(1);
        }
        self.opt.max_open = self.opt.max_open.max(minimum);
        Cursor {
            opt: self.opt,
            path: root,
            sort_path: PathBuf::new(),
            root_parent: parent,
            root_file_system: None,
            root_metadata: None,
            root_ancestors: vec![],
            state: State::Start,
            stack: vec![],
            oldest_opened: 0,
            free_buffers: vec![],
        }
    }

    /// Yield directories after their contents, including the traversal root.
    /// By default, directories are yielded before their contents.
    ///
    /// If descent into a directory fails, the error is yielded before the
    /// directory in contents-first order.
    ///
    /// A root symlink to a directory is also yielded after its target's
    /// contents, even when `follow_links` is disabled.
    pub fn contents_first(mut self, yes: bool) -> CursorBuilder {
        self.opt.contents_first = yes;
        self
    }

    /// Follow symbolic links. By default, this is disabled.
    ///
    /// When enabled, entries describe the target's file type and metadata,
    /// while their paths and file names still refer to the link.
    /// Use [`DirEntry::path_is_symlink`] to identify followed links.
    ///
    /// Broken links yield errors. A link to an ancestor directory yields
    /// both its directory entry and a loop error. By default, the entry
    /// comes first. With [`CursorBuilder::contents_first`] enabled, the
    /// error comes first. Depth limits still apply to the entry, and
    /// traversal continues after the error.
    ///
    /// A symlink at the traversal root is always followed for traversal,
    /// unless [`CursorBuilder::follow_root_links`] is disabled. This
    /// setting controls whether non-root entries describes the link or its
    /// target.
    ///
    /// When disabled, opening a child directory rejects a symlink in place
    /// of that child. On path-based platforms, this check can race with
    /// opening the directory. See [`Dir::supports_relative`].
    pub fn follow_links(mut self, yes: bool) -> CursorBuilder {
        self.opt.follow_links = yes;
        self
    }

    /// Follow a symbolic link at the traversal root. Enabled by default.
    ///
    /// When disabled, a root symlink is a leaf and its entry describes the
    /// link itself, even if [`CursorBuilder::follow_links`] is enabled.
    /// This also allows a dangling root symlink to be yielded.
    ///
    /// When enabled, [`CursorBuilder::follow_links`] controls whether the
    /// root entry describes the link or its target.
    pub fn follow_root_links(mut self, yes: bool) -> CursorBuilder {
        self.opt.follow_root_links = yes;
        self
    }

    /// Set the minimum depth of entries yielded by the iterator.
    ///
    /// The smallest depth is `0` and always corresponds to the root path.
    /// Its direct children have depth `1`, and so on.
    ///
    /// Entries shallower than this depth are skipped, but their directories
    /// are still traversed. Errors encountered along the way are still yielded.
    /// If this exceeds the maximum depth, no successful entries are yielded.
    pub fn min_depth(mut self, depth: usize) -> CursorBuilder {
        self.opt.min_depth = depth;
        self
    }

    /// Set the maximum depth of entries yielded by the iterator.
    ///
    /// The smallest depth is `0` and always corresponds to the root path.
    /// Its direct children have depth `1`, and so on.
    ///
    /// Directories at this depth are yielded without reading their contents.
    /// A maximum depth of `0` yields only the root.
    pub fn max_depth(mut self, depth: usize) -> CursorBuilder {
        self.opt.max_depth = depth;
        self
    }

    /// Set the maximum number of simultaneously open file descriptors used
    /// by the cursor.
    ///
    /// `count` is clamped to at least `1`, or `2` when `follow_links` is
    /// enabled. On platforms with handle-relative operations, these minima
    /// increase by one when using [`CursorBuilder::build_at`] to accommodate
    /// the retained parent handle. Clamping happens when the cursor is built.
    ///
    /// The default, `usize::MAX`, places no effective limit on the number of
    /// simultaneous file descriptors opened.
    ///
    /// **WARNING**: Enforcing a limit requires closing directory streams.
    /// [`CursorEntry::parent`] returns `None` for entries from closed streams.
    /// The cursor then resolves links, checks loops and opens subdirectories
    /// using paths that include the traversal root. With
    /// [`CursorBuilder::build_at`], the cursor resolves these paths relative
    /// to the supplied parent. If a directory is renamed, deleted or replaced
    /// after its stream is closed, reopening its path can fail or reach a
    /// different directory. In particular, a symlink inserted into an
    /// intermediate path component can redirect traversal even when
    /// [`CursorBuilder::follow_links`] is disabled. Buffered entries can still
    /// be yielded.
    ///
    /// This setting represents a trade off between scarce resources (file
    /// descriptors), memory and correct handling of file operations by using
    /// a parent file descriptor. Namely, when the maximum number of file
    /// descriptors is reached and a new directory needs to be opened to
    /// continue iteration, then a previous directory handle is closed and
    /// has its unyielded entries stored in memory. In practice, this is a
    /// satisfying trade off because it scales with respect to the depth of
    /// your file tree. Therefore, low values (even 1) are acceptable. However,
    /// if you need to be robust against concurrent changes to the tree during
    /// traversal, then this could be unacceptable.
    ///
    /// When [`CursorBuilder::follow_links`] is enabled, each stream uses two
    /// descriptors, including a handle for loop detection. A limit of `10`
    /// therefore allows at most five open streams with `build`, or four with
    /// `build_at` when it retains a parent handle.
    ///
    /// When following symbolic links, one extra file descriptor may be opened
    /// to resolve a link or check for file system loops.
    ///
    /// Regardless of this setting, the maximum number of open file descriptors
    /// is always proportional to the depth of the directory tree.
    pub fn max_open(mut self, count: usize) -> CursorBuilder {
        self.opt.max_open = count;
        self
    }

    /// Do not descend into directories on a different file system from the
    /// root. Such directories are still yielded.
    ///
    /// # Platform behavior
    ///
    /// This compares device IDs on Unix and WASI Preview 1 and volume serial
    /// numbers on Windows. On WASI Preview 1, filesystem boundaries depend
    /// on the device IDs reported by the runtime.
    ///
    /// On other platforms, enabling this option yields an error when traversal
    /// attempts to descend into the root directory.
    pub fn same_file_system(mut self, yes: bool) -> CursorBuilder {
        self.opt.same_file_system = yes;
        self
    }

    /// Sort the immediate children of each directory before yielding them.
    ///
    /// Both entries have the same depth and share a parent [`Dir`].
    /// Entries that compare equal may be yielded in any order.
    ///
    /// When following links, comparison uses the target's file type and
    /// metadata. Sorting buffers each directory's children in memory. Errors
    /// reading entries or fetching link target metadata are yielded during
    /// collection, before buffered children. Collection resumes on the next
    /// call.
    ///
    /// # Example
    ///
    /// Visit siblings in reverse file-name order.
    ///
    /// ```
    /// # mod doctest_helper {
    /// #     include!(concat!(
    /// #         env!("CARGO_MANIFEST_DIR"),
    /// #         "/src/tests/doctest_helper.rs",
    /// #     ));
    /// # }
    /// # use doctest_helper::setup_tree;
    /// use walkdir::cursor::Cursor;
    ///
    /// let tree = setup_tree("
    /// a.txt
    /// z.txt
    /// ")?;
    /// let mut cursor = Cursor::builder()
    ///     .min_depth(1)
    ///     .sort_by(|a, b| {
    ///         b.dir_entry().file_name().cmp(a.dir_entry().file_name())
    ///     })
    ///     .build(tree.path());
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "z.txt");
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "a.txt");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by<F>(mut self, cmp: F) -> CursorBuilder
    where
        F: FnMut(&CursorEntry<'_>, &CursorEntry<'_>) -> Ordering
            + Send
            + Sync
            + 'static,
    {
        self.opt.sorter = Some(Sorter::Compare(Box::new(cmp)));
        self
    }

    /// Sort the immediate children of each directory by file name.
    ///
    /// See [`CursorBuilder::sort_by`] for buffering and error behavior.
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
    /// use walkdir::cursor::Cursor;
    ///
    /// let tree = setup_tree("
    /// z.txt
    /// a.txt
    /// ")?;
    /// let mut cursor = Cursor::builder()
    ///     .min_depth(1)
    ///     .sort_by_file_name()
    ///     .build(tree.path());
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "a.txt");
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "z.txt");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by_file_name(mut self) -> CursorBuilder {
        self.opt.sorter = Some(Sorter::FileName);
        self
    }

    /// Sort the immediate children of each directory by a key.
    ///
    /// The key may be computed multiple times for each entry. Entries with
    /// equal keys may be yielded in any order. See [`CursorBuilder::sort_by`]
    /// for buffering, link following and error behavior.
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
    /// # use doctest_helper::setup_tree;
    /// use walkdir::cursor::Cursor;
    ///
    /// let tree = setup_tree("
    /// a.txt
    /// z/
    /// ")?;
    /// let mut cursor = Cursor::builder()
    ///     .min_depth(1)
    ///     .sort_by_key(|entry| !entry.dir_entry().file_type().is_dir())
    ///     .build(tree.path());
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "z");
    /// assert_eq!(cursor.next().unwrap()?.dir_entry().file_name(), "a.txt");
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn sort_by_key<K, F>(self, mut key: F) -> CursorBuilder
    where
        F: FnMut(&CursorEntry<'_>) -> K + Send + Sync + 'static,
        K: Ord,
    {
        self.sort_by(move |a, b| key(a).cmp(&key(b)))
    }

    /// Sorts each batch of siblings as owned entries. The callback returns
    /// the same entries in the desired order.
    ///
    /// [`crate::WalkDir::sort_by`] uses this hook to build each owned entry
    /// once and reuse it across comparator calls.
    pub(crate) fn sort_batch<F>(mut self, sort: F) -> CursorBuilder
    where
        F: FnMut(Vec<DirEntry<'static>>) -> Vec<DirEntry<'static>>
            + Send
            + Sync
            + 'static,
    {
        self.opt.sorter = Some(Sorter::Batch(Box::new(sort)));
        self
    }
}

/// A customizable cursor for recursive directory iteration.
///
/// This is a lower level API that is more annoying to use than the higher
/// level API in the crate root. In exchange, you can get the following
/// advantages:
///
/// * Allocation is minimized. That is, while traversal is not allocation free,
/// on average no allocation will be performed per yielded directory entry.
/// This is because a [`DirEntry`] is borrowed from a `Cursor`, and internally,
/// buffers are re-used to amortize any other allocation needed. Some settings,
/// like [`CursorBuilder::max_open`] and [`CursorBuilder::sort_by`], may have a
/// different allocation profile.
/// * Entries can provide a [`Dir`] for their parent directory. Where
/// [`Dir::supports_relative`] returns true, it can be used to access entries
/// even after the parent is renamed.
///
/// With handle-relative operations, both traversal APIs can descend into
/// very long paths while the parent directory handle remains open.
#[derive(Debug)]
pub struct Cursor {
    /// The options to use from `CursorBuilder`.
    opt: Options,
    /// The current entry's path, including the traversal root. Entries
    /// borrow this buffer so we can reuse its allocation while traversing.
    path: PathBuf,
    /// Another scratch buffer used only when invoking a comparator function
    /// for sorting. This ensures that we aren't allocating a brand new
    /// `PathBuf` for every comparator call.
    sort_path: PathBuf,
    /// The base for paths passed to `build_at` and yielded by that cursor.
    root_parent: Option<Dir>,
    /// The root file system ID. Only populated when `opt.same_file_system`
    /// is `true`.
    root_file_system: Option<u64>,
    /// Root metadata and whether it describes a followed symlink.
    root_metadata: Option<(Metadata, bool)>,
    /// The ancestors of the root path.
    ///
    /// This is only populated when `opt.follow_links` is enabled. It contains
    /// the paths (and handles, when `max_open` isn't set) of all of the parent
    /// directories of the root. This is used for checking for loops.
    root_ancestors: Vec<Ancestor>,
    /// The current "state" of directory traversal. This effectively tells
    /// what `Cursor::advance_to_entry` should do on its next call.
    state: State,
    /// The stack of directories we still need to visit. The top frame
    /// supplies the next child. The bottom frame holds the root's children.
    ///
    /// Some of these may be "closed" prematurely and collected into memory
    /// in order to obey the `opt.max_open` setting.
    stack: Vec<Frame>,
    /// Closed frames form a prefix. This is the first open frame, or the
    /// stack length if all streams have been closed.
    ///
    /// This index advances when a frame is evicted and is clamped to the
    /// stack length when a frame is popped.
    oldest_opened: usize,
    /// A free list of internal directory cursor buffers. This amortizes
    /// allocation on Linux and Windows where large buffers are used to store
    /// potentially many directory entries at once.
    free_buffers: Vec<DirCursorBuffer>,
}

impl Cursor {
    /// Creates a new `Cursor` that starts its directory traversal at the given
    /// root path.
    ///
    /// It is legal to pass a path to a regular file instead of a directory.
    /// In the case of a regular file, the `Cursor` will yield exactly one
    /// entry corresponding to that file.
    ///
    /// This is a convenience routine for
    /// [`Cursor::builder().build(..)`](CursorBuilder::build).
    pub fn new<P: Into<PathBuf>>(root: P) -> Cursor {
        Cursor::builder().build(root)
    }

    /// Creates a new `CursorBuilder`.
    ///
    /// This is a convenience routine for [`CursorBuilder::new`].
    pub fn builder() -> CursorBuilder {
        CursorBuilder::new()
    }

    /// Returns the next entry in this cursor.
    ///
    /// The returned [`CursorEntry`] provides the following information.
    ///
    /// * A [`DirEntry`] contains information about the directory entry
    /// itself, such as file type, path, file name and
    /// [depth](DirEntry::depth). It borrows data from this `Cursor` to avoid
    /// extra allocation, but can be converted into an owned directory entry
    /// with [`DirEntry::into_owned`].
    /// * An optional borrowed [`Dir`] for the directory that yielded the
    /// entry. Use it to read metadata, remove files or open files in that
    /// directory. [`Dir::supports_relative`] indicates whether these
    /// operations are resolved through a directory handle.
    ///
    /// One thing to be careful of is that a [`Dir`] isn't always available on
    /// a `CursorEntry`. There are two cases where this happens:
    ///
    /// * The root entry has a parent only when starting the traversal with
    /// [`CursorBuilder::build_at`].
    /// * If the number of open descriptors exceeds
    /// [`CursorBuilder::max_open`], then streams in the traversal's stack
    /// will get closed and collected into memory. This implies the parent
    /// directory is no longer open and thus unavailable to callers. By default
    /// there is no effective limit on open directory streams, so this case
    /// can only occur when the max open option is explicitly configured *and*
    /// is exceeded during traversal.
    ///
    /// # Example
    ///
    /// This prints a simple directory tree:
    ///
    /// ```no_run
    /// use walkdir::cursor::Cursor;
    ///
    /// let mut cursor = Cursor::new("src");
    /// while let Some(result) = cursor.next() {
    ///     let entry = result?.into_dir_entry();
    ///     println!(
    ///         "{} {}",
    ///         "--".repeat(entry.depth()),
    ///         entry.path().display(),
    ///     );
    /// }
    /// # Ok::<(), walkdir::Error>(())
    /// ```
    ///
    /// # Example: using the parent file descriptor
    ///
    /// This shows how to print a file tree along with the size of each file:
    ///
    /// ```no_run
    /// use walkdir::cursor::Cursor;
    ///
    /// // In this example, we skip the root.
    /// // The root doesn't get a parent file
    /// // descriptor. Alternatively, we could
    /// // keep the root and query its metadata
    /// // by path. It depends on your needs.
    /// // Or even better, use
    /// // `CursorBuilder::build_at` to start
    /// // from a parent file descriptor.
    /// let mut cursor = Cursor::builder().min_depth(1).build("src");
    /// while let Some(result) = cursor.next() {
    ///     let entry = result?;
    ///     let parent = entry.parent().expect("parent file descriptor");
    ///     let dir_entry = entry.dir_entry();
    ///     println!(
    ///         "{} {} (size: {} bytes)",
    ///         "--".repeat(dir_entry.depth()),
    ///         dir_entry.path().display(),
    ///         parent.metadata(dir_entry.file_name())?.len(),
    ///     );
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn next<'a>(&'a mut self) -> Option<Result<CursorEntry<'a>, Error>> {
        match self.advance() {
            Ok(true) => Some(Ok(self.current())),
            Ok(false) => None,
            Err(err) => Some(Err(err)),
        }
    }

    /// Skips a directory's remaining contents.
    ///
    /// In the default traversal order, calling this after yielding a
    /// directory skips opening it for traversal. Repeating the call before
    /// advancing the cursor still applies to that same directory. With
    /// contents-first traversal, the call has no effect after yielding a
    /// directory.
    ///
    /// After yielding a file, this skips the remainder of its parent
    /// directory. With contents-first traversal, the skipped directory itself
    /// is still yielded when traversal advances, unless excluded by the
    /// minimum depth.
    ///
    /// If contents-first traversal yields a descent error followed by the
    /// directory, calling this after either result preserves its siblings.
    ///
    /// This does nothing before traversal starts or after it finishes.
    ///
    /// # Example
    ///
    /// With the default traversal order, directories are yielded before
    /// their contents. Use [`DirEntry::is_hidden`] to skip hidden entries,
    /// and prune the subtree when the hidden entry is a directory.
    ///
    /// ```no_run
    /// use walkdir::cursor::Cursor;
    ///
    /// let mut cursor = Cursor::new("src");
    /// while let Some(result) = cursor.next() {
    ///     let entry = result?.into_dir_entry();
    ///     if entry.is_hidden() {
    ///         if entry.file_type().is_dir() {
    ///             cursor.skip_current_dir();
    ///         }
    ///         continue;
    ///     }
    ///     println!("{}", entry.path().display());
    /// }
    /// # Ok::<(), walkdir::Error>(())
    /// ```
    pub fn skip_current_dir(&mut self) {
        if self.skip_entry_subtree() {
            return;
        }
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let previous = std::mem::replace(
            &mut frame.entries,
            Entries::Buffered { remaining: vec![].into_iter(), current: None },
        );
        if let Entries::Streaming(buffer)
        | Entries::Collecting { buffer, .. } = previous
        {
            self.free_buffers.push(buffer);
        }
    }

    /// Handles a skip that applies to a specific directory.
    ///
    /// Returns `true` if this handled the skip without needing to empty the
    /// current stream.
    pub(crate) fn skip_entry_subtree(&mut self) -> bool {
        match self.state {
            State::Descend => {
                self.state = State::AdvancePastDirectory;
                true
            }
            State::AdvancePastDirectory | State::YieldAfterDescentError => {
                true
            }
            State::Start
            | State::ReadDirectory
            | State::AdvancePastEntry
            | State::Done => false,
        }
    }

    /// Advance until the current path and stack describe an entry to yield.
    fn advance(&mut self) -> Result<bool, Error> {
        loop {
            match self.state {
                State::Start => {
                    self.state = State::ReadDirectory;
                    if self.next_root()? {
                        return Ok(true);
                    }
                }
                State::ReadDirectory => {}
                State::Descend => {
                    self.state = State::AdvancePastEntry;
                    if self.stack.is_empty() {
                        self.open_root()?;
                    } else if !self.enter_child()? {
                        continue;
                    }
                }
                State::YieldAfterDescentError => {
                    self.state = State::AdvancePastDirectory;
                    return Ok(true);
                }
                State::AdvancePastEntry | State::AdvancePastDirectory => {
                    if !self.stack.is_empty() {
                        self.path.pop();
                    }
                    self.state = State::ReadDirectory;
                }
                State::Done => return Ok(false),
            }
            let depth = self.stack.len();
            let Some(frame) = self.stack.last_mut() else {
                self.root_parent = None;
                self.state = State::Done;
                return Ok(false);
            };

            if let Some(sorter) = self.opt.sorter.as_mut() {
                if let Some(buffer) = frame.sort(
                    sorter,
                    &mut self.path,
                    &mut self.sort_path,
                    depth,
                    self.opt.follow_links,
                )? {
                    self.free_buffers.push(buffer);
                }
            }

            if !frame.advance().with_depth(depth).with_path(&self.path)? {
                self.pop();
                self.state = State::AdvancePastDirectory;
                if self.opt.contents_first
                    && self.stack.len() >= self.opt.min_depth
                {
                    // The parent frame still holds this directory's entry.
                    return Ok(true);
                }
                continue;
            }

            // The top frame holds this entry, even if `make_room` closes it.
            let frame_index = depth - 1;
            let (dent, followed) = self.stack[frame_index].current();
            let name = dent.file_name();
            if name == "." || name == ".." {
                continue;
            }
            self.path.push(name);
            self.state = State::AdvancePastEntry;

            if self.opt.follow_links
                && !followed
                && dent.file_type().is_symlink()
            {
                self.make_room();
                let (dent, _) = self.stack[frame_index].current();
                let metadata = match self.stack[frame_index].dir() {
                    Some(dir) => dir.metadata(dent.file_name()),
                    None => self.path_metadata(true),
                }
                .with_depth(depth)
                .with_path(&self.path)?;
                self.stack[frame_index].followed = Some(metadata);
            }

            let (dent, followed) = self.stack[frame_index].current();
            let yield_entry = depth >= self.opt.min_depth;
            if dent.file_type().is_dir() {
                // Followed links still need a loop check at the depth limit.
                let open = depth < self.opt.max_depth || followed;
                let state = if !open {
                    State::AdvancePastDirectory
                } else if !self.opt.contents_first && yield_entry {
                    State::Descend
                } else {
                    match self.enter_child() {
                        Ok(true) => continue,
                        Ok(false) => State::AdvancePastDirectory,
                        Err(err) => {
                            if yield_entry {
                                self.state = State::YieldAfterDescentError;
                            }
                            return Err(err);
                        }
                    }
                };
                if yield_entry {
                    self.state = state;
                }
            }
            if yield_entry {
                return Ok(true);
            }
        }
    }

    #[inline(never)]
    fn next_root(&mut self) -> Result<bool, Error> {
        if self.root_parent.is_some()
            && (self.path.file_name() != Some(self.path.as_os_str())
                || self.path.as_os_str().as_encoded_bytes().contains(&0))
        {
            return Err(Error::from_path(
                0,
                self.path.clone(),
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the traversal root must be a single file name",
                ),
            ));
        }

        let mut metadata =
            self.path_metadata(false).with_depth(0).with_path(&self.path)?;
        let root_type = metadata.file_type();
        let follow_root_link =
            self.opt.follow_root_links && root_type.is_symlink();
        let target_type = if follow_root_link {
            let target = self
                .path_metadata(true)
                .with_depth(0)
                .with_path(&self.path)?;
            let file_type = target.file_type();
            if self.opt.follow_links {
                metadata = target;
            }
            file_type
        } else {
            root_type
        };
        // Yielding the root must not need another descriptor when the open
        // streams already use the entire limit.
        self.root_metadata =
            Some((metadata, follow_root_link && self.opt.follow_links));

        let yield_root = self.opt.min_depth == 0;
        if self.opt.max_depth == 0 || !target_type.is_dir() {
            if yield_root {
                self.state = State::AdvancePastEntry;
            }
            return Ok(yield_root);
        }
        if !self.opt.contents_first && yield_root {
            self.state = State::Descend;
            return Ok(true);
        }
        if let Err(err) = self.open_root() {
            if yield_root {
                self.state = State::YieldAfterDescentError;
            }
            return Err(err);
        }
        Ok(false)
    }

    fn open_root(&mut self) -> Result<(), Error> {
        if self.opt.follow_links && self.root_parent.is_none() {
            self.root_ancestors = Ancestor::above_root(
                &self.path,
                self.opt.max_open == usize::MAX,
            );
        }

        let dir = Dir::open_for_traversal(
            self.root_parent.as_ref(),
            &self.path,
            self.opt.follow_root_links,
        )
        .with_depth(0)
        .with_path(&self.path)?;
        let handle =
            self.dir_handle(&dir).with_depth(0).with_path(&self.path)?;

        if self.opt.same_file_system {
            self.root_file_system = Some(
                dir.file_system_id().with_depth(0).with_path(&self.path)?,
            );
        }
        self.push(
            dir.into_cursor().with_depth(0).with_path(&self.path)?,
            handle,
        );

        Ok(())
    }

    /// Borrow the entry prepared by a successful advance.
    fn current(&self) -> CursorEntry<'_> {
        if let Some(frame) = self.stack.last() {
            return frame.entry(self.stack.len(), &self.path);
        }
        let (metadata, follow_link) = self
            .root_metadata
            .as_ref()
            .expect("root metadata is initialized before yielding the root");
        let dir_entry = imp::DirEntry::from_root(&self.path, &metadata.0);
        CursorEntry::new(
            self.root_parent.as_ref(),
            dir_entry,
            0,
            &self.path,
            *follow_link,
        )
    }

    fn path_metadata(&self, follow: bool) -> io::Result<Metadata> {
        match self.root_parent {
            Some(ref parent) if follow => parent.metadata(&self.path),
            Some(ref parent) => parent.symlink_metadata(&self.path),
            None => Metadata::from_path(&self.path, follow),
        }
    }

    fn check_loop(&self, handle: &Handle) -> Result<(), Error> {
        let depth = self.stack.len();
        let ancestors = self
            .stack
            .iter()
            .rev()
            .zip(self.path.ancestors().skip(1))
            .map(|(frame, path)| (frame.handle.as_ref(), path))
            .chain(self.root_ancestors.iter().map(|ancestor| {
                (ancestor.handle.as_ref(), ancestor.path.as_path())
            }));
        for (cached, path) in ancestors {
            let reopened;
            let ancestor = match cached {
                Some(ancestor) => ancestor,
                None => {
                    reopened = match self.root_parent {
                        Some(ref parent) => parent.same_file_handle_at(path),
                        None => Handle::from_path(path),
                    }
                    .with_depth(depth)
                    .with_path(&self.path)?;
                    &reopened
                }
            };
            if ancestor == handle {
                return Err(Error::from_loop(depth, path, &self.path));
            }
        }
        if let Some(ref parent) = self.root_parent {
            let ancestor = parent
                .same_file_handle()
                .with_depth(depth)
                .with_path(&self.path)?;
            if &ancestor == handle {
                return Err(Error::from_loop(
                    depth,
                    Path::new("."),
                    &self.path,
                ));
            }
        }
        Ok(())
    }

    /// Open a child and push its frame if traversal can descend into it.
    ///
    /// Returns `true` when a child directory has been pushed on to the
    /// stack. It might not be if it exceeds the depth limit or isn't on the
    /// same file system (when that option is enabled).
    fn enter_child(&mut self) -> Result<bool, Error> {
        let depth = self.stack.len();
        let (dir, handle) = self.open_child()?;
        if depth >= self.opt.max_depth
            || !self
                .is_same_file_system(&dir)
                .with_depth(depth)
                .with_path(&self.path)?
        {
            return Ok(false);
        }
        self.push(
            dir.into_cursor().with_depth(depth).with_path(&self.path)?,
            handle,
        );
        Ok(true)
    }

    fn open_child(&mut self) -> Result<(Dir, Option<Handle>), Error> {
        self.make_room();
        let depth = self.stack.len();
        let frame = self.stack.last().expect("a child has a parent frame");
        let (dent, followed) = frame.current();
        let (parent, path) = match frame.dir() {
            Some(dir) => (Some(dir), Path::new(dent.file_name())),
            None => (self.root_parent.as_ref(), self.path.as_path()),
        };
        let open = |follow| Dir::open_for_traversal(parent, path, follow);
        // Try a no-follow open for entries recorded as directories. On
        // handle-based backends, success means we opened the final path
        // component directly, so we can skip the ancestor scan.
        //
        // A failure may mean the directory was replaced by a symlink.
        // If the caller allows following links, retry with following
        // enabled and check the opened target for loops.
        let (dir, check_loop) = if followed {
            (open(true), true)
        } else {
            match open(false) {
                Err(_) if self.opt.follow_links => (open(true), true),
                dir => (dir, false),
            }
        };
        let dir = dir.with_depth(depth).with_path(&self.path)?;
        let handle =
            self.dir_handle(&dir).with_depth(depth).with_path(&self.path)?;
        if let (true, Some(handle)) = (check_loop, handle.as_ref()) {
            self.check_loop(handle)?;
        }
        Ok((dir, handle))
    }

    fn dir_handle(&self, dir: &Dir) -> io::Result<Option<Handle>> {
        if self.opt.follow_links {
            dir.same_file_handle().map(Some)
        } else {
            Ok(None)
        }
    }

    fn is_same_file_system(&self, dir: &Dir) -> io::Result<bool> {
        match self.root_file_system {
            None => Ok(true),
            Some(root) => dir.file_system_id().map(|id| id == root),
        }
    }

    fn push(&mut self, cursor: DirCursor, handle: Option<Handle>) {
        let mut buffer = self.new_cursor_buffer();
        buffer.reset();

        let entries = if self.opt.sorter.is_some() {
            Entries::Collecting { buffer, entries: vec![] }
        } else {
            Entries::Streaming(buffer)
        };
        self.stack.push(Frame {
            cursor: Some(cursor),
            entries,
            followed: None,
            handle,
        });
        self.state = State::ReadDirectory;
    }

    fn pop(&mut self) {
        if let Some(frame) = self.stack.pop() {
            match frame.entries {
                Entries::Streaming(buffer)
                | Entries::Collecting { buffer, .. } => {
                    self.free_buffers.push(buffer);
                }
                Entries::Buffered { .. } => {}
            }
        }
        self.oldest_opened = self.oldest_opened.min(self.stack.len());
    }

    fn make_room(&mut self) {
        let open = self.stack.len() - self.oldest_opened;
        let descriptors_per_stream = if self.opt.follow_links { 2 } else { 1 };
        if open < self.opt.max_open / descriptors_per_stream {
            return;
        }
        if let Some(buffer) = self.stack[self.oldest_opened].close() {
            self.free_buffers.push(buffer);
        }
        self.oldest_opened += 1;
    }

    fn new_cursor_buffer(&mut self) -> DirCursorBuffer {
        self.free_buffers.pop().unwrap_or_else(|| DirCursorBuffer::new())
    }
}

/// The cursor's position and what to do when it next advances.
///
/// In `ReadDirectory`, `path` names the directory on top of the stack. In
/// `Descend`, `YieldAfterDescentError` and both `AdvancePast` states, `path`
/// names the entry held by the top frame, or the root if the stack is empty.
///
/// | State                           | On advance |
/// | ------------------------------- | --------------------------------------------------------- |
/// | `Start`                         | Read root metadata, then yield the root or start reading. |
/// | `ReadDirectory`                 | Read a child, pop an exhausted frame, or finish. |
/// | `Descend`                       | The previous `next()` yielded this directory. Try to open it to read its children. |
/// | `YieldAfterDescentError`        | Yield the directory without descending. |
/// | `AdvancePastEntry`              | Pop a child's name, then read its siblings. |
/// | `AdvancePastDirectory`          | Pop a directory's name, then read its siblings. |
/// | `Done`                          | Return exhaustion. |
///
/// Appending a child's name puts the cursor in `AdvancePastEntry`. This
/// also serves as a fallback if opening a directory fails. Opening a stream
/// switches to `ReadDirectory`. Exhausting a stream pops its frame and
/// switches to `AdvancePastDirectory`. If descent fails in contents-first
/// order and the directory is within the depth range,
/// `YieldAfterDescentError` keeps the entry available for the next call.
///
/// Both `AdvancePast` states resume in the enclosing directory on `next()`.
/// They differ if the caller invokes `skip_current_dir()` first. After a
/// file, `AdvancePastEntry` lets the caller skip the rest of the enclosing
/// directory. `AdvancePastDirectory` records that a directory's contents
/// have been read or skipped, so the call leaves its siblings available.
///
/// Calling `skip_current_dir()` in `Descend` cancels descent and switches to
/// `AdvancePastDirectory`, so repeated calls keep preserving
/// siblings. In `YieldAfterDescentError`, the call keeps the directory queued
/// to be yielded. In `ReadDirectory`, it skips the rest of the current
/// frame, if there is one.
#[derive(Debug)]
enum State {
    Start,
    ReadDirectory,
    Descend,
    YieldAfterDescentError,
    AdvancePastEntry,
    AdvancePastDirectory,
    Done,
}

#[derive(Debug)]
struct Ancestor {
    path: PathBuf,
    handle: Option<Handle>,
}

impl Ancestor {
    /// Record physical ancestors above the root. Inaccessible ancestors are
    /// ignored, since traversal cannot descend into them.
    fn above_root(root: &Path, keep_handles: bool) -> Vec<Ancestor> {
        let Ok(root) = root.canonicalize() else {
            return vec![];
        };
        root.ancestors()
            .skip(1)
            .filter_map(|path| {
                let handle = Handle::from_path(path).ok()?;
                Some(Ancestor {
                    path: path.to_path_buf(),
                    handle: keep_handles.then_some(handle),
                })
            })
            .collect()
    }
}

/// Represent an entry returned by [`Cursor::next`].
///
/// A `CursorEntry` provides a [`DirEntry`] and, when available, a [`Dir`]
/// for its parent. [`Dir::supports_relative`] indicates whether the
/// parent can resolve relative paths after a rename.
///
/// The lifetime parameter `'a` comes from the borrow of the [`Cursor`]. To
/// keep an entry across cursor advances, use [`CursorEntry::into_dir_entry`]
/// followed by [`DirEntry::into_owned`].
#[derive(Debug)]
pub struct CursorEntry<'a> {
    parent: Option<&'a Dir>,
    dir_entry: DirEntry<'a>,
}

impl<'a> CursorEntry<'a> {
    /// Borrows the parent directory containing this entry.
    ///
    /// For the root entry, this returns the parent supplied to
    /// [`CursorBuilder::build_at`], if any. For other entries, this returns
    /// `None` if the parent stream was closed to respect
    /// [`CursorBuilder::max_open`]. Use [`Dir::try_clone`] to keep a directory
    /// after releasing the borrow of this entry.
    pub fn parent(&self) -> Option<&Dir> {
        self.parent
    }

    /// Returns the [depth of the directory entry](DirEntry::depth).
    #[cfg(test)]
    pub(crate) fn depth(&self) -> usize {
        self.dir_entry.depth()
    }

    /// Borrows the directory entry.
    pub fn dir_entry(&self) -> &DirEntry<'a> {
        &self.dir_entry
    }

    /// Moves out the directory entry, which can still borrow from the cursor.
    /// Use [`DirEntry::into_owned`] to keep it across cursor advances.
    pub fn into_dir_entry(self) -> DirEntry<'a> {
        self.dir_entry
    }

    /// Returns the [path of the directory entry](DirEntry::path).
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        self.dir_entry.path()
    }

    /// Read this entry's metadata, following links if configured on the
    /// cursor.
    #[cfg(test)]
    pub(crate) fn metadata(&self) -> io::Result<Metadata> {
        let follow_link = self.dir_entry.follow_link;
        match self.parent {
            Some(parent) if follow_link => {
                parent.metadata(self.dir_entry.file_name())
            }
            Some(parent) => {
                parent.symlink_metadata(self.dir_entry.file_name())
            }
            None => Metadata::from_path(self.path(), follow_link),
        }
    }

    fn new(
        parent: Option<&'a Dir>,
        dir_entry: imp::DirEntry<'a>,
        depth: usize,
        path: &'a Path,
        follow_link: bool,
    ) -> CursorEntry<'a> {
        CursorEntry {
            parent,
            dir_entry: DirEntry::new(
                dir_entry,
                depth,
                path.into(),
                follow_link,
            ),
        }
    }
}

/// A directory on the traversal stack and the state of its child iteration.
///
/// The frame stays on the stack while the cursor visits a child's subtree.
/// It retains that child's entry so the cursor can yield the directory on
/// return in contents-first order. The frame is popped when its children
/// have been exhausted.
///
/// An open frame owns its directory reader and can resolve children relative
/// to the open directory. Eviction closes the reader and retains the
/// current and remaining children in memory. See [`Entries`] for the
/// storage transitions.
#[derive(Debug)]
struct Frame {
    cursor: Option<DirCursor>,
    entries: Entries,
    /// Target metadata for a link resolved after advancing to it.
    followed: Option<Metadata>,
    /// Identity of this open directory, used only when following links.
    handle: Option<Handle>,
}

impl Frame {
    /// Finish collecting and sorting this directory before yielding children.
    /// An error leaves collected entries intact for the next call.
    /// Returns the reader buffer when it can be reused by another directory.
    fn sort(
        &mut self,
        sorter: &mut Sorter,
        path: &mut PathBuf,
        sort_path: &mut PathBuf,
        depth: usize,
        follow_links: bool,
    ) -> Result<Option<DirCursorBuffer>, Error> {
        let Entries::Collecting { ref mut buffer, ref mut entries } =
            self.entries
        else {
            return Ok(None);
        };
        let Some(ref mut cursor) = self.cursor else {
            unreachable!("a collecting directory is still open");
        };
        while cursor.advance(buffer).with_depth(depth).with_path(path)? {
            let entry = buffer.current();
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let followed = follow_links && entry.file_type().is_symlink();
            let entry = if followed {
                let target = cursor.dir().metadata(name).map_err(|err| {
                    Error::from_path(depth, path.join(name), err)
                })?;
                entry.with_metadata(&target.0)
            } else {
                entry
            };
            entries.push(BufferedEntry::new(entry, followed));
        }

        sorter.sort(entries, cursor.dir(), path, sort_path, depth);

        let remaining = std::mem::take(entries)
            .into_iter()
            .map(Ok)
            .collect::<Vec<_>>()
            .into_iter();
        let previous = std::mem::replace(
            &mut self.entries,
            Entries::Buffered { remaining, current: None },
        );
        match previous {
            Entries::Collecting { buffer, .. } => Ok(Some(buffer)),
            _ => unreachable!("only a collecting directory can be sorted"),
        }
    }

    fn advance(&mut self) -> io::Result<bool> {
        self.followed = None;
        match &mut self.entries {
            Entries::Streaming(buffer) => match &mut self.cursor {
                Some(cursor) => cursor.advance(buffer),
                None => unreachable!("a streaming directory is still open"),
            },
            Entries::Buffered { remaining, current } => {
                *current = None;
                *current = remaining.next().transpose()?;
                Ok(current.is_some())
            }
            Entries::Collecting { .. } => {
                unreachable!("directory must be sorted before advancing")
            }
        }
    }

    fn current(&self) -> (imp::DirEntry<'_>, bool) {
        let (entry, followed) = match &self.entries {
            Entries::Streaming(buffer) => (buffer.current(), false),
            Entries::Buffered { current, .. } => {
                let current = current
                    .as_ref()
                    .expect("no current buffered directory entry");
                (current.dir_entry.borrowed(), current.followed)
            }
            Entries::Collecting { .. } => {
                unreachable!("directory must be sorted before borrowing")
            }
        };
        match &self.followed {
            None => (entry, followed),
            Some(metadata) => (entry.with_metadata(&metadata.0), true),
        }
    }

    fn entry<'a>(&'a self, depth: usize, path: &'a Path) -> CursorEntry<'a> {
        let (entry, followed) = self.current();
        CursorEntry::new(self.dir(), entry, depth, path, followed)
    }

    fn dir(&self) -> Option<&Dir> {
        self.cursor.as_ref().map(DirCursor::dir)
    }

    /// Preserve the current entry and buffer the rest before closing.
    /// Eviction only occurs after advancing to a child, so a current entry
    /// is available.
    fn close(&mut self) -> Option<DirCursorBuffer> {
        let mut cursor = self.cursor.take()?;
        self.handle = None;
        let buffer = match &mut self.entries {
            Entries::Streaming(buffer) => buffer,
            Entries::Buffered { .. } => return None,
            Entries::Collecting { .. } => {
                unreachable!(
                    "only directories with a current child are closed"
                )
            }
        };
        let current = Some(BufferedEntry::new(buffer.current(), false));
        let mut remaining = vec![];
        loop {
            match cursor.advance(buffer) {
                Ok(false) => break,
                Ok(true) => {
                    let entry = buffer.current();
                    let name = entry.file_name();
                    if name != "." && name != ".." {
                        remaining.push(Ok(BufferedEntry::new(entry, false)));
                    }
                }
                Err(err) => remaining.push(Err(err)),
            }
        }
        let previous = std::mem::replace(
            &mut self.entries,
            Entries::Buffered { remaining: remaining.into_iter(), current },
        );
        match previous {
            Entries::Streaming(buffer) => Some(buffer),
            _ => unreachable!("only a streaming directory needs buffering"),
        }
    }
}

/// How a stack frame stores the children of one directory.
///
/// | State        | How it advances |
/// | ------------ | --------------- |
/// | `Streaming`  | Read the next child into the reusable reader buffer. |
/// | `Collecting` | Read all children to sort before yielding any. |
/// | `Buffered`   | Take the next entry or error from `remaining`. |
///
/// A frame starts in `Streaming`, or in `Collecting` when sorting is
/// enabled. A read or link resolution error during collection leaves the
/// collected entries in place so the next call can resume. Once sorting
/// succeeds, the frame becomes `Buffered` and keeps its directory handle for
/// relative operations.
///
/// Evicting a `Streaming` frame preserves its current child and drains the
/// rest of the stream into `Buffered`, keeping read errors in order with the
/// entries. Evicting an already `Buffered` frame drops its open directory
/// and any handle used for loop checks, leaving its entries in place. Both
/// sorting and draining release the reader buffer for reuse.
///
/// Skipping the rest of a frame replaces its entries with an empty
/// `Buffered` state. The next advance exhausts the frame as usual.
#[derive(Debug)]
enum Entries {
    Streaming(DirCursorBuffer),
    Collecting {
        buffer: DirCursorBuffer,
        entries: Vec<BufferedEntry>,
    },
    Buffered {
        remaining: std::vec::IntoIter<io::Result<BufferedEntry>>,
        /// The entry most recently read, retained while visiting its subtree.
        /// Advancing the frame clears it before reading the next result.
        current: Option<BufferedEntry>,
    },
}

/// A child entry that owns its file name and can outlive the reader buffer.
/// The cursor supplies the path and depth when it borrows the entry to yield.
#[derive(Debug)]
struct BufferedEntry {
    dir_entry: imp::DirEntry<'static>,
    /// Whether the stored entry describes a symbolic link's target. Its
    /// file name still names the link. A target resolved during streaming
    /// stays in `Frame::followed` when the stream is evicted.
    followed: bool,
}

impl BufferedEntry {
    fn new(dir_entry: imp::DirEntry<'_>, followed: bool) -> BufferedEntry {
        BufferedEntry { dir_entry: dir_entry.into_owned(), followed }
    }
}

#[derive(Debug)]
struct Options {
    follow_links: bool,
    follow_root_links: bool,
    max_open: usize,
    min_depth: usize,
    max_depth: usize,
    sorter: Option<Sorter>,
    contents_first: bool,
    same_file_system: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            follow_links: false,
            follow_root_links: true,
            max_open: usize::MAX,
            min_depth: 0,
            max_depth: usize::MAX,
            sorter: None,
            contents_first: false,
            same_file_system: false,
        }
    }
}

/// Orders a directory's buffered children before traversal yields them.
enum Sorter {
    /// Set by [`CursorBuilder::sort_by_file_name`]. Compares buffered
    /// names directly without constructing entry paths.
    FileName,
    /// Set by [`CursorBuilder::sort_by`]. Each comparison borrows two
    /// entries and gives the comparator access to their parent directory.
    Compare(
        Box<
            dyn FnMut(&CursorEntry<'_>, &CursorEntry<'_>) -> Ordering
                + Send
                + Sync
                + 'static,
        >,
    ),
    /// Set by [`CursorBuilder::sort_batch`] for [`crate::WalkDir::sort_by`].
    /// The batch owns each entry's full path for the duration of the sort.
    Batch(
        Box<
            dyn FnMut(Vec<DirEntry<'static>>) -> Vec<DirEntry<'static>>
                + Send
                + Sync
                + 'static,
        >,
    ),
}

impl Sorter {
    fn sort(
        &mut self,
        entries: &mut Vec<BufferedEntry>,
        dir: &Dir,
        path: &mut PathBuf,
        sort_path: &mut PathBuf,
        depth: usize,
    ) {
        if entries.len() < 2 {
            return;
        }
        match self {
            Sorter::FileName => {
                entries.sort_unstable_by(|a, b| {
                    a.dir_entry.file_name().cmp(b.dir_entry.file_name())
                });
            }
            Sorter::Compare(compare) => {
                let parent = Some(dir);
                sort_path.clear();
                sort_path.push(&*path);
                entries.sort_unstable_by(|a, b| {
                    path.push(a.dir_entry.file_name());
                    sort_path.push(b.dir_entry.file_name());
                    let order = compare(
                        &CursorEntry::new(
                            parent,
                            a.dir_entry.borrowed(),
                            depth,
                            path,
                            a.followed,
                        ),
                        &CursorEntry::new(
                            parent,
                            b.dir_entry.borrowed(),
                            depth,
                            sort_path,
                            b.followed,
                        ),
                    );
                    path.pop();
                    sort_path.pop();
                    order
                });
            }
            Sorter::Batch(sort) => {
                let batch = std::mem::take(entries)
                    .into_iter()
                    .map(|entry| {
                        let name = entry.dir_entry.file_name();
                        let mut child = PathBuf::with_capacity(
                            path.as_os_str().len() + name.len() + 1,
                        );
                        child.push(path.as_path());
                        child.push(name);
                        DirEntry::new(
                            entry.dir_entry,
                            depth,
                            child.into(),
                            entry.followed,
                        )
                    })
                    .collect();
                *entries = sort(batch)
                    .into_iter()
                    .map(|entry| BufferedEntry {
                        dir_entry: entry.inner,
                        followed: entry.follow_link,
                    })
                    .collect();
            }
        }
    }
}

impl fmt::Debug for Sorter {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "<sort function>")
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::{Cursor, Entries};
    use crate::tests::util::TempDir;

    #[test]
    fn buffered_read_error() {
        let tmpdir = TempDir::new();
        tmpdir.mkdirp("a");
        tmpdir.touch_all(&["a/leaf", "z"]);
        let mut cursor = Cursor::builder()
            .max_open(1)
            .contents_first(true)
            .sort_by(|a, b| a.path().cmp(b.path()))
            .build(tmpdir.path());
        assert_eq!(
            cursor.next().unwrap().unwrap().path(),
            tmpdir.join("a/leaf")
        );
        // Model a read error collected while draining the closed root stream.
        let Entries::Buffered { remaining, .. } = &mut cursor.stack[0].entries
        else {
            panic!("root stream should have been buffered");
        };
        let mut pending = vec![Err(io::Error::other("read failed"))];
        pending.extend(remaining.by_ref());
        *remaining = pending.into_iter();
        insta::assert_snapshot!(
            tmpdir.snapshot().parent(true).sort(false).recursive(&mut cursor),
            @r#"
              dir "a" parent=false
              error ".: i/o error for operation: read failed"
              file "z" parent=false
            dir "." parent=false
            "#,
        );
        assert!(cursor.next().is_none());
    }
}
