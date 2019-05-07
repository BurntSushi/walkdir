use std::{
    alloc::{Layout, alloc, dealloc, handle_alloc_error},
    borrow::Cow,
    ffi::OsStr,
    fs::File,
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
    ptr::NonNull,
};

use crate::os::{
    linux::dirent::RawDirEntry,
    unix::{
        Dir as UnixDir, DirEntry, FileType, Metadata, Permissions,
        util::to_err_with,
    },
};

pub(crate) use crate::os::unix::OpenOptions;

#[derive(Debug)]
pub(crate) struct Dir(UnixDir);

impl Dir {
    pub(crate) const SUPPORTS_RELATIVE: bool = UnixDir::SUPPORTS_RELATIVE;

    pub(crate) fn open_with(
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        UnixDir::open_with(path, opts).map(Dir)
    }

    pub(crate) fn try_clone(&self) -> io::Result<Dir> {
        self.0.try_clone().map(Dir)
    }

    pub(crate) fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.0.create_dir(path)
    }

    pub(crate) fn open_dir_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        self.0.open_dir_with(path, opts).map(Dir)
    }

    pub(crate) fn open_nofollow(
        parent: Option<&Dir>,
        path: &Path,
    ) -> io::Result<Dir> {
        UnixDir::open_nofollow(parent.map(|dir| &dir.0), path).map(Dir)
    }

    pub(crate) fn open_file_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<File> {
        self.0.open_file_with(path, opts)
    }

    pub(crate) fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.0.remove_file(path)
    }

    pub(crate) fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.0.remove_dir(path)
    }

    pub(crate) fn rename(
        &self,
        from: &Path,
        to_dir: &Dir,
        to: &Path,
    ) -> io::Result<()> {
        self.0.rename(from, &to_dir.0, to)
    }

    pub(crate) fn self_metadata(&self) -> io::Result<Metadata> {
        self.0.self_metadata()
    }

    pub(crate) fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        self.0.metadata(path)
    }

    pub(crate) fn symlink_metadata(
        &self,
        path: &Path,
    ) -> io::Result<Metadata> {
        self.0.symlink_metadata(path)
    }

    pub(crate) fn set_permissions(
        &self,
        path: &Path,
        permissions: Permissions,
    ) -> io::Result<()> {
        self.0.set_permissions(path, permissions)
    }

    pub(crate) fn file_system_id(&self) -> io::Result<u64> {
        self.0.file_system_id()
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

    pub(crate) fn into_cursor(self) -> io::Result<(Dir, DirCursor)> {
        Ok((self, DirCursor))
    }
}

impl AsRawFd for Dir {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl AsFd for Dir {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl From<OwnedFd> for Dir {
    fn from(fd: OwnedFd) -> Dir {
        Dir(fd.into())
    }
}

impl From<Dir> for OwnedFd {
    fn from(dir: Dir) -> OwnedFd {
        dir.0.into()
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

/// A buffer for reading directory entries from a `getdents` buffer.
///
/// This cursor allocates space internally for storing one or more Linux
/// directory entries, and exposes an API for cheaply iterating over those
/// directory entries.
///
/// A cursor can and should be reused across multiple calls to `getdents`. A
/// cursor is not tied to any one particular directory.
#[derive(Debug)]
pub(crate) struct DirCursorBuffer {
    /// Spiritually, this is a *mut RawDirEntry. Unfortunately, this doesn't
    /// quite make sense since a value with type `RawDirEntry` does not
    /// actually have a size of `size_of::<RawDirEntry>()` due to the way in
    /// which the entry's name is stored in a flexible array member.
    ///
    /// With that said, we do transmute bytes in this buffer to a
    /// `RawDirEntry`, which lets us read the members of the struct (including
    /// the flexible array member) correctly. However, because of that, we need
    /// to make sure our memory has the correct alignment. Hence, this is why
    /// we use a raw `*mut u8` created by the std::alloc APIs. If there was an
    /// easy way to control alignment with a `Vec<u8>`, then we could use that
    /// instead. (It is indeed possible, but seems fragile.)
    ///
    /// Since a `RawDirEntry` is inherently not safe to use because of its
    /// flexible array member, it is converted to a `DirEntry` (cheaply,
    /// without allocation) before being exposed to the caller.
    raw: NonNull<u8>,
    /// The lenth, in bytes, of all valid entries in `raw`.
    len: usize,
    /// The lenth, in bytes, of `raw`.
    capacity: usize,
    /// The current position of this buffer as a pointer into `raw`.
    cursor: NonNull<u8>,
    /// Whether the cursor has been advanced at least once.
    advanced: bool,
    /// Whether we've listed all entries or not.
    done: bool,
    /// The current entry's type, resolving unknown types with metadata.
    file_type: Option<FileType>,
}

// SAFETY: This buffer exclusively owns the allocation at `raw`; `cursor`
// points into that allocation or one past its entries. Moving the buffer
// preserves both addresses, and any borrowed entry prevents a concurrent
// mutable borrow of the buffer.
unsafe impl Send for DirCursorBuffer {}

// SAFETY: Shared access only reads initialized records and their names.
// Refilling the allocation or changing the cursor requires exclusive access.
unsafe impl Sync for DirCursorBuffer {}

impl DirCursorBuffer {
    /// Create a new cursor for reading directory entries.
    ///
    /// It is beneficial to reuse a cursor in multiple calls to `getdents`. A
    /// cursor can be used with any number of directories.
    pub(crate) fn new() -> DirCursorBuffer {
        DirCursorBuffer::with_capacity(32 * (1 << 10))
    }

    pub(crate) fn reset(&mut self) {
        self.clear();
        self.done = false;
    }

    /// Create a new cursor with the specified capacity. The capacity given
    /// should be in bytes, and must be a multiple of the alignment of a raw
    /// directory entry.
    fn with_capacity(capacity: usize) -> DirCursorBuffer {
        let lay = layout(capacity);
        // SAFETY: OK because `lay` is guaranteed to be non-zero.
        let raw = match NonNull::new(unsafe { alloc(lay) }) {
            Some(raw) => raw,
            None => handle_alloc_error(lay),
        };
        DirCursorBuffer {
            raw,
            len: 0,
            capacity,
            cursor: raw,
            advanced: false,
            done: false,
            file_type: None,
        }
    }

    /// Advance this cursor to the next directory entry. If there are no more
    /// directory entries to read, then this returns false.
    ///
    /// Calling `current()` after `advance` is guaranteed to panic when this
    /// returns false. Conversely, calling `current()` after `advance` is
    /// guaranteed not to panic when this returns true.
    fn advance(&mut self, dir: &Dir) -> io::Result<bool> {
        if self.done {
            return Ok(false);
        }
        self.file_type = None;
        if self.advanced {
            // SAFETY: This is safe by the assumption that `d_reclen` on the
            // raw dirent is correct.
            self.cursor = unsafe {
                let raw = self.current_raw();
                let next = self.cursor.as_ptr().add(raw.record_len());
                NonNull::new_unchecked(next)
            };
        }
        if self.is_buffer_exhausted() {
            let result = self.getdents64(dir);
            let ok = match result {
                Ok(ok) => ok,
                Err(err) => {
                    // Report a failed read once so draining the stream ends.
                    // Interrupted syscalls are retried by getdents64.
                    self.done = true;
                    return Err(err);
                }
            };
            if !ok {
                self.done = true;
                return Ok(false);
            }
        }
        self.advanced = true;
        self.file_type = Some(match self.current_raw().file_type() {
            Some(file_type) => file_type,
            None => dir
                .symlink_metadata(Path::new(self.current_file_name()))?
                .file_type(),
        });
        Ok(true)
    }

    /// Return the current directory entry in this cursor.
    ///
    /// This panics if the cursor has been exhausted, or if the cursor has not
    /// yet had `advance` called.
    ///
    /// Calling `current()` after `advance` is guaranteed to panic when this
    /// returns false. Conversely, calling `current()` after `advance` is
    /// guaranteed not to panic when this returns true.
    pub(crate) fn current<'a>(&'a self) -> DirEntry<'a> {
        let raw = self.current_raw();
        DirEntry {
            file_name: Cow::Borrowed(self.current_file_name()),
            file_type: self.file_type.expect("no current directory entry"),
            ino: raw.ino(),
        }
    }

    fn current_file_name(&self) -> &OsStr {
        // SAFETY: getdents64 writes a NUL-terminated name in the record. The
        // pointer comes from the buffer, which remains borrowed by the name.
        let name = unsafe { RawDirEntry::file_name(self.current_ptr()) };
        OsStr::from_bytes(name.to_bytes())
    }

    fn current_raw(&self) -> &RawDirEntry {
        // SAFETY: getdents64 initializes the fixed fields of each record,
        // which starts at an aligned position in the buffer.
        unsafe { &*self.current_ptr() }
    }

    fn current_ptr(&self) -> *const RawDirEntry {
        assert!(self.advanced);
        assert!(!self.is_buffer_exhausted());
        self.cursor.cast().as_ptr()
    }

    fn is_buffer_exhausted(&self) -> bool {
        self.cursor.as_ptr() >= self.raw.as_ptr().wrapping_add(self.len)
    }

    fn clear(&mut self) {
        self.cursor = self.raw;
        self.len = 0;
        self.advanced = false;
        self.file_type = None;
    }

    fn getdents64(&mut self, dir: &Dir) -> io::Result<bool> {
        self.clear();
        let res = loop {
            // SAFETY: The descriptor is valid, self.raw is non-null and
            // self.capacity reflects the allocated amount.
            let result = to_err_with(|| unsafe {
                libc::syscall(
                    libc::SYS_getdents64,
                    dir.as_raw_fd(),
                    self.raw.as_ptr() as *mut RawDirEntry,
                    self.capacity,
                )
            });
            match result {
                Ok(res) => break res,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                    continue;
                }
                // An unlinked directory is exhausted.
                Err(err) if err.raw_os_error() == Some(libc::ENOENT) => {
                    return Ok(false);
                }
                Err(err) => return Err(err),
            }
        };
        if res == 0 {
            return Ok(false);
        }
        // OK because we know our capacity fits into a usize.
        // Also, for sanity sake, we ensure that `res` can be
        // no smaller than `0`.
        self.len = usize::try_from(res.max(0)).unwrap();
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

/// Returns the allocation layout used for constructing the getdents buffer
/// with the given capacity (in bytes).
///
/// This panics if the given length isn't a multiple of the alignment of
/// `RawDirEntry` or is `0`.
fn layout(capacity: usize) -> Layout {
    let align = align_of::<RawDirEntry>();
    assert!(capacity > 0, "capacity must be greater than 0");
    assert!(capacity % align == 0, "capacity must be a multiple of alignment");
    Layout::from_size_align(capacity, align).expect("failed to create Layout")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::{Dir, DirCursorBuffer, OpenOptions};
    use crate::tests::util::TempDir;

    // musl includes O_PATH in O_ACCMODE, which OpenOptions masks out.
    #[cfg(not(target_env = "musl"))]
    #[test]
    fn permanent_read_error_is_terminal() {
        let tmpdir = TempDir::new();
        let mut opts = OpenOptions::new();
        opts.read(true);
        opts.custom_flags(libc::O_PATH);
        // O_PATH supplies a valid directory descriptor that cannot be read.
        let dir = Dir::open_with(tmpdir.path(), &opts).unwrap();
        let mut buffer = DirCursorBuffer::new();
        let err = buffer.advance(&dir).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EBADF));
        assert!(!buffer.advance(&dir).unwrap());
        assert!(!buffer.advance(&dir).unwrap());

        // A failed stream's allocation can still be reused for another one.
        buffer.reset();
        let mut opts = OpenOptions::new();
        opts.read(true);
        let dir = Dir::open_with(tmpdir.path(), &opts).unwrap();
        assert!(buffer.advance(&dir).unwrap());
    }

    #[test]
    fn read_multiple_buffers() {
        let tmpdir = TempDir::new();
        tmpdir.touch_all(&["h", "g", "f", "e", "d", "c", "b", "a"]);

        let mut opts = OpenOptions::new();
        opts.read(true);
        let (mut dir, mut cursor) = Dir::open_with(tmpdir.path(), &opts)
            .unwrap()
            .into_cursor()
            .unwrap();
        let mut buffer = DirCursorBuffer::with_capacity(128);
        let mut names = vec![];
        while cursor.advance(&mut dir, &mut buffer).unwrap() {
            names.push(buffer.current().file_name().to_os_string());
        }

        names.sort_unstable();
        let expected: Vec<_> =
            [".", "..", "a", "b", "c", "d", "e", "f", "g", "h"]
                .into_iter()
                .map(OsString::from)
                .collect();
        assert_eq!(names, expected);
        assert!(!cursor.advance(&mut dir, &mut buffer).unwrap());
    }
}
