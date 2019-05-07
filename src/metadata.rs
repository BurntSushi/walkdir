use std::{fs::File, io, path::Path, time::SystemTime};

use crate::cursor::{Dir, dir::imp};

/// Returns metadata for `path`, following symbolic links.
///
/// # Example
///
/// ```no_run
/// use std::path::Path;
///
/// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
/// assert!(metadata.is_file());
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn metadata(path: &Path) -> io::Result<Metadata> {
    Metadata::from_path(path, true)
}

/// Returns metadata for `path` without following symbolic links.
///
/// # Example
///
/// ```no_run
/// use std::path::Path;
///
/// let metadata = walkdir::symlink_metadata(Path::new("link"))?;
/// assert!(metadata.is_symlink());
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn symlink_metadata(path: &Path) -> io::Result<Metadata> {
    Metadata::from_path(path, false)
}

/// Options controlling how a file or directory is opened.
///
/// Set access and creation options, then call [`OpenOptions::open`] for a
/// [`File`] or [`OpenOptions::open_dir`] for a [`Dir`]. These options can be
/// reused for multiple opens. Platform-specific options are available through
/// the extension traits in [`crate::os`].
///
/// On platforms that represent directories with paths, directory opens only
/// resolve the path and do not apply these options.
///
/// # Comparison with the standard library `OpenOptions`
///
/// This is meant to be a replica of the standard library
/// [`std::fs::OpenOptions`] type. It is replicated here as a distinct type to
/// support the [`Dir`] abstraction.
///
/// # Example
///
/// ```no_run
/// use walkdir::OpenOptions;
///
/// let file = OpenOptions::new().read(true).write(true).open("foo.txt")?;
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct OpenOptions(pub(crate) imp::OpenOptions);

impl OpenOptions {
    /// Creates options with all access and creation flags disabled.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let mut options = OpenOptions::new();
    /// let dir = options.read(true).open_dir("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn new() -> OpenOptions {
        OpenOptions(imp::OpenOptions::new())
    }

    /// Sets whether to request read access.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new().read(true).open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn read(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.read(yes);
        self
    }

    /// Sets whether to request write access without truncating the file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new().write(true).open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn write(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.write(yes);
        self
    }

    /// Sets whether writes append to the file. This also grants write access.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new().append(true).open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn append(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.append(yes);
        self
    }

    /// Sets whether to clear an existing file when opening it.
    /// Requires write access and cannot be combined with append, unless
    /// [`OpenOptions::create_new`] is enabled.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new()
    ///     .write(true)
    ///     .truncate(true)
    ///     .open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn truncate(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.truncate(yes);
        self
    }

    /// Sets whether to create a missing file. Requires write or append access.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new()
    ///     .write(true)
    ///     .create(true)
    ///     .open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn create(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.create(yes);
        self
    }

    /// Sets whether to create a file exclusively, failing if it already
    /// exists. Requires write or append access and overrides `create` and
    /// `truncate`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new()
    ///     .write(true)
    ///     .create_new(true)
    ///     .open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn create_new(&mut self, yes: bool) -> &mut OpenOptions {
        self.0.create_new(yes);
        self
    }

    /// Opens a file using these options.
    ///
    /// Returns an error if the file cannot be opened or the options are
    /// invalid, including when no access mode is selected.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new().read(true).open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open<P: AsRef<Path>>(&self, path: P) -> io::Result<File> {
        self.0.open(path.as_ref())
    }

    /// Opens a directory using these options, equivalent to
    /// [`Dir::open_with`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::OpenOptions;
    ///
    /// let dir = OpenOptions::new().read(true).open_dir("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_dir<P: AsRef<Path>>(&self, path: P) -> io::Result<Dir> {
        Dir::open_with(path, self)
    }
}

/// Metadata information about a file.
///
/// # Comparison with the standard library `Metadata`
///
/// This is meant to be a replica of the standard library
/// [`std::fs::Metadata`] type. It is replicated here as a distinct type to
/// support the [`Dir`] abstraction.
#[derive(Clone, Debug)]
pub struct Metadata(pub(crate) imp::Metadata);

impl Metadata {
    pub(crate) fn from_path(
        path: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        imp::Metadata::from_path(path, follow_links).map(Metadata)
    }

    /// Returns the kind of file described by this metadata.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.file_type());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn file_type(&self) -> FileType {
        FileType(self.0.file_type())
    }

    /// Returns true when this metadata describes a directory.
    /// A symbolic link's own metadata returns false.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("subdir"))?;
    /// assert!(metadata.is_dir());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn is_dir(&self) -> bool {
        self.file_type().is_dir()
    }

    /// Returns true when this metadata describes a regular file.
    /// A symbolic link's own metadata returns false.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// assert!(metadata.is_file());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn is_file(&self) -> bool {
        self.file_type().is_file()
    }

    /// Returns true when this metadata describes a symbolic link.
    /// Use [`symlink_metadata`] to inspect the link itself.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::symlink_metadata(Path::new("link"))?;
    /// assert!(metadata.is_symlink());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn is_symlink(&self) -> bool {
        self.file_type().is_symlink()
    }

    /// Returns the file's length in bytes.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{} bytes", metadata.len());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn len(&self) -> u64 {
        self.0.len()
    }

    /// Returns the access permissions recorded for this file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("read-only: {}", metadata.permissions().readonly());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn permissions(&self) -> Permissions {
        Permissions(self.0.permissions())
    }

    /// Returns the time the file's contents were last modified.
    /// Returns an error if this timestamp is unavailable.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.modified()?);
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn modified(&self) -> io::Result<SystemTime> {
        self.0.modified()
    }

    /// Returns the last recorded access time for this file, or an error if
    /// unavailable. Filesystem settings may prevent this time from updating.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.accessed()?);
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn accessed(&self) -> io::Result<SystemTime> {
        self.0.accessed()
    }

    /// Returns the time the file was created, or an error if the platform or
    /// filesystem does not provide it.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.created()?);
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn created(&self) -> io::Result<SystemTime> {
        self.0.created()
    }
}

/// A structure representing a type of file with accessors for each file type.
///
/// Equality and hashing use the file kind, including the distinction
/// between file and directory symlinks on Windows.
///
/// # Comparison with the standard library `FileType`
///
/// This is meant to be a replica of the standard library
/// [`std::fs::FileType`] type. It is replicated here as a distinct type to
/// support the [`Dir`] abstraction.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileType(pub(crate) imp::FileType);

impl FileType {
    /// Returns true if this file type is a "regular" file.
    ///
    /// When this is true, it is guaranteed that [`FileType::is_dir`] and
    /// [`FileType::is_symlink`] will return false.
    pub fn is_file(&self) -> bool {
        self.0.is_file()
    }

    /// Returns true if this file type is a directory.
    ///
    /// When this is true, it is guaranteed that [`FileType::is_file`] and
    /// [`FileType::is_symlink`] will return false.
    pub fn is_dir(&self) -> bool {
        self.0.is_dir()
    }

    /// Returns true if this file type is a symbolic link.
    ///
    /// When this is true, it is guaranteed that [`FileType::is_file`] and
    /// [`FileType::is_dir`] will return false.
    pub fn is_symlink(&self) -> bool {
        self.0.is_symlink()
    }
}

/// A snapshot of a file's permissions.
///
/// Changing this value does not change the file's permissions.
/// Platform-specific fields are available through the extension traits in
/// [`crate::os`].
///
/// # Comparison with the standard library `Permissions`
///
/// This is meant to be a replica of the standard library
/// [`std::fs::Permissions`] type. It is replicated here as a distinct type to
/// support the [`Dir`] abstraction.
///
/// # Example
///
/// ```no_run
/// use std::path::Path;
///
/// let permissions = walkdir::metadata(Path::new("foo.txt"))?.permissions();
/// assert!(!permissions.readonly());
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Permissions(pub(crate) imp::Permissions);

impl Permissions {
    /// Returns true if these permissions mark a file as read only.
    ///
    /// # Platform behavior
    ///
    /// On Unix, this checks that no owner, group or other write bits are set.
    /// On Windows, this checks `FILE_ATTRIBUTE_READONLY`. It does not account
    /// for ACLs or the current user's access rights.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let permissions =
    ///     walkdir::metadata(Path::new("foo.txt"))?.permissions();
    /// println!("read-only: {}", permissions.readonly());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn readonly(&self) -> bool {
        self.0.readonly()
    }

    /// Changes the readonly flag in this value without modifying the file.
    /// Apply the changes with
    /// [`Dir::set_permissions`](crate::cursor::Dir::set_permissions).
    ///
    /// # Platform behavior
    ///
    /// On Unix, `true` clears all write bits and `false` sets them for owner,
    /// group and others. On Windows, this sets or clears
    /// `FILE_ATTRIBUTE_READONLY`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// let mut permissions =
    ///     walkdir::metadata(Path::new("foo.txt"))?.permissions();
    /// permissions.set_readonly(true);
    /// assert!(permissions.readonly());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn set_readonly(&mut self, readonly: bool) {
        self.0.set_readonly(readonly);
    }
}
