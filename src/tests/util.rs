use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use anyhow::Context;

use super::doctest_helper::tempdir;
use crate::{
    FileType,
    cursor::{Cursor, Dir, dir::DirCursorBuffer},
};

/// Skip the current test if the current environment doesn't support symlinks.
#[macro_export]
macro_rules! skip_if_no_symlinks {
    () => {
        if !$crate::tests::util::symlink_file_works() {
            eprintln!("skipping test because symlinks don't work");
            return;
        }
    };
}

/// Create an error from a format!-like syntax.
#[macro_export]
macro_rules! err {
    ($($tt:tt)*) => {
        Box::<dyn error::Error + Send + Sync>::from(format!($($tt)*))
    }
}

/// A helper for managing a directory in which to run tests.
///
/// When manipulating paths within this directory, paths are interpreted
/// relative to this directory.
#[derive(Debug)]
pub struct TempDir {
    dir: tempfile::TempDir,
}

impl TempDir {
    /// Create a new empty temporary directory.
    pub fn new() -> TempDir {
        let dir = tempdir().unwrap();
        TempDir { dir }
    }

    /// Return the path to this directory.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Return a path joined to the path to this directory.
    pub fn join<P: AsRef<Path>>(&self, path: P) -> PathBuf {
        self.path().join(path)
    }

    /// Configure a snapshot, with extra fields disabled by default.
    pub fn snapshot(&self) -> SnapshotBuilder<'_> {
        SnapshotBuilder {
            root: self.path(),
            file_name: false,
            root_file_name: false,
            readonly: false,
            parent: false,
            sort: true,
        }
    }

    /// Create a directory at the given path, while creating all intermediate
    /// directories as needed.
    pub fn mkdirp<P: AsRef<Path>>(&self, path: P) {
        let full = self.join(path);
        fs::create_dir_all(&full)
            .with_context(|| {
                format!("failed to create directory {}", full.display())
            })
            .unwrap();
    }

    /// Create an empty file at the given path. All ancestor directories must
    /// already exists.
    pub fn touch<P: AsRef<Path>>(&self, path: P) {
        let full = self.join(path);
        File::create(&full)
            .with_context(|| {
                format!("failed to create file {}", full.display())
            })
            .unwrap();
    }

    /// Create empty files at the given paths. All ancestor directories must
    /// already exists.
    pub fn touch_all<P: AsRef<Path>>(&self, paths: &[P]) {
        for p in paths {
            self.touch(p);
        }
    }

    /// Create a file symlink to the given src with the given link name.
    pub fn symlink_file<P1: AsRef<Path>, P2: AsRef<Path>>(
        &self,
        src: P1,
        link_name: P2,
    ) {
        symlink_file(self.join(src), self.join(link_name)).unwrap()
    }

    /// Create a directory symlink to the given src with the given link name.
    pub fn symlink_dir<P1: AsRef<Path>, P2: AsRef<Path>>(
        &self,
        src: P1,
        link_name: P2,
    ) {
        symlink_dir(self.join(src), self.join(link_name)).unwrap()
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

/// Configure optional fields without retaining a traversal cursor.
#[derive(Debug)]
pub struct SnapshotBuilder<'a> {
    root: &'a Path,
    file_name: bool,
    root_file_name: bool,
    readonly: bool,
    parent: bool,
    sort: bool,
}

impl<'a> SnapshotBuilder<'a> {
    /// Include the entry's file name in addition to its path.
    ///
    /// This excludes the root file name, but one can override that with the
    /// `root_file_name` option.
    pub fn file_name(mut self, enabled: bool) -> SnapshotBuilder<'a> {
        self.file_name = enabled;
        self
    }

    /// Include the root entry's file name in addition to its path.
    pub fn root_file_name(mut self, enabled: bool) -> SnapshotBuilder<'a> {
        self.root_file_name = enabled;
        self
    }

    /// Include read-only permissions without following symlinks.
    pub fn readonly(mut self, enabled: bool) -> SnapshotBuilder<'a> {
        self.readonly = enabled;
        self
    }

    /// Include whether a recursive entry has an open parent handle.
    pub fn parent(mut self, enabled: bool) -> SnapshotBuilder<'a> {
        self.parent = enabled;
        self
    }

    /// Sort entries by path. Disable this to check traversal order.
    pub fn sort(mut self, enabled: bool) -> SnapshotBuilder<'a> {
        self.sort = enabled;
        self
    }

    /// Snapshot full paths, indented by depth.
    #[track_caller]
    pub fn recursive(&self, cursor: &mut Cursor) -> String {
        let mut lines = vec![];
        while let Some(result) = cursor.next() {
            let line = match result {
                Ok(entry) => {
                    let dent = entry.dir_entry();
                    let depth = entry.depth();
                    let (path, mut line) = self.entry(
                        dent.path(),
                        dent.file_name(),
                        dent.file_type(),
                        Some(depth),
                        || match entry.parent() {
                            Some(parent) => parent
                                .symlink_metadata(dent.file_name())
                                .map(|metadata| {
                                    metadata.permissions().readonly()
                                }),
                            None => fs::symlink_metadata(entry.path()).map(
                                |metadata| metadata.permissions().readonly(),
                            ),
                        },
                    );
                    if self.parent {
                        line.push_str(&format!(
                            " parent={}",
                            entry.parent().is_some()
                        ));
                    }
                    (path, Some(depth), line)
                }
                Err(err) => {
                    let path =
                        self.relative_path(err.path().unwrap_or(self.root));
                    let depth = err.depth();
                    let message = self.error(err);
                    #[cfg(windows)]
                    let message = message.replace('\\', "/");
                    (path, Some(depth), format!("error {message:?}"))
                }
            };
            lines.push(line);
        }
        render_snapshot(lines, vec![], self.sort)
    }

    /// Snapshot filenames from one directory, recording errors and continuing.
    #[track_caller]
    pub fn non_recursive(&self, dir: Dir) -> String {
        let mut cursor = match dir.into_cursor() {
            Ok(cursor) => cursor,
            Err(err) => {
                return render_snapshot(
                    vec![],
                    vec![self.error(err)],
                    self.sort,
                );
            }
        };
        let mut buf = DirCursorBuffer::new();
        let mut lines = vec![];
        let mut errors = vec![];
        loop {
            match cursor.advance(&mut buf) {
                Ok(true) => {
                    let entry = buf.current();
                    let file_name = entry.file_name();
                    if file_name == "." || file_name == ".." {
                        continue;
                    }
                    let (path, line) = self.entry(
                        Path::new(file_name),
                        file_name,
                        FileType(entry.file_type()),
                        None,
                        || {
                            cursor.dir().symlink_metadata(file_name).map(
                                |metadata| metadata.permissions().readonly(),
                            )
                        },
                    );
                    lines.push((path, None, line));
                }
                Ok(false) => break,
                Err(err) => errors.push(self.error(err)),
            }
        }
        render_snapshot(lines, errors, self.sort)
    }

    fn entry(
        &self,
        path: &Path,
        file_name: &OsStr,
        file_type: FileType,
        depth: Option<usize>,
        readonly: impl FnOnce() -> io::Result<bool>,
    ) -> (PathBuf, String) {
        let path = self.relative_path(path);
        let kind = if file_type.is_symlink() {
            "symlink"
        } else if file_type.is_dir() {
            "dir"
        } else if file_type.is_file() {
            "file"
        } else {
            "other"
        };
        let mut line = format!("{kind} {}", format_snapshot_path(&path));
        if self.file_name
            && (depth.map_or(false, |depth| depth > 0) || self.root_file_name)
        {
            let name = self.relative_path(Path::new(file_name));
            line.push_str(&format!(
                " file_name={}",
                format_snapshot_path(&name),
            ));
        }
        if self.readonly {
            match readonly().context("failed to read metadata") {
                Ok(value) => line.push_str(&format!(" readonly={value}")),
                Err(err) => {
                    let message = self.error(err);
                    line.push_str(&format!(" readonly=error({message:?})"));
                }
            }
        }
        (path, line)
    }

    fn error(&self, err: impl Into<anyhow::Error>) -> String {
        let err: anyhow::Error = err.into();
        // OS error messages can vary by platform, locale and Wine version.
        err.chain()
            .map(|cause| match cause.downcast_ref::<io::Error>() {
                Some(err) if err.raw_os_error().is_some() => {
                    format!("{:?}", err.kind())
                }
                _ => cause.to_string(),
            })
            .collect::<Vec<_>>()
            .join(": ")
            .replace(self.root.to_string_lossy().as_ref(), ".")
    }

    fn relative_path(&self, path: &Path) -> PathBuf {
        let path = path.strip_prefix(self.root).unwrap_or(path);
        if path.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            path.to_path_buf()
        }
    }
}

type SnapshotLine = (PathBuf, Option<usize>, String);

fn format_snapshot_path(path: &Path) -> String {
    let name = format!("{path:?}");
    #[cfg(windows)]
    let name = name.replace(r"\\", "/");
    name
}

fn render_snapshot(
    mut lines: Vec<SnapshotLine>,
    mut errors: Vec<String>,
    sort: bool,
) -> String {
    if sort {
        lines.sort_unstable();
    }
    let mut lines: Vec<_> = lines
        .into_iter()
        .map(|(_, depth, line)| {
            let depth = depth.unwrap_or(0);
            format!("{}{line}", "  ".repeat(depth))
        })
        .collect();
    errors.sort_unstable();
    lines.extend(
        errors.into_iter().map(|message| format!("error {message:?}")),
    );
    lines.join("\n")
}

/// Test whether file symlinks are believed to work on in this environment.
///
/// If they work, then return true, otherwise return false.
pub fn symlink_file_works() -> bool {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // 0 = untried
    // 1 = works
    // 2 = does not work
    static WORKS: AtomicUsize = AtomicUsize::new(0);

    let status = WORKS.load(Ordering::SeqCst);
    if status != 0 {
        return status == 1;
    }

    let tmp = tempdir().unwrap();
    let foo = tmp.path().join("foo");
    let foolink = tmp.path().join("foo-link");
    File::create(&foo)
        .with_context(|| {
            format!("error creating file {} for link test", foo.display())
        })
        .unwrap();
    if let Err(_) = symlink_file(&foo, &foolink) {
        WORKS.store(2, Ordering::SeqCst);
        return false;
    }
    if let Err(_) = fs::read(&foolink) {
        WORKS.store(2, Ordering::SeqCst);
        return false;
    }
    WORKS.store(1, Ordering::SeqCst);
    true
}

/// Whether the Windows tests are running under Wine.
#[cfg(windows)]
pub fn is_wine() -> bool {
    use windows_sys::{
        Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        core::w,
    };

    // SAFETY: The name is a static, NUL-terminated wide string.
    let module = unsafe { GetModuleHandleW(w!("ntdll.dll")) };
    if module.is_null() {
        return false;
    }
    // SAFETY: ntdll remains loaded for the process lifetime, and the export
    // name is a static, NUL-terminated string. The function is never called.
    unsafe {
        GetProcAddress(module, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

/// Create a file symlink to the given src with the given link name.
fn symlink_file<P1: AsRef<Path>, P2: AsRef<Path>>(
    src: P1,
    link_name: P2,
) -> anyhow::Result<()> {
    #[cfg(windows)]
    fn imp(src: &Path, link_name: &Path) -> anyhow::Result<()> {
        use std::os::windows::fs::symlink_file;
        Ok(symlink_file(src, link_name)?)
    }

    #[cfg(unix)]
    fn imp(src: &Path, link_name: &Path) -> io::Result<()> {
        use std::os::unix::fs::symlink;
        symlink(src, link_name)
    }

    #[cfg(not(any(unix, windows)))]
    fn imp(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    imp(src.as_ref(), link_name.as_ref()).with_context(|| {
        format!(
            "failed to symlink file {} with target {}",
            src.as_ref().display(),
            link_name.as_ref().display(),
        )
    })
}

/// Create a directory symlink to the given src with the given link name.
fn symlink_dir<P1: AsRef<Path>, P2: AsRef<Path>>(
    src: P1,
    link_name: P2,
) -> anyhow::Result<()> {
    let (src, link_name) = (src.as_ref(), link_name.as_ref());
    cfg_select_expr! {
        all(target_os = "wasi", target_env = "p1") => {
            wasi_symlink_dir(src, link_name)
        },
        _ => super::doctest_helper::symlink_dir(src, link_name),
    }
    .with_context(|| {
        format!(
            "failed to symlink directory {} with target {}",
            link_name.display(),
            src.display(),
        )
    })
}

#[cfg(all(target_os = "wasi", target_env = "p1"))]
fn wasi_symlink_dir(src: &Path, link_name: &Path) -> io::Result<()> {
    use crate::os::unix::util::{path_with_cstr, to_err_with};

    // Wasmtime requires a relative target. Walk up from the link's parent
    // to the nearest shared ancestor, then append the target's suffix.
    let mut base = link_name.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut target = PathBuf::new();
    loop {
        if let Ok(suffix) = src.strip_prefix(base) {
            if target.as_os_str().is_empty() && suffix.as_os_str().is_empty() {
                target.push(".");
            } else {
                target.push(suffix);
            }
            break;
        }
        base = base.parent().ok_or(io::ErrorKind::InvalidInput)?;
        target.push("..");
    }
    path_with_cstr(&target, &|target| {
        path_with_cstr(link_name, &|link_name| {
            // SAFETY: Both paths are NUL-terminated and valid for the call.
            to_err_with(|| unsafe {
                libc::symlink(target.as_ptr(), link_name.as_ptr())
            })
            .map(drop)
        })
    })
}
