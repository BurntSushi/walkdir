use std::{ffi::CStr, fmt};

use crate::os::unix::FileType;

/// A raw directory entry used to read entries from Linux's getdents64 syscall.
///
/// The flexible `d_name` field marks the start of the filename bytes in the
/// original buffer. References to the header only cover its fixed fields.
#[derive(Clone)]
#[repr(C)]
pub(crate) struct RawDirEntry {
    d_ino: u64,
    d_off: u64,
    d_reclen: u16,
    d_type: u8,
    d_name: [u8; 0],
}

impl fmt::Debug for RawDirEntry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("RawDirEntry")
            .field("d_ino", &self.ino())
            .field("d_off", &self.d_off)
            .field("d_reclen", &self.d_reclen)
            .field("d_type", &self.file_type())
            // Reading the name is not safe, and we can't guarantee its
            // safety in the context of this Debug impl unfortunately. We
            // *could* use a small fixed size array instead of [u8; 0] as the
            // representation, which would at least let us safely read a prefix
            // to show here, but it's not clear what cost that would have
            // (probably none?) or whether it's worth it.
            .field("d_name", &"<N/A>")
            .finish()
    }
}

impl RawDirEntry {
    /// Return the file name stored after the fixed fields of the record.
    ///
    /// # Safety
    ///
    /// `record` must point to the start of a `getdents64` record in its
    /// original buffer, with read access to the full NUL-terminated name.
    /// The name bytes must remain valid and unmodified for `'a`.
    pub(super) unsafe fn file_name<'a>(
        record: *const RawDirEntry,
    ) -> &'a CStr {
        // SAFETY: The caller guarantees the name is readable through its
        // NUL terminator. Project its address directly from the raw pointer.
        unsafe { CStr::from_ptr((&raw const (*record).d_name).cast()) }
    }

    /// Return the file type of this directory entry, if one exists.
    pub(crate) fn file_type(&self) -> Option<FileType> {
        FileType::from_dirent_type(self.d_type)
    }

    /// Returns the underlying file serial number for this directory entry.
    pub(crate) fn ino(&self) -> u64 {
        self.d_ino
    }

    /// Returns the total length (including padding), in bytes, of this
    /// directory entry.
    pub(crate) fn record_len(&self) -> usize {
        self.d_reclen as usize
    }
}
