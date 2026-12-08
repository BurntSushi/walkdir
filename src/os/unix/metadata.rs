use std::{
    fmt, io,
    mem::MaybeUninit,
    os::fd::{AsRawFd, BorrowedFd},
    path::Path,
    time::{Duration, SystemTime},
};

#[cfg(not(any(target_os = "linux", target_os = "android")))]
use libc::{
    fstat as fstat64, fstatat as fstatat64, lstat as lstat64, stat as stat64,
};
#[cfg(any(target_os = "linux", target_os = "android"))]
use libc::{fstat64, fstatat64, lstat64, stat64};

use crate::os::unix::util::{path_with_cstr, to_err_with};

cfg_select! {
    all(target_os = "linux", any(target_env = "gnu", target_env = "musl")) => {
        mod linux;
        use self::linux::Stat;
    }
    _ => {
        type Stat = stat64;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Metadata {
    stat: Stat,
}

impl Metadata {
    pub(crate) fn from_path(
        path: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        path_with_cstr(path, &|path| {
            #[cfg(all(
                target_os = "linux",
                any(target_env = "gnu", target_env = "musl")
            ))]
            {
                // Like the old stat calls, skip automounts on the final
                // path component.
                let mut flags = libc::AT_NO_AUTOMOUNT;
                if !follow_links {
                    flags |= libc::AT_SYMLINK_NOFOLLOW;
                }
                if let Some(stat) =
                    Stat::try_statx(libc::AT_FDCWD, path, flags)?
                {
                    return Ok(Metadata { stat });
                }
            }

            let mut stat: MaybeUninit<stat64> = MaybeUninit::uninit();
            if follow_links {
                // SAFETY: `path` is valid and `stat` is non-null.
                to_err_with(|| unsafe {
                    stat64(path.as_ptr(), stat.as_mut_ptr())
                })?;
            } else {
                // SAFETY: `path` is valid and `stat` is non-null.
                to_err_with(|| unsafe {
                    lstat64(path.as_ptr(), stat.as_mut_ptr())
                })?;
            }
            // SAFETY: A successful `fstatat64` call means that `stat` has been
            // written an initialized.
            let stat = unsafe { stat.assume_init() };
            Ok(Metadata::from_stat64(stat))
        })
    }

    pub(crate) fn from_fstat(fd: BorrowedFd<'_>) -> io::Result<Metadata> {
        #[cfg(all(
            target_os = "linux",
            any(target_env = "gnu", target_env = "musl")
        ))]
        if let Some(stat) =
            Stat::try_statx(fd.as_raw_fd(), c"", libc::AT_EMPTY_PATH)?
        {
            return Ok(Metadata { stat });
        }

        let mut stat: MaybeUninit<stat64> = MaybeUninit::uninit();
        // SAFETY: The borrowed fd is valid and stat points to writable,
        // correctly aligned storage for the result.
        to_err_with(|| unsafe { fstat64(fd.as_raw_fd(), stat.as_mut_ptr()) })?;
        // SAFETY: A successful fstat64 call initialized stat.
        let stat = unsafe { stat.assume_init() };
        Ok(Metadata::from_stat64(stat))
    }

    pub(crate) fn from_fstatat(
        dir: BorrowedFd<'_>,
        name: &Path,
        follow_links: bool,
    ) -> io::Result<Metadata> {
        let mut opts = 0;
        if !follow_links {
            opts = libc::AT_SYMLINK_NOFOLLOW;
        }

        path_with_cstr(name, &|path| {
            #[cfg(all(
                target_os = "linux",
                any(target_env = "gnu", target_env = "musl")
            ))]
            if let Some(stat) = Stat::try_statx(
                dir.as_raw_fd(),
                path,
                opts | libc::AT_NO_AUTOMOUNT,
            )? {
                return Ok(Metadata { stat });
            }

            let mut stat: MaybeUninit<stat64> = MaybeUninit::uninit();
            // SAFETY: The borrowed fd is valid, `path` is valid and `stat`
            // is non-null.
            unsafe {
                to_err_with(|| {
                    fstatat64(
                        dir.as_raw_fd(),
                        path.as_ptr(),
                        stat.as_mut_ptr(),
                        opts,
                    )
                })?;
            }
            // SAFETY: A successful `fstatat64` call means that `stat` has been
            // written an initialized.
            let stat = unsafe { stat.assume_init() };
            Ok(Metadata::from_stat64(stat))
        })
    }

    fn from_stat64(stat: stat64) -> Metadata {
        #[cfg(all(
            target_os = "linux",
            any(target_env = "gnu", target_env = "musl")
        ))]
        let stat = Stat::from(stat);
        Metadata { stat }
    }

    fn mode_t(&self) -> libc::mode_t {
        // On 32-bit Android, stat64.st_mode is u32 but mode_t is u16.
        // The kernel fills st_mode from kstat.mode, an unsigned 16-bit
        // umode_t, so the value always fits.
        self.stat.st_mode.try_into().unwrap()
    }

    pub(crate) fn file_type(&self) -> FileType {
        FileType::from_stat_mode(self.mode_t())
    }

    pub(crate) fn len(&self) -> u64 {
        self.stat.st_size as u64
    }

    pub(crate) fn dev(&self) -> u64 {
        self.stat.st_dev as u64
    }

    pub(crate) fn ino(&self) -> u64 {
        self.stat.st_ino as u64
    }

    pub(crate) fn nlink(&self) -> u64 {
        self.stat.st_nlink as u64
    }

    pub(crate) fn permissions(&self) -> Permissions {
        Permissions { mode: self.mode_t() }
    }

    pub(crate) fn modified(&self) -> io::Result<SystemTime> {
        cfg_select_expr! {
            target_os = "wasi" => time_from_unix(
                self.stat.st_mtim.tv_sec as i64,
                self.stat.st_mtim.tv_nsec as i64,
            ),
            _ => time_from_unix(self.mtime(), self.mtime_nsec()),
        }
    }

    pub(crate) fn accessed(&self) -> io::Result<SystemTime> {
        cfg_select_expr! {
            target_os = "wasi" => time_from_unix(
                self.stat.st_atim.tv_sec as i64,
                self.stat.st_atim.tv_nsec as i64,
            ),
            _ => time_from_unix(self.atime(), self.atime_nsec()),
        }
    }
}

#[cfg(unix)]
impl Metadata {
    pub(crate) fn mode(&self) -> u32 {
        self.stat.st_mode as u32
    }

    pub(crate) fn uid(&self) -> u32 {
        self.stat.st_uid as u32
    }

    pub(crate) fn gid(&self) -> u32 {
        self.stat.st_gid as u32
    }

    pub(crate) fn rdev(&self) -> u64 {
        self.stat.st_rdev as u64
    }

    pub(crate) fn size(&self) -> u64 {
        self.len()
    }

    pub(crate) fn atime(&self) -> i64 {
        self.stat.st_atime as i64
    }

    pub(crate) fn mtime(&self) -> i64 {
        self.stat.st_mtime as i64
    }

    pub(crate) fn ctime(&self) -> i64 {
        self.stat.st_ctime as i64
    }

    pub(crate) fn blksize(&self) -> u64 {
        self.stat.st_blksize as u64
    }

    pub(crate) fn blocks(&self) -> u64 {
        self.stat.st_blocks as u64
    }

    #[cfg(target_os = "vxworks")]
    pub(crate) fn attrib(&self) -> u8 {
        self.stat.st_attrib
    }
}

#[cfg(target_os = "netbsd")]
impl Metadata {
    pub(crate) fn atime_nsec(&self) -> i64 {
        self.stat.st_atimensec as i64
    }

    pub(crate) fn mtime_nsec(&self) -> i64 {
        self.stat.st_mtimensec as i64
    }

    pub(crate) fn ctime_nsec(&self) -> i64 {
        self.stat.st_ctimensec as i64
    }
}

#[cfg(all(unix, not(target_os = "netbsd")))]
impl Metadata {
    pub(crate) fn atime_nsec(&self) -> i64 {
        self.stat.st_atime_nsec as i64
    }

    pub(crate) fn mtime_nsec(&self) -> i64 {
        self.stat.st_mtime_nsec as i64
    }

    pub(crate) fn ctime_nsec(&self) -> i64 {
        self.stat.st_ctime_nsec as i64
    }
}

impl Metadata {
    pub(crate) fn created(&self) -> io::Result<SystemTime> {
        let birthtime = cfg_select_expr! {
            target_os = "netbsd" => Some((
                self.stat.st_birthtime as i64,
                self.stat.st_birthtimensec as i64,
            )),
            any(
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "macos",
                target_os = "ios",
            ) => Some((
                self.stat.st_birthtime as i64,
                self.stat.st_birthtime_nsec as i64,
            )),
            all(
                target_os = "linux",
                any(target_env = "gnu", target_env = "musl"),
            ) => self.stat.birthtime,
            _ => None,
        };
        match birthtime {
            Some((seconds, nanos)) => time_from_unix(seconds, nanos),
            None => Err(io::Error::new(
                io::ErrorKind::Other,
                "creation time is not available on this platform currently",
            )),
        }
    }
}

fn time_from_unix(seconds: i64, nanos: i64) -> io::Result<SystemTime> {
    let epoch = SystemTime::UNIX_EPOCH;
    let time = if seconds < 0 {
        // Nanoseconds are relative to the start of the preceding second.
        let offset = Duration::from_secs(seconds.unsigned_abs())
            - Duration::from_nanos(nanos as u64);
        epoch.checked_sub(offset)
    } else {
        epoch.checked_add(Duration::new(seconds as u64, nanos as u32))
    };
    time.ok_or_else(|| io::Error::other("timestamp out of range"))
}

/// One of seven possible file types on Unix.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct FileType(libc::mode_t);

impl FileType {
    /// Create a new file type from a directory entry's type field.
    ///
    /// If the given type is not recognized or is `DT_UNKNOWN`, returns `None`.
    pub(crate) fn from_dirent_type(d_type: u8) -> Option<FileType> {
        Some(FileType(match d_type {
            libc::DT_REG => libc::S_IFREG,
            libc::DT_DIR => libc::S_IFDIR,
            libc::DT_LNK => libc::S_IFLNK,
            libc::DT_BLK => libc::S_IFBLK,
            libc::DT_CHR => libc::S_IFCHR,
            libc::DT_FIFO => libc::S_IFIFO,
            libc::DT_SOCK => libc::S_IFSOCK,
            _ => return None,
        }))
    }

    /// Create a new file type from a stat's `st_mode` field.
    pub(crate) fn from_stat_mode(st_mode: libc::mode_t) -> FileType {
        FileType(st_mode & libc::S_IFMT)
    }

    /// Returns true if this file type is a regular file.
    ///
    /// This corresponds to the `S_IFREG` value on Unix.
    pub(crate) fn is_file(&self) -> bool {
        self.0 == libc::S_IFREG
    }

    /// Returns true if this file type is a directory.
    ///
    /// This corresponds to the `S_IFDIR` value on Unix.
    pub(crate) fn is_dir(&self) -> bool {
        self.0 == libc::S_IFDIR
    }

    /// Returns true if this file type is a symbolic link.
    ///
    /// This corresponds to the `S_IFLNK` value on Unix.
    pub(crate) fn is_symlink(&self) -> bool {
        self.0 == libc::S_IFLNK
    }

    /// Returns true if this file type is a block device.
    ///
    /// This corresponds to the `S_IFBLK` value on Unix.
    pub(crate) fn is_block_device(&self) -> bool {
        self.0 == libc::S_IFBLK
    }

    /// Returns true if this file type is a character device.
    ///
    /// This corresponds to the `S_IFCHR` value on Unix.
    pub(crate) fn is_char_device(&self) -> bool {
        self.0 == libc::S_IFCHR
    }

    /// Returns true if this file type is a FIFO.
    ///
    /// This corresponds to the `S_IFIFO` value on Unix.
    pub(crate) fn is_fifo(&self) -> bool {
        self.0 == libc::S_IFIFO
    }

    /// Returns true if this file type is a socket.
    ///
    /// This corresponds to the `S_IFSOCK` value on Unix.
    pub(crate) fn is_socket(&self) -> bool {
        self.0 == libc::S_IFSOCK
    }
}

impl fmt::Debug for FileType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let human = if self.is_file() {
            "File"
        } else if self.is_dir() {
            "Directory"
        } else if self.is_symlink() {
            "Symbolic Link"
        } else if self.is_block_device() {
            "Block Device"
        } else if self.is_char_device() {
            "Char Device"
        } else if self.is_fifo() {
            "FIFO"
        } else if self.is_socket() {
            "Socket"
        } else {
            "Unknown"
        };
        write!(f, "FileType({})", human)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Permissions {
    mode: libc::mode_t,
}

impl Permissions {
    #[cfg(unix)]
    pub(crate) fn from_mode(mode: u32) -> Permissions {
        Permissions { mode: mode as libc::mode_t }
    }

    pub(crate) fn readonly(&self) -> bool {
        self.mode & 0o222 == 0
    }

    pub(crate) fn set_readonly(&mut self, readonly: bool) {
        if readonly {
            self.mode &= !0o222;
        } else {
            self.mode |= 0o222;
        }
    }

    #[cfg(unix)]
    pub(crate) fn mode(&self) -> u32 {
        self.mode as u32
    }

    #[cfg(unix)]
    pub(crate) fn set_mode(&mut self, mode: u32) {
        self.mode = mode as libc::mode_t;
    }
}
