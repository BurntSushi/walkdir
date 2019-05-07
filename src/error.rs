use std::{
    error, fmt, io,
    path::{Path, PathBuf},
};

/// An error produced by recursively walking a directory.
///
/// This error type is a light wrapper around [`std::io::Error`]. In
/// particular, it adds the following information:
///
/// * The depth at which the error occurred in the file tree, relative to the
/// root.
/// * The path, if any, associated with the IO error.
/// * An indication that a loop occurred when following symbolic links. In this
/// case, there is no underlying IO error.
///
/// To maintain good ergonomics, this type has a
/// [`impl From<Error> for std::io::Error`][impl] defined which preserves the
/// original context. This allows you to use an [`io::Result`] with methods in
/// this crate if you don't care about accessing the underlying error data in
/// a structured form.
///
/// [impl]: crate::Error#impl-From%3CError%3E-for-Error
#[derive(Debug)]
pub struct Error {
    depth: usize,
    inner: ErrorInner,
}

#[derive(Debug)]
enum ErrorInner {
    Io { path: Option<PathBuf>, err: io::Error },
    Loop { ancestor: PathBuf, child: PathBuf },
}

impl Error {
    /// Returns the path associated with this error if one exists.
    ///
    /// For example, if an error occurred while opening a directory handle,
    /// the error will include the path passed to [`std::fs::read_dir`].
    pub fn path(&self) -> Option<&Path> {
        match self.inner {
            ErrorInner::Io { path: None, .. } => None,
            ErrorInner::Io { path: Some(ref path), .. } => Some(path),
            ErrorInner::Loop { ref child, .. } => Some(child),
        }
    }

    /// Returns the path at which a cycle was detected.
    ///
    /// If no cycle was detected, [`None`] is returned.
    ///
    /// A cycle is detected when a directory entry is equivalent to one of
    /// its ancestors.
    ///
    /// To get the path to the child directory entry in the cycle, use the
    /// [`path`](Error::path) method.
    pub fn loop_ancestor(&self) -> Option<&Path> {
        match self.inner {
            ErrorInner::Loop { ref ancestor, .. } => Some(ancestor),
            _ => None,
        }
    }

    /// Returns the depth at which this error occurred relative to the root.
    ///
    /// Depth `0` corresponds to the root path passed to a recursive directory
    /// traversal. Its direct descendants have depth `1`, and their descendants
    /// have depth `2`, and so on.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Inspect the original [`io::Error`] if there is one.
    ///
    /// [`None`] is returned if the [`Error`] doesn't correspond to an
    /// [`io::Error`]. This might happen, for example, when the error was
    /// produced because a cycle was found in the directory tree while
    /// following symbolic links.
    ///
    /// This method returns a borrowed value that is bound to the lifetime of
    /// the [`Error`]. To obtain an owned value, use
    /// [`into_io_error`](Error::into_io_error).
    ///
    /// Note that this is the original [`io::Error`] and is _not_ the same as
    /// [`impl From<Error> for std::io::Error`][impl] which contains additional
    /// context about the error.
    ///
    /// [impl]: crate::Error#impl-From%3CError%3E-for-Error
    pub fn io_error(&self) -> Option<&io::Error> {
        match self.inner {
            ErrorInner::Io { ref err, .. } => Some(err),
            ErrorInner::Loop { .. } => None,
        }
    }

    /// Similar to [`io_error`](Error::io_error) except consumes self to
    /// convert to the original [`io::Error`] if one exists.
    pub fn into_io_error(self) -> Option<io::Error> {
        match self.inner {
            ErrorInner::Io { err, .. } => Some(err),
            ErrorInner::Loop { .. } => None,
        }
    }

    pub(crate) fn from_path(
        depth: usize,
        pb: PathBuf,
        err: io::Error,
    ) -> Error {
        Error { depth, inner: ErrorInner::Io { path: Some(pb), err } }
    }

    pub(crate) fn from_io(depth: usize, err: io::Error) -> Error {
        Error { depth, inner: ErrorInner::Io { path: None, err } }
    }

    pub(crate) fn from_loop(
        depth: usize,
        ancestor: &Path,
        child: &Path,
    ) -> Error {
        Error {
            depth,
            inner: ErrorInner::Loop {
                ancestor: ancestor.to_path_buf(),
                child: child.to_path_buf(),
            },
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self.inner {
            ErrorInner::Io { ref err, .. } => Some(err),
            ErrorInner::Loop { .. } => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.inner {
            ErrorInner::Io { path: None, .. } => {
                write!(f, "i/o error for operation")
            }
            ErrorInner::Io { path: Some(ref path), .. } => {
                write!(f, "{}: i/o error for operation", path.display())
            }
            ErrorInner::Loop { ref ancestor, ref child } => write!(
                f,
                "{}: file system loop found to {}",
                child.display(),
                ancestor.display()
            ),
        }
    }
}

/// Convert the [`Error`] to an [`io::Error`], preserving the original
/// [`Error`] as the "inner error" of the `io::Error`. Note that this also
/// makes the display of the error include the context.
///
/// This is different from [`into_io_error`](Error::into_io_error) which
/// returns the original [`io::Error`].
impl From<Error> for io::Error {
    fn from(walk_err: Error) -> io::Error {
        let kind = match walk_err {
            Error { inner: ErrorInner::Io { ref err, .. }, .. } => err.kind(),
            Error { inner: ErrorInner::Loop { .. }, .. } => {
                io::ErrorKind::Other
            }
        };
        io::Error::new(kind, walk_err)
    }
}

pub(crate) trait ErrorContext<T> {
    fn with_path(self, path: &Path) -> Result<T, Error>;
}

pub(crate) trait ErrorContextIO<T> {
    fn with_depth(self, depth: usize) -> Result<T, Error>;
}

impl<T> ErrorContextIO<T> for Result<T, io::Error> {
    fn with_depth(self, depth: usize) -> Result<T, Error> {
        self.map_err(|ioerr| Error::from_io(depth, ioerr))
    }
}

impl<T> ErrorContext<T> for Result<T, Error> {
    fn with_path(self, new: &Path) -> Result<T, Error> {
        self.map_err(|mut err| {
            match err.inner {
                ErrorInner::Io { ref mut path, .. } => {
                    *path = Some(new.to_path_buf())
                }
                ErrorInner::Loop { .. } => unreachable!(
                    "Error::with_path can only be called with I/O errors"
                ),
            }
            err
        })
    }
}
