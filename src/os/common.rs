/*!
Path-based directory traversal for platforms without relative directory
operations.

Parent operations resolve paths again and can fail after a directory is renamed
or deleted.
*/

use std::{
    borrow::Cow,
    ffi::{OsStr, OsString},
    fs::{self, ReadDir},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[cfg(unix)]
use std::os::unix::fs::{DirEntryExt, MetadataExt, OpenOptionsExt};

pub(crate) use std::fs::{FileType, Permissions};

#[derive(Debug)]
pub(crate) struct Dir(PathBuf);

impl Dir {
    pub(crate) const SUPPORTS_RELATIVE: bool = false;

    pub(crate) fn open_with(
        path: &Path,
        _opts: &OpenOptions,
    ) -> io::Result<Dir> {
        let path = path.canonicalize()?;
        if !path.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Dir(path))
    }

    pub(crate) fn try_clone(&self) -> io::Result<Dir> {
        Ok(Dir(self.0.clone()))
    }

    pub(crate) fn create_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(self.0.join(path))
    }

    pub(crate) fn open_dir_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<Dir> {
        Dir::open_with(&self.0.join(path), opts)
    }

    pub(crate) fn open_nofollow(
        parent: Option<&Dir>,
        path: &Path,
    ) -> io::Result<Dir> {
        let joined;
        let path = match parent {
            Some(dir) => {
                joined = dir.0.join(path);
                &joined
            }
            None => path,
        };
        // This backend can only check the path before opening it.
        if !path.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Dir::open_with(path, &OpenOptions::new())
    }

    pub(crate) fn open_file_with(
        &self,
        path: &Path,
        opts: &OpenOptions,
    ) -> io::Result<fs::File> {
        opts.open(&self.0.join(path))
    }

    pub(crate) fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(self.0.join(path))
    }

    pub(crate) fn remove_dir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(self.0.join(path))
    }

    pub(crate) fn rename(
        &self,
        from: &Path,
        to_dir: &Dir,
        to: &Path,
    ) -> io::Result<()> {
        fs::rename(self.0.join(from), to_dir.0.join(to))
    }

    pub(crate) fn self_metadata(&self) -> io::Result<Metadata> {
        Metadata::from_path(&self.0, true)
    }

    pub(crate) fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        Metadata::from_path(&self.0.join(path), true)
    }

    pub(crate) fn symlink_metadata(
        &self,
        path: &Path,
    ) -> io::Result<Metadata> {
        Metadata::from_path(&self.0.join(path), false)
    }

    pub(crate) fn set_permissions(
        &self,
        path: &Path,
        permissions: Permissions,
    ) -> io::Result<()> {
        fs::set_permissions(self.0.join(path), permissions)
    }

    pub(crate) fn file_system_id(&self) -> io::Result<u64> {
        cfg_select_expr! {
            unix => self.self_metadata().map(|md| md.dev()),
            _ => {
                Err(io::Error::other(
                    "walkdir: same_file_system option \
                 not supported on this platform",
                ))
            }
        }
    }

    pub(crate) fn same_file_handle(&self) -> io::Result<same_file::Handle> {
        same_file::Handle::from_path(&self.0)
    }

    pub(crate) fn same_file_handle_at(
        &self,
        path: &Path,
    ) -> io::Result<same_file::Handle> {
        same_file::Handle::from_path(self.0.join(path))
    }

    pub(crate) fn into_cursor(self) -> io::Result<(Dir, DirCursor)> {
        let iter = fs::read_dir(&self.0)?;
        Ok((self, DirCursor { iter: Some(iter) }))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OpenOptions(fs::OpenOptions);

impl OpenOptions {
    pub(crate) fn new() -> OpenOptions {
        OpenOptions(fs::OpenOptions::new())
    }

    pub(crate) fn read(&mut self, yes: bool) {
        self.0.read(yes);
    }

    pub(crate) fn write(&mut self, yes: bool) {
        self.0.write(yes);
    }

    pub(crate) fn append(&mut self, yes: bool) {
        self.0.append(yes);
    }

    pub(crate) fn truncate(&mut self, yes: bool) {
        self.0.truncate(yes);
    }

    pub(crate) fn create(&mut self, yes: bool) {
        self.0.create(yes);
    }

    pub(crate) fn create_new(&mut self, yes: bool) {
        self.0.create_new(yes);
    }

    pub(crate) fn open(&self, path: &Path) -> io::Result<fs::File> {
        self.0.open(path)
    }

    #[cfg(unix)]
    pub(crate) fn mode(&mut self, mode: u32) {
        self.0.mode(mode);
    }

    #[cfg(unix)]
    pub(crate) fn custom_flags(&mut self, flags: i32) {
        self.0.custom_flags(flags);
    }
}

#[derive(Debug)]
pub(crate) struct DirCursor {
    iter: Option<ReadDir>,
}

impl DirCursor {
    pub(crate) fn advance(
        &mut self,
        _dir: &mut Dir,
        buf: &mut DirCursorBuffer,
    ) -> io::Result<bool> {
        buf.reset();
        let entry = match self.iter.as_mut().and_then(Iterator::next) {
            Some(Ok(entry)) => entry,
            Some(Err(err)) => {
                // A failed read may leave the iterator at the same position.
                self.iter = None;
                return Err(err);
            }
            None => return Ok(false),
        };
        let file_type = entry.file_type()?;
        buf.file_name.push(entry.file_name());
        buf.file_type = Some(file_type);
        #[cfg(unix)]
        {
            buf.ino = entry.ino();
        }
        Ok(true)
    }
}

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

#[derive(Clone, Debug)]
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
        let file_name = path.file_name().unwrap_or(path.as_os_str());
        DirEntry {
            file_name: Cow::Borrowed(file_name),
            file_type: metadata.file_type(),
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

    #[cfg(unix)]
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

#[derive(Clone, Debug)]
pub(crate) struct Metadata(fs::Metadata);

impl Metadata {
    pub(crate) fn from_path(
        path: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        if follow_links {
            fs::metadata(path).map(Metadata)
        } else {
            fs::symlink_metadata(path).map(Metadata)
        }
    }

    pub(crate) fn file_type(&self) -> FileType {
        self.0.file_type()
    }

    pub(crate) fn len(&self) -> u64 {
        self.0.len()
    }

    pub(crate) fn ino(&self) -> u64 {
        #[cfg(unix)]
        {
            self.0.ino()
        }
        #[cfg(not(unix))]
        {
            0
        }
    }

    pub(crate) fn permissions(&self) -> Permissions {
        self.0.permissions()
    }

    pub(crate) fn modified(&self) -> io::Result<SystemTime> {
        self.0.modified()
    }

    pub(crate) fn accessed(&self) -> io::Result<SystemTime> {
        self.0.accessed()
    }

    pub(crate) fn created(&self) -> io::Result<SystemTime> {
        self.0.created()
    }
}

#[cfg(unix)]
impl Metadata {
    pub(crate) fn dev(&self) -> u64 {
        self.0.dev()
    }

    pub(crate) fn mode(&self) -> u32 {
        self.0.mode()
    }

    pub(crate) fn nlink(&self) -> u64 {
        self.0.nlink()
    }

    pub(crate) fn uid(&self) -> u32 {
        self.0.uid()
    }

    pub(crate) fn gid(&self) -> u32 {
        self.0.gid()
    }

    pub(crate) fn rdev(&self) -> u64 {
        self.0.rdev()
    }

    pub(crate) fn size(&self) -> u64 {
        self.0.size()
    }

    pub(crate) fn atime(&self) -> i64 {
        self.0.atime()
    }

    pub(crate) fn atime_nsec(&self) -> i64 {
        self.0.atime_nsec()
    }

    pub(crate) fn mtime(&self) -> i64 {
        self.0.mtime()
    }

    pub(crate) fn mtime_nsec(&self) -> i64 {
        self.0.mtime_nsec()
    }

    pub(crate) fn ctime(&self) -> i64 {
        self.0.ctime()
    }

    pub(crate) fn ctime_nsec(&self) -> i64 {
        self.0.ctime_nsec()
    }

    pub(crate) fn blksize(&self) -> u64 {
        self.0.blksize()
    }

    pub(crate) fn blocks(&self) -> u64 {
        self.0.blocks()
    }

    #[cfg(target_os = "vxworks")]
    pub(crate) fn attrib(&self) -> u8 {
        self.0.attrib()
    }
}
