/*!
WASI Preview 1 extensions to filesystem types.
*/

use crate::{
    FileType, Metadata, OpenOptions,
    cursor::{DirEntry, ReadDirEntry},
};

/// WASI-specific extensions to [`crate::DirEntry`], [`DirEntry`] and
/// [`ReadDirEntry`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait DirEntryExt: crate::os::sealed::Sealed {
    /// Returns the inode number reported for this entry by the runtime.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{WalkDir, os::wasi::DirEntryExt};
    ///
    /// for entry in WalkDir::new("foo") {
    ///     println!("{}", entry?.ino());
    /// }
    /// # Ok::<(), walkdir::Error>(())
    /// ```
    fn ino(&self) -> u64;
}

impl DirEntryExt for DirEntry<'_> {
    fn ino(&self) -> u64 {
        self.inner.ino()
    }
}

impl DirEntryExt for ReadDirEntry<'_> {
    fn ino(&self) -> u64 {
        self.inner.ino()
    }
}

impl DirEntryExt for crate::DirEntry {
    fn ino(&self) -> u64 {
        self.inner.ino()
    }
}

/// WASI-specific extensions to [`FileType`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait FileTypeExt: crate::os::sealed::Sealed {
    /// Returns true for a block device.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("device"))?;
    /// println!("{}", metadata.file_type().is_block_device());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_block_device(&self) -> bool;

    /// Returns true for a character device.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("device"))?;
    /// println!("{}", metadata.file_type().is_char_device());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_char_device(&self) -> bool;

    /// Returns true for a socket.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("socket"))?;
    /// println!("{}", metadata.file_type().is_socket());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_socket(&self) -> bool;
}

impl FileTypeExt for FileType {
    fn is_block_device(&self) -> bool {
        self.0.is_block_device()
    }

    fn is_char_device(&self) -> bool {
        self.0.is_char_device()
    }

    fn is_socket(&self) -> bool {
        self.0.is_socket()
    }
}

/// WASI-specific extensions to [`Metadata`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
/// Its methods read cached values reported by the runtime.
pub trait MetadataExt: crate::os::sealed::Sealed {
    /// Returns the device ID reported for this file's filesystem.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.dev());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn dev(&self) -> u64;

    /// Returns the inode number reported for this file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.ino());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn ino(&self) -> u64;

    /// Returns the reported number of hard links to this file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::wasi::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.nlink());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn nlink(&self) -> u64;
}

impl MetadataExt for Metadata {
    fn dev(&self) -> u64 {
        self.0.dev()
    }

    fn ino(&self) -> u64 {
        self.0.ino()
    }

    fn nlink(&self) -> u64 {
        self.0.nlink()
    }
}

/// WASI-specific extensions to [`OpenOptions`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait OpenOptionsExt: crate::os::sealed::Sealed {
    /// Replaces additional `open` flags. Access mode bits are ignored.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::wasi::OpenOptionsExt};
    ///
    /// let dir = OpenOptions::new().read(true)
    ///     .custom_flags(libc::O_NOFOLLOW).open_dir("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn custom_flags(&mut self, flags: i32) -> &mut Self;
}

impl OpenOptionsExt for OpenOptions {
    fn custom_flags(&mut self, flags: i32) -> &mut OpenOptions {
        self.0.custom_flags(flags);
        self
    }
}
