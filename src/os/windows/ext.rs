use crate::{FileType, Metadata, OpenOptions, Permissions, cursor::dir::imp};

/// Windows-specific extensions to [`FileType`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait FileTypeExt: crate::os::sealed::Sealed {
    /// Returns true for a symbolic link to a directory.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::FileTypeExt;
    ///
    /// let metadata = walkdir::symlink_metadata(Path::new("directory-link"))?;
    /// assert!(metadata.file_type().is_symlink_dir());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_symlink_dir(&self) -> bool;

    /// Returns true for a symbolic link to a file.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::FileTypeExt;
    ///
    /// let metadata = walkdir::symlink_metadata(Path::new("file-link"))?;
    /// assert!(metadata.file_type().is_symlink_file());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn is_symlink_file(&self) -> bool;
}

impl FileTypeExt for FileType {
    fn is_symlink_dir(&self) -> bool {
        self.0.is_symlink_dir()
    }

    fn is_symlink_file(&self) -> bool {
        self.0.is_symlink_file()
    }
}

/// Windows-specific extensions to [`Metadata`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
///
/// These methods use cached metadata without querying the filesystem.
/// Optional fields return `None` when the backend cannot provide them.
pub trait MetadataExt: crate::os::sealed::Sealed {
    /// Returns the Windows file attribute bits.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:#x}", metadata.file_attributes());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn file_attributes(&self) -> u32;

    /// Returns the creation time in 100-nanosecond intervals since 1601-01-01
    /// UTC.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.creation_time());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn creation_time(&self) -> u64;

    /// Returns the last access time in 100-nanosecond intervals since
    /// 1601-01-01 UTC.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.last_access_time());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn last_access_time(&self) -> u64;

    /// Returns the last write time in 100-nanosecond intervals since
    /// 1601-01-01 UTC.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.last_write_time());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn last_write_time(&self) -> u64;

    /// Returns the file length in bytes. This value has no meaning for
    /// directories.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{}", metadata.file_size());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn file_size(&self) -> u64;

    /// Returns the volume serial number, or `None` if unavailable.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.volume_serial_number());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn volume_serial_number(&self) -> Option<u32>;

    /// Returns the hard-link count, or `None` if unavailable.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.number_of_links());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn number_of_links(&self) -> Option<u32>;

    /// Returns the file identifier within its volume, or `None` if
    /// unavailable.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.file_index());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn file_index(&self) -> Option<u64>;

    /// Returns the last metadata change time in 100-nanosecond intervals since
    /// 1601-01-01 UTC, or `None` if unavailable.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use walkdir::os::windows::MetadataExt;
    ///
    /// let metadata = walkdir::metadata(Path::new("foo.txt"))?;
    /// println!("{:?}", metadata.change_time());
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn change_time(&self) -> Option<u64>;
}

impl MetadataExt for Metadata {
    fn file_attributes(&self) -> u32 {
        self.0.file_attributes()
    }

    fn creation_time(&self) -> u64 {
        self.0.creation_time()
    }

    fn last_access_time(&self) -> u64 {
        self.0.last_access_time()
    }

    fn last_write_time(&self) -> u64 {
        self.0.last_write_time()
    }

    fn file_size(&self) -> u64 {
        self.0.file_size()
    }

    fn volume_serial_number(&self) -> Option<u32> {
        self.0.volume_serial_number()
    }

    fn number_of_links(&self) -> Option<u32> {
        self.0.number_of_links()
    }

    fn file_index(&self) -> Option<u64> {
        self.0.file_index()
    }

    fn change_time(&self) -> Option<u64> {
        self.0.change_time()
    }
}

/// Windows-specific extensions to [`OpenOptions`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
pub trait OpenOptionsExt: crate::os::sealed::Sealed {
    /// Overrides the requested Windows access rights.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::windows::OpenOptionsExt};
    ///
    /// let dir = OpenOptions::new().access_mode(0).open_dir("foo")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn access_mode(&mut self, access: u32) -> &mut Self;

    /// Sets which operations other handles may perform while this one is open.
    /// By default, reading, writing and deletion are all shared.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::windows::OpenOptionsExt};
    ///
    /// let file = OpenOptions::new()
    ///     .write(true)
    ///     .share_mode(0)
    ///     .open("foo.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn share_mode(&mut self, mode: u32) -> &mut Self;

    /// Replaces additional Windows file flags.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::windows::OpenOptionsExt};
    /// use windows_sys::Win32::Storage::FileSystem::{
    ///     FILE_FLAG_OPEN_REPARSE_POINT,
    /// };
    ///
    /// let dir = OpenOptions::new().read(true)
    ///     .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open_dir("link")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn custom_flags(&mut self, flags: u32) -> &mut Self;

    /// Sets Windows attributes for newly created files.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::windows::OpenOptionsExt};
    /// use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
    ///
    /// let file = OpenOptions::new().write(true).create_new(true)
    ///     .attributes(FILE_ATTRIBUTE_HIDDEN).open("hidden.txt")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn attributes(&mut self, attributes: u32) -> &mut Self;

    /// Sets Windows security quality-of-service flags.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use walkdir::{OpenOptions, os::windows::OpenOptionsExt};
    /// use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    ///
    /// let file = OpenOptions::new()
    ///     .read(true)
    ///     .security_qos_flags(SECURITY_IDENTIFICATION)
    ///     .open(r"\\.\pipe\example")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    fn security_qos_flags(&mut self, flags: u32) -> &mut Self;
}

impl OpenOptionsExt for OpenOptions {
    fn access_mode(&mut self, access: u32) -> &mut OpenOptions {
        self.0.access_mode(access);
        self
    }

    fn share_mode(&mut self, mode: u32) -> &mut OpenOptions {
        self.0.share_mode(mode);
        self
    }

    fn custom_flags(&mut self, flags: u32) -> &mut OpenOptions {
        self.0.custom_flags(flags);
        self
    }

    fn attributes(&mut self, attributes: u32) -> &mut OpenOptions {
        self.0.attributes(attributes);
        self
    }

    fn security_qos_flags(&mut self, flags: u32) -> &mut OpenOptions {
        self.0.security_qos_flags(flags);
        self
    }
}

/// Windows-specific extensions to [`Permissions`].
///
/// This trait is sealed and cannot be implemented outside of walkdir.
///
/// # Example
///
/// ```
/// use walkdir::{os::windows::PermissionsExt, Permissions};
/// use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
///
/// let permissions = Permissions::from_file_attributes(FILE_ATTRIBUTE_HIDDEN);
/// assert_eq!(permissions.file_attributes(), FILE_ATTRIBUTE_HIDDEN);
/// ```
pub trait PermissionsExt: crate::os::sealed::Sealed {
    /// Returns the Windows file attribute bits.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::windows::PermissionsExt, Permissions};
    /// use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;
    ///
    /// let permissions =
    ///     Permissions::from_file_attributes(FILE_ATTRIBUTE_READONLY);
    /// assert_eq!(permissions.file_attributes(), FILE_ATTRIBUTE_READONLY);
    /// ```
    fn file_attributes(&self) -> u32;

    /// Replaces the attribute bits in this value without modifying the file.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::windows::PermissionsExt, Permissions};
    /// use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
    ///
    /// let mut permissions = Permissions::from_file_attributes(0);
    /// permissions.set_file_attributes(FILE_ATTRIBUTE_HIDDEN);
    /// assert_eq!(permissions.file_attributes(), FILE_ATTRIBUTE_HIDDEN);
    /// ```
    fn set_file_attributes(&mut self, mask: u32);

    /// Creates permissions from Windows attributes without modifying any file.
    ///
    /// # Example
    ///
    /// ```
    /// use walkdir::{os::windows::PermissionsExt, Permissions};
    /// use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;
    ///
    /// let permissions =
    ///     Permissions::from_file_attributes(FILE_ATTRIBUTE_READONLY);
    /// assert!(permissions.readonly());
    /// ```
    fn from_file_attributes(mask: u32) -> Self;
}

impl PermissionsExt for Permissions {
    fn file_attributes(&self) -> u32 {
        self.0.file_attributes()
    }

    fn set_file_attributes(&mut self, mask: u32) {
        self.0.set_file_attributes(mask);
    }

    fn from_file_attributes(mask: u32) -> Permissions {
        Permissions(imp::Permissions::from_file_attributes(mask))
    }
}
