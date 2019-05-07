use std::fmt;
use std::fs::OpenOptions;
use std::io;
use std::mem;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsHandle;
use std::os::windows::io::BorrowedHandle;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::SystemTime;

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows_sys::Win32::Storage::FileSystem::FILE_FULL_DIR_INFO;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FileBasicInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, SetFileInformationByHandle,
};

use crate::os::windows::util::{intervals_to_system_time, time_as_u64};

#[derive(Clone, Debug)]
pub(crate) struct Metadata {
    attributes: u32,
    creation_time: u64,
    last_access_time: u64,
    last_write_time: u64,
    change_time: Option<u64>,
    file_size: u64,
    volume_serial_number: Option<u32>,
    number_of_links: Option<u32>,
    file_index: Option<u64>,
    reparse_tag: Option<u32>,
}

impl Metadata {
    pub(crate) fn from_path(
        path: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        let mut custom_flags = FILE_FLAG_BACKUP_SEMANTICS;
        if !follow_links {
            custom_flags |= FILE_FLAG_OPEN_REPARSE_POINT;
        }
        let file = OpenOptions::new()
            // Neither read nor write permissions are needed.
            .access_mode(0)
            .custom_flags(custom_flags)
            .open(path)?;
        Metadata::from_handle(file.as_handle())
    }

    pub(crate) fn from_handle(
        handle: BorrowedHandle<'_>,
    ) -> io::Result<Metadata> {
        let info: BY_HANDLE_FILE_INFORMATION = unsafe {
            let mut info = mem::zeroed();
            let res =
                GetFileInformationByHandle(handle.as_raw_handle(), &mut info);
            if res == 0 {
                return Err(io::Error::last_os_error());
            }
            info
        };
        let reparse_tag =
            if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                Some(get_reparse_tag(handle)?)
            } else {
                None
            };
        let mut metadata =
            Metadata::from_by_handle_file_information(&info, reparse_tag);
        let mut basic_info = mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
        // SAFETY: The handle is valid and the buffer has the size and
        // alignment required for FILE_BASIC_INFO.
        let res = unsafe {
            GetFileInformationByHandleEx(
                handle.as_raw_handle(),
                FileBasicInfo,
                basic_info.as_mut_ptr().cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if res != 0 {
            // SAFETY: A successful query initialized the entire structure.
            metadata.change_time =
                Some(unsafe { basic_info.assume_init() }.ChangeTime as u64);
        }
        Ok(metadata)
    }

    /// # Safety
    ///
    /// `info` must point to an aligned directory record with initialized
    /// header fields through `EaSize`.
    pub(crate) unsafe fn from_file_full_dir_info(
        info: *const FILE_FULL_DIR_INFO,
    ) -> Metadata {
        // This is weird and isn't documented on the `FILE_FULL_DIR_INFO`
        // Microsoft page, but it is documented here:
        // https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/e8d926d1-3a22-4654-be9c-58317a85540b
        // SAFETY: The caller guarantees that all fields read here are valid.
        unsafe {
            let attributes = (*info).FileAttributes;
            Metadata {
                attributes,
                creation_time: (*info).CreationTime as u64,
                last_access_time: (*info).LastAccessTime as u64,
                last_write_time: (*info).LastWriteTime as u64,
                change_time: Some((*info).ChangeTime as u64),
                file_size: (*info).EndOfFile as u64,
                volume_serial_number: None,
                number_of_links: None,
                // FileIndex identifies a position in directory enumeration.
                file_index: None,
                reparse_tag: (attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0)
                    .then_some((*info).EaSize),
            }
        }
    }

    fn from_by_handle_file_information(
        info: &BY_HANDLE_FILE_INFORMATION,
        reparse_tag: Option<u32>,
    ) -> Metadata {
        Metadata {
            attributes: info.dwFileAttributes,
            creation_time: time_as_u64(&info.ftCreationTime),
            last_access_time: time_as_u64(&info.ftLastAccessTime),
            last_write_time: time_as_u64(&info.ftLastWriteTime),
            change_time: None,
            file_size: (info.nFileSizeLow as u64)
                | ((info.nFileSizeHigh as u64) << 32),
            volume_serial_number: Some(info.dwVolumeSerialNumber),
            number_of_links: Some(info.nNumberOfLinks),
            file_index: Some(
                (info.nFileIndexLow as u64)
                    | ((info.nFileIndexHigh as u64) << 32),
            ),
            reparse_tag,
        }
    }

    pub(crate) fn file_type(&self) -> FileType {
        FileType::from_attr(self.file_attributes(), self.reparse_tag)
    }

    pub(crate) fn len(&self) -> u64 {
        self.file_size
    }

    pub(crate) fn permissions(&self) -> Permissions {
        Permissions::from_file_attributes(self.file_attributes())
    }

    pub(crate) fn modified(&self) -> io::Result<SystemTime> {
        if self.last_write_time == 0 {
            Err(io::Error::new(
                io::ErrorKind::Other,
                "last write time is not available on this platform currently",
            ))
        } else {
            intervals_to_system_time(self.last_write_time)
        }
    }

    pub(crate) fn accessed(&self) -> io::Result<SystemTime> {
        if self.last_access_time == 0 {
            Err(io::Error::new(
                io::ErrorKind::Other,
                "last access time is not available on this platform currently",
            ))
        } else {
            intervals_to_system_time(self.last_access_time)
        }
    }

    pub(crate) fn created(&self) -> io::Result<SystemTime> {
        if self.creation_time == 0 {
            Err(io::Error::new(
                io::ErrorKind::Other,
                "creation time is not available on this platform currently",
            ))
        } else {
            intervals_to_system_time(self.creation_time)
        }
    }

    pub(crate) fn file_attributes(&self) -> u32 {
        self.attributes
    }

    pub(crate) fn creation_time(&self) -> u64 {
        self.creation_time
    }

    pub(crate) fn last_access_time(&self) -> u64 {
        self.last_access_time
    }

    pub(crate) fn last_write_time(&self) -> u64 {
        self.last_write_time
    }

    pub(crate) fn change_time(&self) -> Option<u64> {
        self.change_time
    }

    pub(crate) fn file_size(&self) -> u64 {
        self.file_size
    }

    pub(crate) fn is_hidden(&self) -> bool {
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        self.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }

    pub(crate) fn number_of_links(&self) -> Option<u32> {
        self.number_of_links
    }

    pub(crate) fn volume_serial_number(&self) -> Option<u32> {
        self.volume_serial_number
    }

    pub(crate) fn file_index(&self) -> Option<u64> {
        self.file_index
    }
}

/// File type information discoverable from the `FindNextFile` winapi routines.
///
/// Note that this does not include all possible file types on Windows.
/// Instead, this only differentiates between directories, regular files and
/// symlinks.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) enum FileType {
    File,
    Dir,
    SymlinkFile,
    SymlinkDir,
}

impl FileType {
    /// Create a file type from its raw winapi components.
    ///
    /// `attr` is the file attribute bitset. Supply the reparse tag when
    /// available for a reparse point.
    pub(crate) fn from_attr(attr: u32, reparse_tag: Option<u32>) -> FileType {
        let directory = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
        // Equivalent to the Windows IsReparseTagNameSurrogate macro.
        let symlink = reparse_tag.is_some_and(|tag| tag & 0x20000000 != 0);
        match (directory, symlink) {
            (false, false) => FileType::File,
            (true, false) => FileType::Dir,
            (false, true) => FileType::SymlinkFile,
            (true, true) => FileType::SymlinkDir,
        }
    }

    /// Returns true if this file type is a regular file.
    ///
    /// This corresponds to any file that is neither a symlink nor a directory.
    pub(crate) fn is_file(&self) -> bool {
        matches!(self, FileType::File)
    }

    /// Returns true if this file type is a directory.
    ///
    /// This corresponds to any file that has the `FILE_ATTRIBUTE_DIRECTORY`
    /// attribute and is not a symlink.
    pub(crate) fn is_dir(&self) -> bool {
        matches!(self, FileType::Dir)
    }

    /// Returns true if this file type is a symlink. This could be a symlink
    /// to a directory or to a file. To distinguish between them, use
    /// `is_symlink_file` and `is_symlink_dir`.
    ///
    /// This corresponds to any file that has a surrogate reparse point.
    pub(crate) fn is_symlink(&self) -> bool {
        matches!(self, FileType::SymlinkFile | FileType::SymlinkDir)
    }

    /// Returns true if this file type is a symlink to a file.
    ///
    /// This corresponds to any file that has a surrogate reparse point and
    /// is not a symlink to a directory.
    pub(crate) fn is_symlink_file(&self) -> bool {
        matches!(self, FileType::SymlinkFile)
    }

    /// Returns true if this file type is a symlink to a directory.
    ///
    /// This corresponds to any file that has a surrogate reparse point and has
    /// the `FILE_ATTRIBUTE_DIRECTORY` attribute.
    pub(crate) fn is_symlink_dir(&self) -> bool {
        matches!(self, FileType::SymlinkDir)
    }
}

impl fmt::Debug for FileType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let human = match self {
            FileType::File => "File",
            FileType::Dir => "Directory",
            FileType::SymlinkFile => "Symbolic Link (File)",
            FileType::SymlinkDir => "Symbolic Link (Directory)",
        };
        write!(f, "FileType({})", human)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Permissions {
    attributes: u32,
}

impl Permissions {
    pub(crate) fn from_file_attributes(attributes: u32) -> Permissions {
        Permissions { attributes }
    }

    pub(crate) fn readonly(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_READONLY != 0
    }

    pub(crate) fn set_readonly(&mut self, readonly: bool) {
        if readonly {
            self.attributes |= FILE_ATTRIBUTE_READONLY;
        } else {
            self.attributes &= !FILE_ATTRIBUTE_READONLY;
        }
    }

    pub(crate) fn file_attributes(&self) -> u32 {
        self.attributes
    }

    pub(crate) fn set_file_attributes(&mut self, attributes: u32) {
        self.attributes = attributes;
    }

    pub(crate) fn set_on_handle(
        &self,
        handle: BorrowedHandle<'_>,
    ) -> io::Result<()> {
        // A zero mask leaves attributes unchanged with FileBasicInfo. Use
        // FILE_ATTRIBUTE_NORMAL to clear all settable attributes instead.
        let attributes = if self.attributes == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            self.attributes
        };
        let info = FILE_BASIC_INFO {
            FileAttributes: attributes,
            ..FILE_BASIC_INFO::default()
        };
        // SAFETY: The handle is valid and info is initialized with the size
        // and alignment required for FILE_BASIC_INFO.
        let result = unsafe {
            SetFileInformationByHandle(
                handle.as_raw_handle(),
                FileBasicInfo,
                (&info as *const FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

fn get_reparse_tag(handle: BorrowedHandle<'_>) -> io::Result<u32> {
    use std::ptr;

    use windows_sys::Win32::{
        Foundation::ERROR_IO_PENDING,
        Storage::FileSystem::MAXIMUM_REPARSE_DATA_BUFFER_SIZE,
        System::{
            IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED},
            Ioctl::FSCTL_GET_REPARSE_POINT,
            Threading::CreateEventW,
        },
    };

    // Dir::open_with can receive FILE_FLAG_OVERLAPPED from a caller. In that
    // case, DeviceIoControl may finish after returning, so the event and
    // output storage must live until GetOverlappedResult completes. Windows
    // ignores the OVERLAPPED argument for synchronous handles.
    // SAFETY: All pointers are either null or point to valid storage for the
    // duration of the call. The returned event is owned by this function.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateEventW returned a non-null owned event handle.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let mut overlapped = OVERLAPPED::default();
    overlapped.hEvent = event.as_raw_handle();

    let mut buf = [0; MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize];
    let mut num_bytes = 0;
    // SAFETY: The borrowed file handle and event are valid. The output
    // buffer, byte count, and overlapped state remain alive until completion.
    let res = unsafe {
        DeviceIoControl(
            handle.as_raw_handle(),
            FSCTL_GET_REPARSE_POINT,
            ptr::null_mut(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut num_bytes,
            &mut overlapped,
        )
    };
    if res == 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(err);
        }
        // SAFETY: The handle and overlapped state are still valid. Waiting
        // here keeps the output storage alive through asynchronous completion.
        if unsafe {
            GetOverlappedResult(
                handle.as_raw_handle(),
                &overlapped,
                &mut num_bytes,
                1,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    if num_bytes < 4 {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "too few bytes returned by DeviceIoControl",
        ));
    }
    Ok(u32::from_ne_bytes(buf[..4].try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_record_metadata() {
        let info = FILE_FULL_DIR_INFO {
            FileIndex: 123,
            CreationTime: 100,
            LastAccessTime: 200,
            LastWriteTime: 300,
            ChangeTime: 400,
            EndOfFile: 33,
            AllocationSize: 4096,
            ..FILE_FULL_DIR_INFO::default()
        };
        // SAFETY: The entire header is initialized.
        let metadata = unsafe { Metadata::from_file_full_dir_info(&info) };
        assert_eq!(metadata.creation_time(), 100);
        assert_eq!(metadata.last_access_time(), 200);
        assert_eq!(metadata.last_write_time(), 300);
        assert_eq!(metadata.change_time(), Some(400));
        assert_eq!(metadata.file_size(), 33);
        assert_eq!(metadata.len(), 33);
        assert_eq!(metadata.file_index(), None);
        assert_eq!(metadata.volume_serial_number(), None);
        assert_eq!(metadata.number_of_links(), None);
    }
}
