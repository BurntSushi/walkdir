/*!
A lower level, more efficient and more robust API for recursive directory
traversal.

The main type in this module is a [`Cursor`]. It has a "streaming iterator"
API which lets you traverse directories with very little allocation.
For a single directory's immediate children, use [`Dir::read_dir`] with a
reusable [`ReadDirBuffer`].
On platforms with [handle-relative operations](Dir::supports_relative),
entries provide a handle to their parent directory for TOCTOU resistent [`Dir`]
APIs.
*/

pub use self::{
    dir::{Dir, DirEntry, ReadDir, ReadDirBuffer, ReadDirEntry},
    traversal::{Cursor, CursorBuilder, CursorEntry},
};

pub(crate) mod dir;
mod traversal;
