//! Platform-specific extensions to filesystem types.

use std::{ffi::OsStr, path::Path};

#[cfg(target_os = "linux")]
pub(crate) mod linux;

cfg_select! {
    unix => {
        pub mod unix;
    }
    windows => {
        pub mod windows;
    }
    all(target_os = "wasi", target_env = "p1") => {
        pub(crate) mod unix;
        pub mod wasi;
    }
    _ => {
        pub(crate) mod common;
    }
}

pub(crate) fn is_dotfile(name: &OsStr) -> bool {
    // A root without a file name can be represented by a path like `./`.
    name.as_encoded_bytes().starts_with(b".")
        && Path::new(name).file_name().is_some()
}

#[cfg(any(unix, windows, all(target_os = "wasi", target_env = "p1")))]
mod sealed {
    pub trait Sealed {}

    impl Sealed for crate::Metadata {}
    impl Sealed for crate::FileType {}
    impl Sealed for crate::Permissions {}
    impl Sealed for crate::OpenOptions {}
    impl Sealed for crate::DirEntry {}
    impl Sealed for crate::cursor::DirEntry<'_> {}
    impl Sealed for crate::cursor::ReadDirEntry<'_> {}
}
