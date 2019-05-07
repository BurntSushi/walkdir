//! Unix-specific extensions to filesystem types.

#[cfg(unix)]
pub use self::ext::{
    DirEntryExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt,
};

#[cfg(unix)]
mod ext;

cfg_select! {
    target_os = "redox" => {
        #[path = "../common.rs"]
        mod common;
        pub(crate) use self::common::{
            Dir, DirCursor, DirCursorBuffer, DirEntry, FileType, Metadata,
            OpenOptions, Permissions,
        };
    }
    _ => {
        #[cfg(not(target_os = "linux"))]
        pub(crate) use self::dir::{DirCursor, DirCursorBuffer};
        pub(crate) use self::{
            dir::{Dir, DirEntry, OpenOptions},
            metadata::{FileType, Metadata, Permissions},
        };

        mod dir;
        mod dirent;
        pub(crate) mod errno;
        mod metadata;
        pub(crate) mod util;
    }
}
