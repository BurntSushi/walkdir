//! Windows-specific extensions to filesystem types.

pub use self::ext::{
    FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt,
};

pub(crate) use crate::os::windows::{
    dir::{Dir, DirCursor, DirCursorBuffer, DirEntry, OpenOptions},
    metadata::{FileType, Metadata, Permissions},
};

mod dir;
mod ext;
mod metadata;
mod util;
