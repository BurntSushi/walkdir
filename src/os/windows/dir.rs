use std::{
    alloc::{Layout, alloc, dealloc, handle_alloc_error},
    borrow::Cow,
    ffi::{OsStr, OsString, c_void},
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{
            AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle,
            IntoRawHandle, OwnedHandle, RawHandle,
        },
    },
    path::Path,
    ptr::{self, NonNull},
    slice,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_DIRECTORY_FILE,
            FILE_NO_INTERMEDIATE_BUFFERING, FILE_NON_DIRECTORY_FILE,
            FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_IF,
            FILE_OPEN_NO_RECALL, FILE_OPEN_REPARSE_POINT, FILE_OVERWRITE,
            FILE_OVERWRITE_IF, FILE_RANDOM_ACCESS, FILE_RENAME_INFORMATION,
            FILE_SEQUENTIAL_ONLY, FILE_SESSION_AWARE,
            FILE_SYNCHRONOUS_IO_NONALERT, FILE_WRITE_THROUGH,
            FileRenameInformation, NtCreateFile, NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_NO_MORE_FILES, GENERIC_READ,
            GENERIC_WRITE, GetLastError, OBJ_CASE_INSENSITIVE,
            RtlNtStatusToDosError, STATUS_PENDING,
        },
        Security::SECURITY_QUALITY_OF_SERVICE,
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_DISPOSITION_FLAG_DELETE,
            FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
            FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO,
            FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING,
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_FLAG_OVERLAPPED, FILE_FLAG_POSIX_SEMANTICS,
            FILE_FLAG_RANDOM_ACCESS, FILE_FLAG_SEQUENTIAL_SCAN,
            FILE_FLAG_SESSION_AWARE, FILE_FLAG_WRITE_THROUGH,
            FILE_FULL_DIR_INFO, FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FILE_TRAVERSE, FILE_WRITE_ATTRIBUTES,
            FILE_WRITE_DATA, FileDispositionInfo, FileDispositionInfoEx,
            FileFullDirectoryInfo, GetFileInformationByHandleEx,
            SECURITY_CONTEXT_TRACKING, SECURITY_EFFECTIVE_ONLY,
            SECURITY_SQOS_PRESENT, SYNCHRONIZE, SetFileInformationByHandle,
        },
        System::IO::{IO_STATUS_BLOCK, IO_STATUS_BLOCK_0},
    },
};

use crate::os::windows::{
    metadata::{FileType, Metadata, Permissions},
    util::{
        NtPath, UnicodeStrRef, from_wide_into, to_u16s, to_u16s_without_nul,
    },
};

#[derive(Debug)]
pub(crate) struct Dir(OwnedHandle);

impl Dir {
    pub(crate) const SUPPORTS_RELATIVE: bool = true;

    pub(crate) fn open_with(
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        let path = NtPath::new(path)?;
        nt_create_file_with_name(
            None,
            &path.as_unicode_str(),
            opts,
            FILE_DIRECTORY_FILE | FILE_OPEN_FOR_BACKUP_INTENT,
        )
        .map(Dir)
    }

    pub(crate) fn try_clone(&self) -> io::Result<Dir> {
        self.0.try_clone().map(Dir)
    }

    pub(crate) fn create_dir(&self, path: &Path) -> io::Result<()> {
        if path.is_absolute() {
            return fs::create_dir(path);
        }
        let mut opts = OpenOptions::new();
        opts.access_mode(FILE_LIST_DIRECTORY);
        opts.create_new(true);
        self.open_dir_with(path, &opts).map(drop)
    }

    pub(crate) fn open_dir_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        if path.is_absolute() {
            return Dir::open_with(path, opts);
        }
        let handle = nt_create_file(self, path, opts, FILE_DIRECTORY_FILE)?;
        Ok(Dir(handle))
    }

    pub(crate) fn open_nofollow(
        parent: Option<&Dir>,
        path: &Path,
    ) -> io::Result<Dir> {
        let mut opts = OpenOptions::new();
        opts.read(true);
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let dir = match parent {
            Some(dir) => dir.open_dir_with(path, &opts),
            None => Dir::open_with(path, &opts),
        }?;
        // Inspect the opened object so a path replacement cannot change
        // which object is checked.
        if !dir.self_metadata()?.file_type().is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(dir)
    }

    pub(crate) fn open_file_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<File> {
        if path.is_absolute() {
            return opts.open(path);
        }
        let create_options =
            if opts.custom_flags & FILE_FLAG_BACKUP_SEMANTICS == 0 {
                FILE_NON_DIRECTORY_FILE
            } else {
                0
            };
        nt_create_file(self, path, opts, create_options).map(File::from)
    }

    pub(crate) fn remove_file(&self, path: &Path) -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.access_mode(DELETE);
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);

        let file = self.open_file_with(path, &opts)?;
        let err = match mark_for_deletion(file.as_handle()) {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
        if err.raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
            return Err(err);
        }

        // Try POSIX deletion for readonly files. Preserve the original error
        // if the filesystem does not support it.
        let info = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_FLAG_DELETE
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        };
        // SAFETY: The file's handle is valid and info has the size and
        // alignment required for FILE_DISPOSITION_INFO_EX.
        let result = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfoEx,
                (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
                size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
            )
        };
        if result != 0 { Ok(()) } else { Err(err) }
    }

    pub(crate) fn remove_dir(&self, path: &Path) -> io::Result<()> {
        if path.is_absolute() {
            return fs::remove_dir(path);
        }
        let mut opts = OpenOptions::new();
        opts.access_mode(DELETE);
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let dir = self.open_dir_with(path, &opts)?;
        mark_for_deletion(dir.0.as_handle())
    }

    pub(crate) fn rename(
        &self,
        from: &Path,
        to_dir: &Dir,
        to: &Path,
    ) -> io::Result<()> {
        let name = to.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "missing rename filename",
            )
        })?;

        // The native rename operation requires a simple filename relative
        // to its root handle. Open the parent for a nested or absolute path.
        let parent = match to.parent() {
            Some(path) if !path.as_os_str().is_empty() => {
                let mut opts = OpenOptions::new();
                opts.access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES);
                Some(to_dir.open_dir_with(path, &opts)?)
            }
            _ => None,
        };
        let root = parent.as_ref().unwrap_or(to_dir).as_raw_handle();
        let name = to_u16s(name)?;

        let invalid = || {
            io::Error::new(io::ErrorKind::InvalidInput, "rename path too long")
        };
        let name_len = u32::try_from((name.len() - 1) * size_of::<u16>())
            .map_err(|_| invalid())?;
        let info_len = size_of::<FILE_RENAME_INFORMATION>()
            .checked_add(name.len() * size_of::<u16>())
            .and_then(|len| u32::try_from(len).ok())
            .ok_or_else(invalid)?;
        // Machine words align the header; extra storage holds the filename.
        let mut buffer =
            vec![0usize; (info_len as usize).div_ceil(size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();

        let mut opts = OpenOptions::new();
        opts.access_mode(DELETE);
        opts.custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        );
        let file = self.open_file_with(from, &opts)?;
        let mut io_status = IO_STATUS_BLOCK::default();
        // SAFETY: The buffer is aligned for FILE_RENAME_INFORMATION and large
        // enough for the header and filename. Both handles and the writable
        // status block remain valid throughout this synchronous operation.
        let status = unsafe {
            (*info).Anonymous.ReplaceIfExists = true.into();
            (*info).RootDirectory = root;
            (*info).FileNameLength = name_len;
            ptr::copy_nonoverlapping(
                name.as_ptr(),
                (&raw mut (*info).FileName).cast::<u16>(),
                name.len(),
            );
            NtSetInformationFile(
                file.as_raw_handle(),
                &mut io_status,
                info.cast(),
                info_len,
                FileRenameInformation,
            )
        };
        if status < 0 {
            // SAFETY: RtlNtStatusToDosError has no preconditions.
            let err = unsafe { RtlNtStatusToDosError(status) };
            Err(io::Error::from_raw_os_error(err as i32))
        } else {
            Ok(())
        }
    }

    pub(crate) fn self_metadata(&self) -> io::Result<Metadata> {
        Metadata::from_handle(self.0.as_handle())
    }

    pub(crate) fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        self.metadata_internal(path, true)
    }

    pub(crate) fn symlink_metadata(
        &self,
        path: &Path,
    ) -> io::Result<Metadata> {
        self.metadata_internal(path, false)
    }

    pub(crate) fn set_permissions(
        &self,
        path: &Path,
        permissions: Permissions,
    ) -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.access_mode(FILE_WRITE_ATTRIBUTES);
        let handle: OwnedHandle = if path.is_absolute() {
            opts.std_options(FILE_FLAG_BACKUP_SEMANTICS).open(path)?.into()
        } else {
            nt_create_file(self, path, &opts, 0)?
        };
        permissions.set_on_handle(handle.as_handle())
    }

    fn metadata_internal(
        &self,
        path: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        if path.is_absolute() {
            return Metadata::from_path(path, follow_links);
        }
        let mut opts = OpenOptions::new();
        opts.access_mode(FILE_READ_ATTRIBUTES);
        if !follow_links {
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let handle = nt_create_file(self, path, &opts, 0)?;
        Metadata::from_handle(handle.as_handle())
    }

    pub(crate) fn file_system_id(&self) -> io::Result<u64> {
        self.self_metadata()?.volume_serial_number().map(u64::from).ok_or_else(
            || io::Error::other("volume serial number unavailable"),
        )
    }

    pub(crate) fn same_file_handle(&self) -> io::Result<same_file::Handle> {
        same_file::Handle::from_file(self.0.try_clone()?.into())
    }

    pub(crate) fn same_file_handle_at(
        &self,
        path: &Path,
    ) -> io::Result<same_file::Handle> {
        let mut opts = OpenOptions::new();
        opts.access_mode(FILE_READ_ATTRIBUTES);
        let dir = self.open_dir_with(path, &opts)?;
        same_file::Handle::from_file(dir.0.into())
    }

    pub(crate) fn into_cursor(self) -> io::Result<(Dir, DirCursor)> {
        Ok((self, DirCursor))
    }
}

impl AsRawHandle for Dir {
    fn as_raw_handle(&self) -> RawHandle {
        self.0.as_raw_handle()
    }
}

impl AsHandle for Dir {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

impl AsHandle for crate::cursor::Dir {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}

impl AsRawHandle for crate::cursor::Dir {
    fn as_raw_handle(&self) -> RawHandle {
        self.as_handle().as_raw_handle()
    }
}

impl From<OwnedHandle> for crate::cursor::Dir {
    fn from(handle: OwnedHandle) -> crate::cursor::Dir {
        crate::cursor::Dir(Dir(handle))
    }
}

impl From<crate::cursor::Dir> for OwnedHandle {
    fn from(dir: crate::cursor::Dir) -> OwnedHandle {
        let crate::cursor::Dir(Dir(handle)) = dir;
        handle
    }
}

impl IntoRawHandle for crate::cursor::Dir {
    fn into_raw_handle(self) -> RawHandle {
        OwnedHandle::from(self).into_raw_handle()
    }
}

impl FromRawHandle for crate::cursor::Dir {
    unsafe fn from_raw_handle(handle: RawHandle) -> crate::cursor::Dir {
        // SAFETY: The caller transfers ownership of a valid handle.
        unsafe { OwnedHandle::from_raw_handle(handle) }.into()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OpenOptions {
    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
    custom_flags: u32,
    access_mode: Option<u32>,
    share_mode: u32,
    attributes: u32,
    security_qos_flags: u32,
}

impl OpenOptions {
    pub(crate) fn new() -> OpenOptions {
        OpenOptions {
            read: false,
            write: false,
            append: false,
            truncate: false,
            create: false,
            create_new: false,
            custom_flags: 0,
            access_mode: None,
            share_mode: FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            attributes: 0,
            security_qos_flags: 0,
        }
    }

    pub(crate) fn read(&mut self, yes: bool) {
        self.read = yes;
    }

    pub(crate) fn write(&mut self, yes: bool) {
        self.write = yes;
    }

    pub(crate) fn append(&mut self, yes: bool) {
        self.append = yes;
    }

    pub(crate) fn truncate(&mut self, yes: bool) {
        self.truncate = yes;
    }

    pub(crate) fn create(&mut self, yes: bool) {
        self.create = yes;
    }

    pub(crate) fn create_new(&mut self, yes: bool) {
        self.create_new = yes;
    }

    pub(crate) fn custom_flags(&mut self, flags: u32) {
        self.custom_flags = flags;
    }

    pub(crate) fn access_mode(&mut self, access: u32) {
        self.access_mode = Some(access);
    }

    pub(crate) fn share_mode(&mut self, mode: u32) {
        self.share_mode = mode;
    }

    pub(crate) fn attributes(&mut self, attributes: u32) {
        self.attributes = attributes;
    }

    pub(crate) fn security_qos_flags(&mut self, flags: u32) {
        self.security_qos_flags = flags | SECURITY_SQOS_PRESENT;
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<File> {
        self.std_options(0).open(path)
    }

    fn std_options(&self, extra_flags: u32) -> fs::OpenOptions {
        let mut opts = fs::OpenOptions::new();
        opts.read(self.read)
            .write(self.write)
            .append(self.append)
            .truncate(self.truncate)
            .create(self.create)
            .create_new(self.create_new)
            .custom_flags(self.custom_flags | extra_flags)
            .share_mode(self.share_mode)
            .attributes(self.attributes);
        if let Some(access) = self.access_mode {
            opts.access_mode(access);
        }
        if self.security_qos_flags != 0 {
            opts.security_qos_flags(self.security_qos_flags);
        }
        opts
    }

    fn access(&self) -> io::Result<u32> {
        if let Some(access) = self.access_mode {
            return Ok(access);
        }
        let invalid = || {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid open options")
        };
        if !self.write && !self.append {
            if self.truncate || self.create || self.create_new {
                return Err(invalid());
            }
        } else if self.append && self.truncate && !self.create_new {
            return Err(invalid());
        }
        Ok(match (self.read, self.write, self.append) {
            (true, false, false) => GENERIC_READ,
            (false, true, false) => GENERIC_WRITE,
            (true, true, false) => GENERIC_READ | GENERIC_WRITE,
            (false, _, true) => FILE_GENERIC_WRITE & !FILE_WRITE_DATA,
            (true, _, true) => {
                GENERIC_READ | (FILE_GENERIC_WRITE & !FILE_WRITE_DATA)
            }
            (false, false, false) => return Err(invalid()),
        })
    }

    fn disposition(&self) -> u32 {
        match (self.create, self.truncate, self.create_new) {
            (false, false, false) => FILE_OPEN,
            (true, false, false) => FILE_OPEN_IF,
            (false, true, false) => FILE_OVERWRITE,
            (true, true, false) => FILE_OVERWRITE_IF,
            (_, _, true) => FILE_CREATE,
        }
    }

    fn nt_flags(&self) -> u32 {
        let mut flags = 0;
        if self.custom_flags & FILE_FLAG_OVERLAPPED == 0 {
            flags |= FILE_SYNCHRONOUS_IO_NONALERT;
        }
        for (win32, nt) in [
            (FILE_FLAG_WRITE_THROUGH, FILE_WRITE_THROUGH),
            (FILE_FLAG_NO_BUFFERING, FILE_NO_INTERMEDIATE_BUFFERING),
            (FILE_FLAG_RANDOM_ACCESS, FILE_RANDOM_ACCESS),
            (FILE_FLAG_SEQUENTIAL_SCAN, FILE_SEQUENTIAL_ONLY),
            (FILE_FLAG_DELETE_ON_CLOSE, FILE_DELETE_ON_CLOSE),
            (FILE_FLAG_BACKUP_SEMANTICS, FILE_OPEN_FOR_BACKUP_INTENT),
            (FILE_FLAG_OPEN_REPARSE_POINT, FILE_OPEN_REPARSE_POINT),
            (FILE_FLAG_OPEN_NO_RECALL, FILE_OPEN_NO_RECALL),
            (FILE_FLAG_SESSION_AWARE, FILE_SESSION_AWARE),
        ] {
            if self.custom_flags & win32 != 0 {
                flags |= nt;
            }
        }
        if self.create_new {
            flags |= FILE_OPEN_REPARSE_POINT;
        }
        flags
    }
}

#[derive(Debug)]
pub(crate) struct DirCursor;

impl DirCursor {
    pub(crate) fn advance(
        &mut self,
        dir: &mut Dir,
        buf: &mut DirCursorBuffer,
    ) -> io::Result<bool> {
        buf.advance(dir)
    }
}

#[derive(Debug)]
pub(crate) struct DirCursorBuffer {
    raw: NonNull<u8>,
    /// The lenth, in bytes, of `raw`.
    capacity: usize,
    /// The current position of this buffer as a pointer into `raw`.
    cursor: NonNull<u8>,
    /// Whether the cursor has been advanced at least once.
    advanced: bool,
    /// Whether the stream has reached the end or failed.
    done: bool,
    /// The status of the buffer. i.e., whether we've reached the end.
    status: BufferStatus,
    /// The current file name, decoded from UTF-16 once per entry.
    file_name: OsString,
}

// SAFETY: This buffer exclusively owns the allocation at `raw`; `cursor`
// points into that allocation or one past its entries. Moving the buffer
// preserves both addresses, and any borrowed entry prevents a concurrent
// mutable borrow of the buffer.
unsafe impl Send for DirCursorBuffer {}

// SAFETY: Shared access only reads initialized record headers and the decoded
// file name. Refilling the allocation or changing the cursor requires
// exclusive access.
unsafe impl Sync for DirCursorBuffer {}

impl DirCursorBuffer {
    pub(crate) fn new() -> DirCursorBuffer {
        DirCursorBuffer::with_capacity(32 * (1 << 10))
    }

    pub(crate) fn reset(&mut self) {
        self.clear();
        self.done = false;
    }

    fn with_capacity(capacity: usize) -> DirCursorBuffer {
        let lay = layout(capacity);
        // SAFETY: OK because `lay` is guaranteed to be non-zero.
        let raw = match NonNull::new(unsafe { alloc(lay) }) {
            Some(raw) => raw,
            None => handle_alloc_error(lay),
        };
        DirCursorBuffer {
            raw,
            capacity,
            cursor: raw,
            status: BufferStatus::Empty,
            advanced: false,
            done: false,
            file_name: OsString::new(),
        }
    }

    fn advance(&mut self, dir: &Dir) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        if matches!(self.status, BufferStatus::LastEntry) {
            self.status = BufferStatus::Exhausted;
        }
        if matches!(self.status, BufferStatus::Empty | BufferStatus::Exhausted)
        {
            match self.get_file_information_by_handle_ex(dir) {
                Ok(true) => self.status = BufferStatus::Readable,
                result => {
                    // Report a failed read once so draining the stream ends.
                    self.done = true;
                    return result;
                }
            }
        }

        if !self.advanced {
            self.advanced = true;
        } else {
            // SAFETY: This is safe by the assumption that `NextEntryOffset` on
            // the raw dirent is correct.
            self.cursor = unsafe {
                let record = self.current_ptr();
                let next = self
                    .cursor
                    .as_ptr()
                    .add((*record).NextEntryOffset as usize);
                NonNull::new_unchecked(next)
            };
        }
        // SAFETY: The current record has an initialized header.
        if unsafe { (*self.current_ptr()).NextEntryOffset } == 0 {
            self.status = BufferStatus::LastEntry;
        }
        self.read_file_name();
        Ok(true)
    }

    fn read_file_name(&mut self) {
        let mut decoded = std::mem::take(&mut self.file_name);
        let record = self.current_ptr();

        // SAFETY: Firstly, we assume that `FileNameLength` (which is in
        // bytes, hence the division by 2) is correct. Secondly, we assume
        // this buffer is big enough to contain the entire directory entry.
        // Project the name from the buffer without borrowing the declared
        // one-element array. The record format is documented here:
        // https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_full_dir_info
        let mut file_name = unsafe {
            slice::from_raw_parts(
                (&raw const (*record).FileName).cast(),
                ((*record).FileNameLength / 2) as usize,
            )
        };
        // I'm unclear if there is a NUL terminator in the file name
        // returned. We check if there is one and drop it.
        if file_name.last() == Some(&0) {
            file_name = &file_name[..file_name.len() - 1];
        }
        from_wide_into(file_name, &mut decoded);
        self.file_name = decoded;
    }

    pub(crate) fn current(&self) -> DirEntry<'_> {
        // SAFETY: The current record has an initialized header.
        let metadata =
            unsafe { Metadata::from_file_full_dir_info(self.current_ptr()) };
        let file_type = metadata.file_type();

        DirEntry {
            file_name: Cow::Borrowed(&self.file_name),
            metadata,
            file_type,
        }
    }

    fn current_ptr(&self) -> *const FILE_FULL_DIR_INFO {
        assert!(self.advanced);
        assert!(matches!(
            self.status,
            BufferStatus::Readable | BufferStatus::LastEntry
        ));
        self.cursor.cast().as_ptr()
    }

    fn clear(&mut self) {
        self.file_name.clear();
        self.cursor = self.raw;
        self.advanced = false;
        self.status = BufferStatus::Empty;
    }

    fn get_file_information_by_handle_ex(
        &mut self,
        dir: &Dir,
    ) -> io::Result<bool> {
        self.clear();
        // SAFETY: This is safe because we have a valid handle, `self.raw` is
        // non-null and `capacity` is guaranteed to be a multiple of the
        // alignment of `FILE_FULL_DIR_INFO` (which is 8 bytes).
        let ret = unsafe {
            GetFileInformationByHandleEx(
                dir.as_raw_handle(),
                FileFullDirectoryInfo,
                self.raw.as_ptr() as *mut c_void,
                self.capacity as u32,
            )
        };
        if ret == 0 {
            // When the stream is exhausted (or just an empty directory),
            // GetFileInformationByHandleEx returns a specific error code.
            // Check for that, otherwise bail with an error.
            //
            // SAFETY: I don't believe there are any safety preconditions for
            // calling this routine.
            let err = unsafe { GetLastError() };
            if err == ERROR_NO_MORE_FILES {
                return Ok(false);
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        // At this point, we know our buffer must have at least one entry.
        Ok(true)
    }
}

impl Drop for DirCursorBuffer {
    fn drop(&mut self) {
        // SAFETY: OK because `self.raw` hasn't been freed yet, was created
        // by `alloc` and we use the same layout as the one we used to create
        // the allocation.
        unsafe {
            dealloc(self.raw.as_ptr(), layout(self.capacity));
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum BufferStatus {
    Empty,
    Readable,
    LastEntry,
    Exhausted,
}

#[derive(Clone)]
pub(crate) struct DirEntry<'a> {
    file_name: Cow<'a, OsStr>,
    metadata: Metadata,
    file_type: FileType,
}

impl<'a> DirEntry<'a> {
    pub(crate) fn from_root(
        path: &'a Path,
        metadata: &Metadata,
    ) -> DirEntry<'a> {
        let file_type = metadata.file_type();
        let file_name = path.file_name().unwrap_or(path.as_os_str());
        DirEntry {
            file_name: Cow::Borrowed(file_name),
            metadata: metadata.clone(),
            file_type,
        }
    }

    pub(crate) fn file_name(&self) -> &OsStr {
        &self.file_name
    }

    pub(crate) fn is_hidden(&self) -> bool {
        crate::os::is_dotfile(self.file_name()) || self.metadata.is_hidden()
    }

    pub(crate) fn file_type(&self) -> FileType {
        self.file_type
    }

    pub(crate) fn metadata(&self) -> Metadata {
        self.metadata.clone()
    }

    pub(crate) fn with_metadata(
        mut self,
        metadata: &Metadata,
    ) -> DirEntry<'a> {
        self.file_type = metadata.file_type();
        self.metadata = metadata.clone();
        self
    }

    pub(crate) fn borrowed(&self) -> DirEntry<'_> {
        DirEntry {
            file_name: Cow::Borrowed(self.file_name()),
            metadata: self.metadata.clone(),
            file_type: self.file_type,
        }
    }

    pub(crate) fn into_owned(self) -> DirEntry<'static> {
        DirEntry {
            file_name: Cow::Owned(self.file_name.into_owned()),
            metadata: self.metadata,
            file_type: self.file_type,
        }
    }
}

impl<'a> std::fmt::Debug for DirEntry<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("DirEntry")
            .field(
                "file_name",
                &crate::util::U16s::new(self.file_name.encode_wide()),
            )
            .field("file_type", &self.file_type)
            .finish()
    }
}

/// Returns the allocation layout used for constructing the directory buffer
/// with the given capacity (in bytes).
///
/// This panics if the given length isn't a multiple of the alignment of
/// `FILE_FULL_DIR_INFO` or is `0` or is bigger than `u32::MAX`.
fn layout(capacity: usize) -> Layout {
    let align = align_of::<FILE_FULL_DIR_INFO>();
    assert!(capacity > 0, "capacity must be greater than 0");
    assert!(capacity % align == 0, "capacity must be a multiple of alignment");
    assert!(
        capacity < u32::MAX as usize,
        "capacity must be smaller than u32::MAX"
    );
    Layout::from_size_align(capacity, align).expect("failed to create Layout")
}

fn mark_for_deletion(handle: BorrowedHandle<'_>) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true.into() };
    // SAFETY: The borrowed handle is valid and info has the size and
    // alignment required for FILE_DISPOSITION_INFO.
    let result = unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn nt_create_file(
    dir: &Dir,
    path: &Path,
    opts: &OpenOptions,
    create_options: u32,
) -> io::Result<OwnedHandle> {
    let mut path = to_u16s_without_nul(path)?;
    // NtCreateFile expects native separators in its relative names.
    for unit in &mut path {
        if *unit == u16::from(b'/') {
            *unit = u16::from(b'\\');
        }
    }
    let path = UnicodeStrRef::from_slice(&path)?;
    nt_create_file_with_name(
        Some(dir.0.as_handle()),
        &path,
        opts,
        create_options,
    )
}

fn nt_create_file_with_name(
    root: Option<BorrowedHandle<'_>>,
    path: &UnicodeStrRef<'_>,
    opts: &OpenOptions,
    create_options: u32,
) -> io::Result<OwnedHandle> {
    let mut handle = ptr::null_mut();
    let mut desired_access = opts.access()? | SYNCHRONIZE;
    if opts.custom_flags & FILE_FLAG_DELETE_ON_CLOSE != 0 {
        desired_access |= DELETE;
    }
    let attributes = if opts.custom_flags & FILE_FLAG_POSIX_SEMANTICS == 0 {
        OBJ_CASE_INSENSITIVE
    } else {
        0
    };
    let mut object_attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root.map_or(ptr::null_mut(), |dir| dir.as_raw_handle()),
        ObjectName: path.as_ptr().cast_mut(),
        Attributes: attributes,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut security_qos = SECURITY_QUALITY_OF_SERVICE {
        Length: size_of::<SECURITY_QUALITY_OF_SERVICE>() as u32,
        ImpersonationLevel: ((opts.security_qos_flags >> 16) & 3) as i32,
        ContextTrackingMode: Into::into(
            opts.security_qos_flags & SECURITY_CONTEXT_TRACKING != 0,
        ),
        EffectiveOnly: Into::into(
            opts.security_qos_flags & SECURITY_EFFECTIVE_ONLY != 0,
        ),
    };
    if opts.security_qos_flags & SECURITY_SQOS_PRESENT != 0 {
        object_attributes.SecurityQualityOfService =
            (&mut security_qos as *mut SECURITY_QUALITY_OF_SERVICE).cast();
    }
    let mut io_status = IO_STATUS_BLOCK {
        Anonymous: IO_STATUS_BLOCK_0 { Status: STATUS_PENDING },
        Information: 0,
    };
    let create_options = create_options | opts.nt_flags();
    let attributes = if opts.attributes == 0 {
        FILE_ATTRIBUTE_NORMAL
    } else {
        opts.attributes
    };
    // SAFETY: The directory handle is valid. The name, object attributes,
    // security options and output storage remain alive throughout this call.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            desired_access,
            &object_attributes,
            &mut io_status,
            ptr::null(),
            attributes,
            opts.share_mode,
            opts.disposition(),
            create_options,
            ptr::null(),
            0,
        )
    };
    if status == 0 {
        // SAFETY: STATUS_SUCCESS guarantees that the returned handle is open
        // and owned by the caller.
        unsafe { Ok(OwnedHandle::from_raw_handle(handle)) }
    } else {
        // SAFETY: I don't believe there are any preconditions to satisfy.
        let err = unsafe { RtlNtStatusToDosError(status) };
        Err(io::Error::from_raw_os_error(err as i32))
    }
}
