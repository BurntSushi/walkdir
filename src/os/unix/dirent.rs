// It turns out that `dirent` is a complete mess across different platforms.
// All POSIX defines is a "struct containing the fields d_ino and d_name" where
// d_name has an unspecified size. And not even that minimal subset is actually
// portable. For example, DragonflyBSD, FreeBSD, NetBSD and OpenBSD all use
// `d_fileno` instead of `d_ino`.
//
// Some platforms (macOS) have a `d_namlen` field indicating the number of
// bytes in `d_name`, while other platforms (Linux) only have a `d_reclen`
// field indicating the total size of the entry.
//
// Finally, not every platform (Solaris) has a `d_type` field, which is insane,
// because that means you need an extra stat call for every directory entry
// in order to do recursive directory traversal.
//
// Rebuilding all this goop that's already done in std really sucks, but if we
// want to specialize even one platform (e.g., using getdents64 on Linux), then
// we wind up needing to specialize ALL of them because std::fs::FileType is
// impossible to either cheaply construct or convert, so we wind up needing to
// roll our own.
//
// So basically what we do here is define a very thin unix-specific but
// platform independent layer on top of all the different dirent formulations
// that we support. We try to avoid costs (e.g., NUL-byte scanning) wherever
// possible.

use std::{ffi::CStr, fmt, marker::PhantomData, ptr::NonNull};

// Keep the entry type in sync with the readdir selection in dir.rs.
cfg_select! {
    any(
        all(target_os = "linux", not(target_env = "musl")),
        target_os = "l4re",
        target_os = "hurd",
    ) => {
        use libc::dirent64 as dirent;
    }
    _ => {
        use libc::dirent;
    }
}

use crate::os::unix::{Dir, FileType};

/// A low-level Unix-specific but otherwise platform independent API to the
/// underlying platform's `dirent` struct.
#[derive(Clone)]
pub struct RawDirEntry<'a> {
    raw: NonNull<dirent>,
    _lifetime: PhantomData<&'a ()>,
}

impl<'a> fmt::Debug for RawDirEntry<'a> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("RawDirEntry")
            .field("d_name", &super::util::Bytes(self.file_name().to_bytes()))
            .field("d_type", &self.file_type())
            .field("d_ino", &self.ino())
            .finish()
    }
}

impl<'a> RawDirEntry<'a> {
    /// Create a new raw directory entry from the given dirent structure.
    ///
    /// If the given entry is null, then this returns `None`.
    ///
    /// # Safety
    ///
    /// A non-null pointer must point to a readable record from the stream
    /// owned by `_dir`. The record, including its name, must remain valid
    /// for the duration of the borrow.
    pub unsafe fn new(
        _dir: &'a Dir,
        ent: *const dirent,
    ) -> Option<RawDirEntry<'a>> {
        NonNull::new(ent as *mut _)
            .map(|raw| RawDirEntry { raw, _lifetime: PhantomData })
    }

    /// Return the file name in this directory entry as a C string.
    pub fn file_name(&self) -> &CStr {
        // This implementation uses namlen to determine the size of file name.
        #[cfg(any(
            target_os = "dragonfly",
            target_os = "freebsd",
            target_vendor = "apple",
            target_os = "netbsd",
            target_os = "openbsd",
        ))]
        fn imp<'a>(ent: &'a RawDirEntry<'_>) -> &'a CStr {
            let raw = ent.raw.as_ptr();
            // Read fields without borrowing the entire struct. The record
            // may be shorter than libc's declared `dirent`.
            // SAFETY: This is safe given the guarantee that `d_namlen` is the
            // total number of bytes in the file name, minus the NUL
            // terminator. This is also only safe given the guarantee that
            // `d_name` contains a NUL terminator.
            unsafe {
                let bytes = std::slice::from_raw_parts(
                    (&raw const (*raw).d_name).cast(),
                    (*raw).d_namlen as usize + 1,
                );
                CStr::from_bytes_with_nul_unchecked(bytes)
            }
        }

        // This implementation uses strlen to determine the size of the file
        // name, since these platforms don't have a `d_namlen` field. Some of
        // them *do* have a `d_reclen` field, which seems like it could help
        // us, but there is no clear documentation on how to use it properly.
        // In particular, it can include the padding between the directory
        // entries, and it's not clear how to account for that.
        #[cfg(any(
            target_os = "android",
            target_os = "emscripten",
            target_os = "fuchsia",
            target_os = "haiku",
            target_os = "hermit",
            target_os = "illumos",
            target_os = "linux",
            target_os = "solaris",
            target_os = "wasi",
        ))]
        fn imp<'a>(ent: &'a RawDirEntry<'_>) -> &'a CStr {
            let raw = ent.raw.as_ptr();
            // SAFETY: The record contains a NUL-terminated name. Project the
            // address without borrowing libc's fixed-size `d_name` array.
            unsafe { CStr::from_ptr((&raw const (*raw).d_name).cast()) }
        }

        imp(self)
    }

    /// Return the file type embedded in this directory entry, if one exists.
    ///
    /// If this platform doesn't support reporting the file type in the
    /// directory entry, or if the file type was reported as unknown, then
    /// this returns `None`.
    pub(crate) fn file_type(&self) -> Option<FileType> {
        // This implementation uses the `d_type` field.
        //
        // Note that this can still return None if the value of this field
        // is DT_UNKNOWN.
        #[cfg(any(
            target_os = "android",
            target_os = "emscripten",
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "fuchsia",
            target_os = "linux",
            target_vendor = "apple",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "wasi",
        ))]
        fn imp(ent: &RawDirEntry<'_>) -> Option<FileType> {
            // SAFETY: The stream initializes the type field of this record.
            FileType::from_dirent_type(unsafe { (*ent.raw.as_ptr()).d_type })
        }

        // No `d_type` field is available here, so always return None.
        #[cfg(any(
            target_os = "haiku",
            target_os = "hermit",
            target_os = "illumos",
            target_os = "solaris",
        ))]
        fn imp(ent: &RawDirEntry<'_>) -> Option<FileType> {
            None
        }

        imp(self)
    }

    /// Return the file serial number for this directory entry.
    pub(crate) fn ino(&self) -> u64 {
        // This implementation uses the d_fileno field.
        #[cfg(any(
            target_os = "dragonfly",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
        ))]
        fn imp(ent: &RawDirEntry<'_>) -> u64 {
            // SAFETY: The stream initializes the inode field of this record.
            unsafe { (*ent.raw.as_ptr()).d_fileno as u64 }
        }

        // This implementation uses the d_ino field.
        #[cfg(any(
            target_os = "android",
            target_os = "emscripten",
            target_os = "fuchsia",
            target_vendor = "apple",
            target_os = "haiku",
            target_os = "hermit",
            target_os = "illumos",
            target_os = "linux",
            target_os = "solaris",
            target_os = "wasi",
        ))]
        fn imp(ent: &RawDirEntry<'_>) -> u64 {
            // SAFETY: The stream initializes the inode field of this record.
            unsafe { (*ent.raw.as_ptr()).d_ino as u64 }
        }

        imp(self)
    }
}
