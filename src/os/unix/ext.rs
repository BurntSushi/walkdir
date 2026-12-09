// The path-based backend uses std's types. The native backend has inherent
// methods with the same names.
#[allow(unused_imports)]
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};

use crate::{
    FileType, Metadata, OpenOptions, Permissions,
    cursor::{DirEntry, ReadDirEntry, dir::imp},
};

/// Unix-specific extensions to [`crate::DirEntry`], [`DirEntry`] and
/// [`ReadDirEntry`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait DirEntryExt: crate::os::sealed::Sealed {
    /// Returns this entry's inode number without querying the filesystem.
    /// For a followed symbolic link, this is the target's inode number.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::os::unix::DirEntryExt;
    /// use walkdir::cursor::Cursor;
    ///
    /// let mut cursor = Cursor::new("foo");
    /// while let Some(entry) = cursor.next() {
    ///     let entry = entry?;
    ///     println!("inode: {}", entry.dir_entry().ino());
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

/// Unix-specific extensions to [`FileType`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait FileTypeExt: crate::os::sealed::Sealed {
    /// Returns true for a block device.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("/dev/sda"))?;
    /// assert!(metadata.file_type().is_block_device());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_block_device(&self) -> bool;

    /// Returns true for a character device.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("/dev/null"))?;
    /// assert!(metadata.file_type().is_char_device());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_char_device(&self) -> bool;

    /// Returns true for a FIFO (named pipe).
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("pipe"))?;
    /// assert!(metadata.file_type().is_fifo());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_fifo(&self) -> bool;

    /// Returns true for a Unix domain socket.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::FileTypeExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("socket"))?;
    /// assert!(metadata.file_type().is_socket());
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

    fn is_fifo(&self) -> bool {
        self.0.is_fifo()
    }

    fn is_socket(&self) -> bool {
        self.0.is_socket()
    }
}

/// Unix-specific extensions to [`Metadata`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
///
/// These methods use cached metadata without querying the filesystem.
pub trait MetadataExt: crate::os::sealed::Sealed {
    /// Returns the device ID of the filesystem containing this file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.dev());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn dev(&self) -> u64;

    /// Returns this file's inode number.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.ino());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn ino(&self) -> u64;

    /// Returns the file type and permission bits from `st_mode`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:o}", metadata.mode());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn mode(&self) -> u32;

    /// Returns the number of hard links to this file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.nlink());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn nlink(&self) -> u64;

    /// Returns the user ID of this file's owner.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.uid());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn uid(&self) -> u32;

    /// Returns the group ID of this file's owner.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.gid());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn gid(&self) -> u32;

    /// Returns the device ID represented by a device special file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.rdev());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn rdev(&self) -> u64;

    /// Returns the file's length in bytes, like [`Metadata::len`].
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.size());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn size(&self) -> u64;

    /// Returns the last access time in seconds since the Unix epoch.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.atime());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn atime(&self) -> i64;

    /// Returns the nanosecond part of the last access timestamp.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.atime_nsec());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn atime_nsec(&self) -> i64;

    /// Returns the last content modification time in seconds since the Unix
    /// epoch.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.mtime());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn mtime(&self) -> i64;

    /// Returns the nanosecond part of the content modification timestamp.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.mtime_nsec());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn mtime_nsec(&self) -> i64;

    /// Returns the last metadata change time in seconds since the Unix epoch.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.ctime());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn ctime(&self) -> i64;

    /// Returns the nanosecond part of the metadata change timestamp.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.ctime_nsec());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn ctime_nsec(&self) -> i64;

    /// Returns the filesystem's preferred I/O block size in bytes.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.blksize());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn blksize(&self) -> u64;

    /// Returns the number of allocated blocks, each containing 512 bytes.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.blocks());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn blocks(&self) -> u64;

    /// Returns VxWorks-specific file attributes.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::unix::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.attrib());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    #[cfg(target_os = "vxworks")]
    fn attrib(&self) -> u8;
}

impl MetadataExt for Metadata {
    fn dev(&self) -> u64 {
        self.0.dev()
    }

    fn ino(&self) -> u64 {
        self.0.ino()
    }

    fn mode(&self) -> u32 {
        self.0.mode()
    }

    fn nlink(&self) -> u64 {
        self.0.nlink()
    }

    fn uid(&self) -> u32 {
        self.0.uid()
    }

    fn gid(&self) -> u32 {
        self.0.gid()
    }

    fn rdev(&self) -> u64 {
        self.0.rdev()
    }

    fn size(&self) -> u64 {
        self.0.size()
    }

    fn atime(&self) -> i64 {
        self.0.atime()
    }

    fn atime_nsec(&self) -> i64 {
        self.0.atime_nsec()
    }

    fn mtime(&self) -> i64 {
        self.0.mtime()
    }

    fn mtime_nsec(&self) -> i64 {
        self.0.mtime_nsec()
    }

    fn ctime(&self) -> i64 {
        self.0.ctime()
    }

    fn ctime_nsec(&self) -> i64 {
        self.0.ctime_nsec()
    }

    fn blksize(&self) -> u64 {
        self.0.blksize()
    }

    fn blocks(&self) -> u64 {
        self.0.blocks()
    }

    #[cfg(target_os = "vxworks")]
    fn attrib(&self) -> u8 {
        self.0.attrib()
    }
}

/// Unix-specific extensions to [`OpenOptions`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait OpenOptionsExt: crate::os::sealed::Sealed {
    /// Sets new file permissions before the process's umask is applied.
    /// Defaults to `0o666`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::os::unix::OpenOptionsExt;
    /// use walkdir::OpenOptions;
    ///
    /// let file = OpenOptions::new().write(true).create_new(true)
    ///     .mode(0o600).open("private.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn mode(&mut self, mode: u32) -> &mut Self;

    /// Replaces additional `open` flags. Access mode bits are ignored.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::os::unix::OpenOptionsExt;
    /// use walkdir::OpenOptions;
    ///
    /// let dir = OpenOptions::new().read(true)
    ///     .custom_flags(libc::O_NOFOLLOW).open_dir("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn custom_flags(&mut self, flags: i32) -> &mut Self;
}

impl OpenOptionsExt for OpenOptions {
    fn mode(&mut self, mode: u32) -> &mut OpenOptions {
        self.0.mode(mode);
        self
    }

    fn custom_flags(&mut self, flags: i32) -> &mut OpenOptions {
        self.0.custom_flags(flags);
        self
    }
}

/// Unix-specific extensions to [`Permissions`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait PermissionsExt: crate::os::sealed::Sealed {
    /// Returns the Unix mode bits, including file type bits when present.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::unix::PermissionsExt, Permissions};
    ///
    /// let permissions = Permissions::from_mode(0o600);
    /// assert_eq!(permissions.mode(), 0o600);
    /// ```
    fn mode(&self) -> u32;

    /// Replaces the mode bits in this value without modifying the file.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::unix::PermissionsExt, Permissions};
    ///
    /// let mut permissions = Permissions::from_mode(0o600);
    /// permissions.set_mode(0o640);
    /// assert_eq!(permissions.mode(), 0o640);
    /// ```
    fn set_mode(&mut self, mode: u32);

    /// Creates permissions from Unix mode bits without modifying any file.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::unix::PermissionsExt, Permissions};
    ///
    /// let permissions = Permissions::from_mode(0o440);
    /// assert!(permissions.readonly());
    /// ```
    fn from_mode(mode: u32) -> Self;
}

impl PermissionsExt for Permissions {
    fn mode(&self) -> u32 {
        self.0.mode()
    }

    fn set_mode(&mut self, mode: u32) {
        self.0.set_mode(mode);
    }

    fn from_mode(mode: u32) -> Permissions {
        Permissions(imp::Permissions::from_mode(mode))
    }
}
