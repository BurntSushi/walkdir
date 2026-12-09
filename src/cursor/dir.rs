use std::{
    borrow::{BorrowMut, Cow},
    ffi::OsStr,
    fs::File,
    io,
    path::Path,
};

cfg_select! {
    target_os = "linux" => {
        pub(crate) use crate::os::linux as imp;
    }
    any(unix, all(target_os = "wasi", target_env = "p1")) => {
        pub(crate) use crate::os::unix as imp;
    }
    windows => {
        pub(crate) use crate::os::windows as imp;
    }
    _ => {
        // This just defers to using paths everywhere
        // and std's implementation of `std::fs::read_dir`.
        pub(crate) use crate::os::common as imp;
    }
}

use crate::{FileType, Metadata, OpenOptions, Permissions};

/// Represents a single directory.
///
/// # Platform specific behavior
///
/// Wherever possible, this is represented internally by a directory handle
/// or file descriptor. This in turn allows operations like accessing metadata
/// of a child to be robust with respect to Time-Of-Check-Time-Of-Use (TOCTOU)
/// errors.
///
/// With that said, not all platforms support the necessary system calls to
/// make this work. When the necessary system calls are not available, this
/// library will store an absolute path instead of a handle or descriptor.
///
/// Linux, macOS, Windows and WASI Preview 1 support handle-relative operations.
///
/// Where `Dir` stores a native descriptor or handle, it implements the
/// platform's standard I/O traits for borrowing and transferring ownership.
/// When constructing a `Dir` this way, use a descriptor or handle opened for
/// a directory with the access rights its operations need.
#[derive(Debug)]
pub struct Dir(pub(crate) imp::Dir);

impl Dir {
    /// Opens a directory at the given path in read-only mode.
    ///
    /// # Errors
    ///
    /// If there was a problem opening the directory, or if the given path
    /// contains a `NUL` byte, then an error is returned.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open<P: AsRef<Path>>(path: P) -> io::Result<Dir> {
        Dir::open_with(path, OpenOptions::new().read(true))
    }

    /// Opens a directory using the given options.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory cannot be opened or the options
    /// are invalid. The options must request the access needed for later
    /// operations.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{cursor::Dir, OpenOptions};
    ///
    /// let dir = Dir::open_with("foo", OpenOptions::new().read(true))?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_with<P: AsRef<Path>>(
        path: P,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        imp::Dir::open_with(path.as_ref(), &opts.0).map(Dir)
    }

    /// Creates another handle to this directory with the same access rights.
    ///
    /// The clone remains usable after this handle is dropped. On platforms
    /// that store a path instead of a handle, this copies the stored path.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory handle cannot be duplicated. On
    /// WASI Preview 1, this returns [`io::ErrorKind::Unsupported`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let cloned = dir.try_clone()?;
    /// drop(dir);
    /// assert!(cloned.self_metadata()?.is_dir());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn try_clone(&self) -> io::Result<Dir> {
        self.0.try_clone().map(Dir)
    }

    /// Reads metadata for this directory itself, using its handle where
    /// available.
    ///
    /// # Errors
    ///
    /// Returns an error if the metadata cannot be read.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let metadata = dir.self_metadata()?;
    /// assert!(metadata.is_dir());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn self_metadata(&self) -> io::Result<Metadata> {
        self.0.self_metadata().map(Metadata)
    }

    /// Opens a file in read-only mode relative to this directory.
    ///
    /// Symbolic links are followed. Absolute paths are used as given.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let file = dir.open_file("bar.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_file<P: AsRef<Path>>(&self, path: P) -> io::Result<File> {
        self.open_file_with(path, OpenOptions::new().read(true))
    }

    /// Opens a file relative to this directory using the given options.
    ///
    /// Absolute paths are used as given.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be opened or the options are
    /// invalid. See [`OpenOptions`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{cursor::Dir, OpenOptions};
    ///
    /// let dir = Dir::open("foo")?;
    /// let mut options = OpenOptions::new();
    /// options.write(true).create_new(true);
    /// let file = dir.open_file_with("bar.txt", &options)?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_file_with<P: AsRef<Path>>(
        &self,
        path: P,
        opts: &OpenOptions,
    ) -> io::Result<File> {
        self.0.open_file_with(path.as_ref(), &opts.0)
    }

    /// Removes a file relative to this directory.
    ///
    /// Absolute paths are used as given. A symbolic link is removed without
    /// removing its target. Directories cannot be removed with this method.
    ///
    /// # Platform behavior
    ///
    /// On Windows, this excludes symbolic links to directories. Removal may be
    /// delayed until any open handles to the file are closed.
    ///
    /// # Errors
    ///
    /// Returns an error if the file does not exist or cannot be removed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// dir.remove_file("bar.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn remove_file<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        self.0.remove_file(path.as_ref())
    }

    /// Renames an entry from `from`, relative to this directory, to `to`,
    /// relative to `to_dir`.
    ///
    /// Symbolic links themselves are renamed. Absolute paths are used as
    /// given. An existing destination is replaced when the platform permits
    /// it, and both paths must be on the same filesystem.
    ///
    /// # Errors
    ///
    /// Returns an error if either path is empty or the entry cannot be
    /// renamed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let source = Dir::open("source")?;
    /// let destination = Dir::open("destination")?;
    /// source.rename("old.txt", &destination, "new.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(
        &self,
        from: P,
        to_dir: &Dir,
        to: Q,
    ) -> io::Result<()> {
        let (from, to) = (from.as_ref(), to.as_ref());
        if from.as_os_str().is_empty() || to.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "rename paths cannot be empty",
            ));
        }
        self.0.rename(from, &to_dir.0, to)
    }

    /// Creates a directory relative to this directory.
    ///
    /// Absolute paths are used as given. Parent directories must already
    /// exist.
    ///
    /// # Errors
    ///
    /// Returns an error if the path already exists, is empty, contains a `NUL`
    /// byte, or the directory cannot be created.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// dir.create_dir("bar")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn create_dir<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        let path = path.as_ref();
        if path.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "create_dir path cannot be empty",
            ));
        }
        self.0.create_dir(path)
    }

    /// Opens a directory in read-only mode relative to this directory.
    ///
    /// # Errors
    ///
    /// If there was a problem opening the directory, or if the given path
    /// contains a `NUL` byte, then an error is returned.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let child = dir.open_dir("bar")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_dir<P: AsRef<Path>>(&self, path: P) -> io::Result<Dir> {
        self.open_dir_with(path, OpenOptions::new().read(true))
    }

    /// Opens a directory relative to this directory using the given options.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory cannot be opened or the options are
    /// invalid. See [`Dir::open_with`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{cursor::Dir, OpenOptions};
    ///
    /// let dir = Dir::open("foo")?;
    /// let child = dir.open_dir_with("bar", OpenOptions::new().read(true))?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_dir_with<P: AsRef<Path>>(
        &self,
        path: P,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        self.0.open_dir_with(path.as_ref(), &opts.0).map(Dir)
    }

    pub(crate) fn open_for_traversal(
        parent: Option<&Dir>,
        path: &Path,
        follow: bool,
    ) -> io::Result<Dir> {
        if !follow {
            return imp::Dir::open_nofollow(parent.map(|dir| &dir.0), path)
                .map(Dir);
        }
        match parent {
            Some(dir) => dir.open_dir(path),
            None => Dir::open(path),
        }
    }

    /// Removes an empty directory relative to this directory.
    ///
    /// Absolute paths are used as given.
    ///
    /// # Platform behavior
    ///
    /// On Unix, symbolic links to directories are rejected. On Windows, the
    /// link itself is removed without removing its target. Removal may be
    /// delayed until any open handles to the directory are closed.
    ///
    /// # Errors
    ///
    /// Returns an error if the path is empty, does not name a directory,
    /// or the directory is not empty or cannot be removed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// dir.remove_dir("bar")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn remove_dir<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        let path = path.as_ref();
        if path.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "remove_dir path cannot be empty",
            ));
        }
        self.0.remove_dir(path)
    }

    /// Fetches metadata for the path relative to this directory.
    ///
    /// This always follows symlinks.
    ///
    /// # Errors
    ///
    /// If there was a problem opening the directory, or if the given path
    /// contains a `NUL` byte, then an error is returned.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let metadata = dir.metadata("bar.txt")?;
    /// assert!(metadata.is_file());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn metadata<P: AsRef<Path>>(&self, path: P) -> io::Result<Metadata> {
        self.0.metadata(path.as_ref()).map(Metadata)
    }

    /// Fetches metadata for the path relative to this directory.
    ///
    /// This never follows symlinks.
    ///
    /// # Errors
    ///
    /// If there was a problem opening the directory, or if the given path
    /// contains a `NUL` byte, then an error is returned.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let metadata = dir.symlink_metadata("bar-link")?;
    /// assert!(metadata.is_symlink());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn symlink_metadata<P: AsRef<Path>>(
        &self,
        path: P,
    ) -> io::Result<Metadata> {
        self.0.symlink_metadata(path.as_ref()).map(Metadata)
    }

    /// Changes the permissions of a path relative to this directory.
    ///
    /// Symbolic links are followed. Absolute paths are used as given.
    /// Returns an error if the path cannot be resolved or its permissions
    /// cannot be changed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::Dir;
    ///
    /// let dir = Dir::open("foo")?;
    /// let mut permissions = dir.metadata("bar.txt")?.permissions();
    /// permissions.set_readonly(true);
    /// dir.set_permissions("bar.txt", permissions)?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn set_permissions<P: AsRef<Path>>(
        &self,
        path: P,
        permissions: Permissions,
    ) -> io::Result<()> {
        self.0.set_permissions(path.as_ref(), permissions.0)
    }

    /// Returns whether this platform resolves relative paths through an
    /// open directory handle.
    ///
    /// When this returns false, directory operations resolve relative paths
    /// against a stored absolute path. Renaming the directory can cause
    /// subsequent operations to fail or refer to a replacement directory.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::cursor::Dir;
    ///
    /// println!("Handle-relative operations: {}", Dir::supports_relative());
    /// ```
    pub fn supports_relative() -> bool {
        imp::Dir::SUPPORTS_RELATIVE
    }

    pub(crate) fn same_file_handle(&self) -> io::Result<same_file::Handle> {
        self.0.same_file_handle()
    }

    pub(crate) fn same_file_handle_at(
        &self,
        path: &Path,
    ) -> io::Result<same_file::Handle> {
        self.0.same_file_handle_at(path)
    }

    /// Reads this directory's immediate children using a reusable buffer.
    ///
    /// This consumes the directory so the returned reader can keep its handle
    /// open while entries are read. The reader omits `.` and `..`. Pass a
    /// mutable reference to keep ownership of the buffer, or pass the buffer
    /// by value to let the reader own it. Use [`ReadDir::take_buffer`] to
    /// recover an owned buffer for another directory. Entries borrow from
    /// the reader until its next advance.
    ///
    /// # Errors
    ///
    /// Returns an error if a directory stream cannot be opened. A buffer
    /// passed by value is dropped in that case. Errors while reading entries
    /// are returned by [`ReadDir::next`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::cursor::{Dir, ReadDirBuffer};
    ///
    /// let mut buffer = ReadDirBuffer::new();
    /// for path in ["src", "tests"] {
    ///     let mut read = Dir::open(path)?.read_dir(&mut buffer)?;
    ///     while let Some(entry) = read.next() {
    ///         println!("{}", entry?.file_name().to_string_lossy());
    ///     }
    /// }
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn read_dir<B: BorrowMut<ReadDirBuffer>>(
        self,
        mut buffer: B,
    ) -> io::Result<ReadDir<B>> {
        let (dir, reader) = self.0.into_cursor()?;
        buffer.borrow_mut().0.reset();
        Ok(ReadDir {
            dir: Dir(dir),
            reader,
            buffer: Some(buffer),
            has_current: false,
        })
    }

    pub(crate) fn file_system_id(&self) -> io::Result<u64> {
        self.0.file_system_id()
    }
}

/// Reusable storage for reading one directory at a time.
///
/// Reusing this buffer may avoid new allocations.
#[derive(Debug)]
pub struct ReadDirBuffer(imp::DirCursorBuffer);

impl ReadDirBuffer {
    /// Creates an empty buffer for [`Dir::read_dir`].
    pub fn new() -> ReadDirBuffer {
        ReadDirBuffer(imp::DirCursorBuffer::new())
    }
}

impl Default for ReadDirBuffer {
    fn default() -> ReadDirBuffer {
        ReadDirBuffer::new()
    }
}

/// A shallow reader for the immediate children of a [`Dir`].
///
/// This reader is streaming: each entry borrows from it, so the next entry
/// cannot be requested until the previous one is released. It skips `.` and
/// `..` and does not descend into child directories.
///
/// The reader can own a [`ReadDirBuffer`] or borrow one mutably.
#[derive(Debug)]
pub struct ReadDir<B = ReadDirBuffer> {
    dir: Dir,
    reader: imp::DirCursor,
    buffer: Option<B>,
    has_current: bool,
}

impl<B: BorrowMut<ReadDirBuffer>> ReadDir<B> {
    /// Returns the next child, or `None` when the directory is exhausted or
    /// the buffer has been taken.
    ///
    /// Read errors are returned as they occur.
    pub fn next(&mut self) -> Option<io::Result<ReadDirEntry<'_>>> {
        match self.advance() {
            Ok(true) => self.current().map(Ok),
            Ok(false) => None,
            Err(err) => Some(Err(err)),
        }
    }

    /// Advances to the next child and returns whether one is available.
    /// Use [`ReadDir::current`] to borrow it without advancing again.
    /// Returns `Ok(false)` at the end of the directory or after the buffer
    /// has been taken.
    pub fn advance(&mut self) -> io::Result<bool> {
        self.has_current = false;
        let Some(buffer) = self.buffer.as_mut() else {
            return Ok(false);
        };
        let buffer = &mut buffer.borrow_mut().0;
        while self.reader.advance(&mut self.dir.0, buffer)? {
            let entry = buffer.current();
            let name = entry.file_name();
            if name != "." && name != ".." {
                self.has_current = true;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Borrows the current child without advancing the reader.
    /// Returns `None` before the first successful advance, after an error,
    /// at the end of the directory, or after the buffer has been taken.
    pub fn current(&self) -> Option<ReadDirEntry<'_>> {
        if !self.has_current {
            return None;
        }
        let buffer = self.buffer.as_ref()?;
        Some(ReadDirEntry {
            inner: buffer.borrow().0.current(),
            parent: &self.dir,
        })
    }

    /// Returns the directory whose children are being read.
    pub fn dir(&self) -> &Dir {
        &self.dir
    }

    /// Takes the buffer for reuse and stops reading this directory.
    /// The directory remains available through [`ReadDir::dir`]. Returns
    /// `None` if the buffer has already been taken.
    pub fn take_buffer(&mut self) -> Option<B> {
        self.has_current = false;
        self.buffer.take()
    }
}

/// An immediate child borrowed from a [`ReadDir`].
#[derive(Debug)]
pub struct ReadDirEntry<'a> {
    pub(crate) inner: imp::DirEntry<'a>,
    parent: &'a Dir,
}

impl ReadDirEntry<'_> {
    /// Returns the directory containing this entry.
    pub fn parent(&self) -> &Dir {
        self.parent
    }

    /// Returns this entry's file name, relative to [`ReadDir::dir`].
    pub fn file_name(&self) -> &OsStr {
        self.inner.file_name()
    }

    /// Returns this entry's file type without following symbolic links.
    pub fn file_type(&self) -> FileType {
        FileType(self.inner.file_type())
    }

    /// Returns metadata cached for this entry, if available.
    /// This never queries the filesystem. For a symbolic link, the metadata
    /// describes the link itself.
    pub fn cached_metadata(&self) -> Option<Metadata> {
        cfg_select_expr! {
            windows => Some(Metadata(self.inner.metadata())),
            _ => None,
        }
    }

    /// Returns whether this entry is hidden.
    pub fn is_hidden(&self) -> bool {
        self.inner.is_hidden()
    }
}

/// A directory entry borrowed from a [`Cursor`](crate::cursor::Cursor).
#[derive(Clone, Debug)]
pub struct DirEntry<'a> {
    pub(crate) inner: imp::DirEntry<'a>,
    path: Cow<'a, Path>,
    depth: usize,
    pub(crate) follow_link: bool,
}

impl<'a> DirEntry<'a> {
    pub(crate) fn new(
        inner: imp::DirEntry<'a>,
        depth: usize,
        path: Cow<'a, Path>,
        follow_link: bool,
    ) -> DirEntry<'a> {
        DirEntry { inner, path, depth, follow_link }
    }

    /// Returns the entry's path, including the traversal root. A relative root
    /// produces relative paths. With
    /// [`CursorBuilder::build_at`](super::CursorBuilder::build_at), the path
    /// is relative to the supplied parent. If a symlink was followed, the
    /// path still names the symlink.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Borrows this entry's path relative to the traversal root.
    ///
    /// The root entry has an empty relative path, including with
    /// [`CursorBuilder::build_at`](super::CursorBuilder::build_at).
    /// Paths below the root retain the names of any symbolic links followed
    /// during traversal.
    pub fn relative_path(&self) -> &Path {
        let depth = self.depth();
        if depth == 0 {
            return Path::new("");
        }
        let path = self.path();
        let root = path.ancestors().nth(depth).expect(
            "an entry has one path component per level below the root",
        );
        path.strip_prefix(root)
            .expect("the traversal root is a prefix of the entry's path")
    }

    pub(crate) fn into_path(self) -> std::path::PathBuf {
        self.path.into_owned()
    }

    /// Converts this directory entry into an owned `DirEntry`, preserving
    /// its path and depth.
    pub fn into_owned(self) -> DirEntry<'static> {
        DirEntry {
            inner: self.inner.into_owned(),
            path: Cow::Owned(self.path.into_owned()),
            depth: self.depth,
            follow_link: self.follow_link,
        }
    }

    /// Returns true if this entry's path names a symbolic link.
    ///
    /// This is true even when the link was followed and
    /// [`DirEntry::file_type`] describes its target.
    pub fn path_is_symlink(&self) -> bool {
        self.follow_link || self.file_type().is_symlink()
    }

    /// Returns the file type of this directory entry.
    pub fn file_type(&self) -> FileType {
        FileType(self.inner.file_type())
    }

    /// Returns the file name of this directory entry.
    ///
    /// If it has no file name, as with a filesystem root, returns its path.
    pub fn file_name(&self) -> &OsStr {
        self.inner.file_name()
    }

    /// Returns whether this entry is hidden.
    ///
    /// # Platform behavior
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
        self.depth
    }
}
