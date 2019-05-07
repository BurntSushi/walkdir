#![allow(dead_code)]
use std::{
    borrow::Cow,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    mem::ManuallyDrop,
    os::fd::{
        AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd,
    },
    path::Path,
    ptr::NonNull,
};

cfg_select! {
    target_os = "wasi" => {
        use std::os::wasi::ffi::OsStrExt;
    }
    _ => {
        use std::os::unix::ffi::OsStrExt;
    }
}

cfg_select! {
    not(any(
        all(target_os = "linux", not(target_env = "musl")),
        target_os = "l4re",
        target_os = "hurd",
    )) => {
        use libc::{open as open64, openat as openat64, readdir as readdir64};
    }
    _ => {
        use libc::{open64, openat64, readdir64};
    }
}

use crate::os::unix::{
    FileType, Metadata, Permissions,
    dirent::RawDirEntry,
    errno,
    util::{path_with_cstr, to_err_with},
};

#[derive(Debug)]
pub(crate) struct Dir(DirInner);

#[derive(Debug)]
enum DirInner {
    Fd(OwnedFd),
    Stream(DirStream),
}

impl Dir {
    pub(crate) const SUPPORTS_RELATIVE: bool = true;

    pub(crate) fn open_with(
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        let fd = opts.open_fd(path, libc::O_DIRECTORY)?;
        Ok(Dir(DirInner::Fd(fd)))
    }

    pub(crate) fn try_clone(&self) -> io::Result<Dir> {
        let fd = self.as_fd().try_clone_to_owned()?;
        Ok(Dir(DirInner::Fd(fd)))
    }

    pub(crate) fn self_metadata(&self) -> io::Result<Metadata> {
        Metadata::from_fstat(self.as_fd())
    }

    pub(crate) fn open_file_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<File> {
        opts.open_fd_at(self.as_fd(), path, 0).map(File::from)
    }

    pub(crate) fn remove_file(&self, path: &Path) -> io::Result<()> {
        path_with_cstr(path, &|path| {
            // SAFETY: The directory descriptor is valid and path is
            // NUL-terminated with no interior NUL bytes.
            to_err_with(|| unsafe {
                libc::unlinkat(self.as_raw_fd(), path.as_ptr(), 0)
            })?;
            Ok(())
        })
    }

    pub(crate) fn remove_dir(&self, path: &Path) -> io::Result<()> {
        path_with_cstr(path, &|path| {
            // SAFETY: The directory descriptor is valid and path is
            // NUL-terminated with no interior NUL bytes.
            to_err_with(|| unsafe {
                libc::unlinkat(
                    self.as_raw_fd(),
                    path.as_ptr(),
                    libc::AT_REMOVEDIR,
                )
            })?;
            Ok(())
        })
    }

    pub(crate) fn rename(
        &self,
        from: &Path,
        to_dir: &Dir,
        to: &Path,
    ) -> io::Result<()> {
        path_with_cstr(from, &|from| {
            path_with_cstr(to, &|to| {
                // SAFETY: Both directory descriptors are valid and both
                // paths are NUL-terminated with no interior NUL bytes.
                to_err_with(|| unsafe {
                    libc::renameat(
                        self.as_raw_fd(),
                        from.as_ptr(),
                        to_dir.as_raw_fd(),
                        to.as_ptr(),
                    )
                })?;
                Ok(())
            })
        })
    }

    pub(crate) fn create_dir(&self, path: &Path) -> io::Result<()> {
        path_with_cstr(path, &|path| {
            // SAFETY: The directory descriptor is valid and path is
            // NUL-terminated with no interior NUL bytes.
            to_err_with(|| unsafe {
                libc::mkdirat(self.as_raw_fd(), path.as_ptr(), 0o777)
            })?;
            Ok(())
        })
    }

    pub(crate) fn open_dir_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        let fd = opts.open_fd_at(self.as_fd(), path, libc::O_DIRECTORY)?;
        Ok(Dir(DirInner::Fd(fd)))
    }

    pub(crate) fn open_nofollow(
        parent: Option<&Dir>,
        path: &Path,
    ) -> io::Result<Dir> {
        let mut opts = OpenOptions::new();
        opts.read(true);
        opts.custom_flags(libc::O_NOFOLLOW);
        match parent {
            Some(dir) => dir.open_dir_with(path, &opts),
            None => Dir::open_with(path, &opts),
        }
    }

    pub(crate) fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        Metadata::from_fstatat(self.as_fd(), path, true)
    }

    pub(crate) fn symlink_metadata(
        &self,
        path: &Path,
    ) -> io::Result<Metadata> {
        Metadata::from_fstatat(self.as_fd(), path, false)
    }

    #[cfg(unix)]
    pub(crate) fn set_permissions(
        &self,
        path: &Path,
        permissions: Permissions,
    ) -> io::Result<()> {
        path_with_cstr(path, &|path| {
            // SAFETY: The directory descriptor is valid and path is
            // NUL-terminated with no interior NUL bytes.
            to_err_with(|| unsafe {
                libc::fchmodat(
                    self.as_raw_fd(),
                    path.as_ptr(),
                    permissions.mode() as libc::mode_t,
                    0,
                )
            })?;
            Ok(())
        })
    }

    #[cfg(target_os = "wasi")]
    pub(crate) fn set_permissions(
        &self,
        _path: &Path,
        _permissions: Permissions,
    ) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(crate) fn file_system_id(&self) -> io::Result<u64> {
        self.self_metadata().map(|metadata| metadata.dev())
    }

    pub(crate) fn same_file_handle(&self) -> io::Result<same_file::Handle> {
        cfg_select_expr! {
            target_os = "wasi" => Err(io::Error::other(
                "same-file is not supported on this platform.",
            )),
            _ => same_file::Handle::from_file(
                self.as_fd().try_clone_to_owned()?.into(),
            ),
        }
    }

    pub(crate) fn same_file_handle_at(
        &self,
        path: &Path,
    ) -> io::Result<same_file::Handle> {
        cfg_select_expr! {
            target_os = "wasi" => {
                let _ = path;
                self.same_file_handle()
            },
            _ => {
                let mut opts = OpenOptions::new();
                opts.read(true);
                let fd = opts.open_fd_at(self.as_fd(), path, libc::O_DIRECTORY)?;
                same_file::Handle::from_file(fd.into())
            },
        }
    }

    pub(crate) fn into_cursor(self) -> io::Result<(Dir, DirCursor)> {
        let DirInner::Fd(fd) = self.0 else {
            unreachable!("directory already has a stream");
        };
        // SAFETY: By construction, this file descriptor is guaranteed
        // to be valid.
        let dirp = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        let Some(dirp) = NonNull::new(dirp) else {
            return Err(io::Error::last_os_error());
        };
        // The stream now owns and closes the descriptor. Keep a view of the
        // descriptor for directory-relative operations without closing it twice.
        let stream = DirStream { dirp, fd: ManuallyDrop::new(fd) };
        Ok((Dir(DirInner::Stream(stream)), DirCursor { done: false }))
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
    custom_flags: i32,
    mode: libc::mode_t,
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
            mode: 0o666,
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

    pub(crate) fn custom_flags(&mut self, flags: i32) {
        self.custom_flags = flags;
    }

    pub(crate) fn mode(&mut self, mode: u32) {
        self.mode = mode as libc::mode_t;
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<File> {
        self.open_fd(path, 0).map(File::from)
    }

    fn open_fd(&self, path: &Path, extra_flags: i32) -> io::Result<OwnedFd> {
        path_with_cstr(path, &|path| {
            let flags = self.flags()? | extra_flags;
            // SAFETY: `path` is NUL-terminated and has no interior NUL bytes.
            let fd = unsafe {
                to_err_with(|| {
                    open64(path.as_ptr(), flags, self.mode as libc::c_int)
                })?
            };
            // SAFETY: The successful open transferred ownership of `fd` to us.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        })
    }

    fn open_fd_at(
        &self,
        dir: BorrowedFd<'_>,
        path: &Path,
        extra_flags: i32,
    ) -> io::Result<OwnedFd> {
        path_with_cstr(path, &|path| {
            let flags = self.flags()? | extra_flags;
            // SAFETY: The directory descriptor is valid and path is
            // NUL-terminated with no interior NUL bytes.
            let fd = unsafe {
                to_err_with(|| {
                    openat64(
                        dir.as_raw_fd(),
                        path.as_ptr(),
                        flags,
                        self.mode as libc::c_int,
                    )
                })?
            };
            // SAFETY: The successful open transferred ownership of fd to us.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        })
    }

    fn flags(&self) -> io::Result<i32> {
        let invalid = || io::Error::from_raw_os_error(libc::EINVAL);
        let access = match (self.read, self.write, self.append) {
            (true, false, false) => libc::O_RDONLY,
            (false, true, false) => libc::O_WRONLY,
            (true, true, false) => libc::O_RDWR,
            (false, _, true) => libc::O_WRONLY | libc::O_APPEND,
            (true, _, true) => libc::O_RDWR | libc::O_APPEND,
            (false, false, false) => return Err(invalid()),
        };
        if !self.write && !self.append {
            if self.truncate || self.create || self.create_new {
                return Err(invalid());
            }
        } else if self.append && self.truncate && !self.create_new {
            return Err(invalid());
        }
        let creation = match (self.create, self.truncate, self.create_new) {
            (false, false, false) => 0,
            (true, false, false) => libc::O_CREAT,
            (false, true, false) => libc::O_TRUNC,
            (true, true, false) => libc::O_CREAT | libc::O_TRUNC,
            (_, _, true) => libc::O_CREAT | libc::O_EXCL,
        };
        Ok(libc::O_CLOEXEC
            | access
            | creation
            | (self.custom_flags & !libc::O_ACCMODE))
    }
}

impl AsFd for Dir {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match &self.0 {
            DirInner::Fd(fd) => fd.as_fd(),
            DirInner::Stream(stream) => stream.fd.as_fd(),
        }
    }
}

impl AsRawFd for Dir {
    fn as_raw_fd(&self) -> RawFd {
        self.as_fd().as_raw_fd()
    }
}

impl From<OwnedFd> for Dir {
    fn from(fd: OwnedFd) -> Dir {
        Dir(DirInner::Fd(fd))
    }
}

impl From<Dir> for OwnedFd {
    fn from(dir: Dir) -> OwnedFd {
        let DirInner::Fd(fd) = dir.0 else {
            unreachable!("directory streams only expose a borrowed Dir");
        };
        fd
    }
}

impl AsFd for crate::cursor::Dir {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl AsRawFd for crate::cursor::Dir {
    fn as_raw_fd(&self) -> RawFd {
        self.as_fd().as_raw_fd()
    }
}

impl From<OwnedFd> for crate::cursor::Dir {
    fn from(fd: OwnedFd) -> crate::cursor::Dir {
        crate::cursor::Dir(fd.into())
    }
}

impl From<crate::cursor::Dir> for OwnedFd {
    fn from(dir: crate::cursor::Dir) -> OwnedFd {
        dir.0.into()
    }
}

impl IntoRawFd for crate::cursor::Dir {
    fn into_raw_fd(self) -> RawFd {
        OwnedFd::from(self).into_raw_fd()
    }
}

impl FromRawFd for crate::cursor::Dir {
    unsafe fn from_raw_fd(fd: RawFd) -> crate::cursor::Dir {
        // SAFETY: The caller transfers ownership of a valid descriptor.
        unsafe { OwnedFd::from_raw_fd(fd) }.into()
    }
}

/// An abstraction around a `*DIR` from libc.
///
/// This owns the underlying file descriptor, which will be closed on drop.
#[derive(Debug)]
struct DirStream {
    dirp: NonNull<libc::DIR>,
    fd: ManuallyDrop<OwnedFd>,
}

// SAFETY: The stream can move between threads. Reading it requires exclusive
// access to its enclosing Dir.
unsafe impl Send for DirStream {}
// SAFETY: Shared access only uses the descriptor for independent directory
// operations. Reading the stream requires exclusive access to its enclosing Dir.
unsafe impl Sync for DirStream {}

#[derive(Debug)]
pub(crate) struct DirCursor {
    done: bool,
}

impl DirCursor {
    pub(crate) fn advance(
        &mut self,
        dir: &mut Dir,
        buf: &mut DirCursorBuffer,
    ) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        let DirInner::Stream(stream) = &dir.0 else {
            unreachable!("directory has no stream");
        };
        buf.reset();
        let raw = loop {
            // A null result signals either an error or end of stream. Clear
            // errno before reading so we can tell the difference.
            errno::clear();
            // SAFETY: The stream owns a valid, non-null DIR pointer.
            let raw = unsafe { readdir64(stream.dirp.as_ptr()) };
            // SAFETY: A non-null result points to a record owned by dir's
            // stream and remains valid until the next read.
            if let Some(raw) = unsafe { RawDirEntry::new(&*dir, raw) } {
                break raw;
            }
            let code = errno::errno();
            if code == libc::EINTR {
                continue;
            }
            self.done = true;
            return match code {
                0 => Ok(false),
                _ => Err(io::Error::from_raw_os_error(code)),
            };
        };
        let file_name = OsStr::from_bytes(raw.file_name().to_bytes());
        let file_type = match raw.file_type() {
            Some(file_type) => file_type,
            None => {
                // Some filesystems require a stat call to determine the type.
                Metadata::from_fstatat(
                    dir.as_fd(),
                    Path::new(file_name),
                    false,
                )?
                .file_type()
            }
        };
        buf.file_name.push(file_name);
        buf.file_type = Some(file_type);
        buf.ino = raw.ino();
        Ok(true)
    }
}

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: OK because our *DIR pointer is guaranteed to be non-null
        // and is also valid by construction.
        //
        // We explicitly ignore any possible errors here, which generally
        // shouldn't happen. (Because an error only occurs when providing an
        // invalid *DIR pointer.)
        unsafe { libc::closedir(self.dirp.as_ptr()) };
    }
}

/// Storage for the current entry, independent of the directory stream.
#[derive(Debug)]
pub(crate) struct DirCursorBuffer {
    file_name: OsString,
    file_type: Option<FileType>,
    ino: u64,
}

impl DirCursorBuffer {
    pub(crate) fn new() -> DirCursorBuffer {
        DirCursorBuffer { file_name: OsString::new(), file_type: None, ino: 0 }
    }

    pub(crate) fn reset(&mut self) {
        self.file_name.clear();
        self.file_type = None;
        self.ino = 0;
    }

    pub(crate) fn current(&self) -> DirEntry<'_> {
        DirEntry {
            file_name: Cow::Borrowed(&self.file_name),
            file_type: self.file_type.expect("no current directory entry"),
            ino: self.ino,
        }
    }
}

#[derive(Clone)]
pub(crate) struct DirEntry<'a> {
    pub(crate) file_name: Cow<'a, OsStr>,
    pub(crate) file_type: FileType,
    pub(crate) ino: u64,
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
            file_type,
            ino: metadata.ino(),
        }
    }

    pub(crate) fn file_name(&self) -> &OsStr {
        &self.file_name
    }

    pub(crate) fn is_hidden(&self) -> bool {
        crate::os::is_dotfile(self.file_name())
    }

    pub(crate) fn file_type(&self) -> FileType {
        self.file_type
    }

    pub(crate) fn ino(&self) -> u64 {
        self.ino
    }

    pub(crate) fn with_metadata(
        mut self,
        metadata: &Metadata,
    ) -> DirEntry<'a> {
        self.file_type = metadata.file_type();
        self.ino = metadata.ino();
        self
    }

    pub(crate) fn borrowed(&self) -> DirEntry<'_> {
        DirEntry {
            file_name: Cow::Borrowed(self.file_name()),
            file_type: self.file_type,
            ino: self.ino,
        }
    }

    pub(crate) fn into_owned(self) -> DirEntry<'static> {
        DirEntry {
            file_name: Cow::Owned(self.file_name.into_owned()),
            file_type: self.file_type,
            ino: self.ino,
        }
    }
}

impl<'a> std::fmt::Debug for DirEntry<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("DirEntry")
            .field("file_name", &super::util::Bytes(self.file_name.as_bytes()))
            .field("file_type", &self.file_type)
            .field("ino", &self.ino)
            .finish()
    }
}
