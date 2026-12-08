use std::{ffi::CStr, io, mem::MaybeUninit, os::fd::RawFd};

use crate::os::unix::util::to_err_with;

/// The fields shared by stat64 and statx, with room for full statx timestamps
/// even when libc's time_t is 32 bits.
#[derive(Clone, Debug)]
pub(super) struct Stat {
    pub(super) st_dev: u64,
    pub(super) st_ino: u64,
    pub(super) st_nlink: u64,
    pub(super) st_mode: libc::mode_t,
    pub(super) st_uid: u32,
    pub(super) st_gid: u32,
    pub(super) st_rdev: u64,
    pub(super) st_size: u64,
    pub(super) st_blksize: u64,
    pub(super) st_blocks: u64,
    pub(super) st_atime: i64,
    pub(super) st_atime_nsec: i64,
    pub(super) st_mtime: i64,
    pub(super) st_mtime_nsec: i64,
    pub(super) st_ctime: i64,
    pub(super) st_ctime_nsec: i64,
    pub(super) birthtime: Option<(i64, i64)>,
}

impl Stat {
    pub(super) fn try_statx(
        fd: RawFd,
        path: &CStr,
        flags: libc::c_int,
    ) -> io::Result<Option<Stat>> {
        let mut stat = MaybeUninit::<libc::statx>::uninit();
        // Use the syscall directly so older libc versions need not export
        // statx.
        // SAFETY: path is NUL-terminated and stat is writable and aligned
        // for the result.
        let result = to_err_with(|| unsafe {
            libc::syscall(
                libc::SYS_statx,
                fd,
                path.as_ptr(),
                flags,
                libc::STATX_BASIC_STATS | libc::STATX_BTIME,
                stat.as_mut_ptr(),
            )
        });
        match result {
            Ok(_) => {
                // SAFETY: The successful statx call initialized stat.
                let stat = unsafe { stat.assume_init() };
                Ok(Some(Stat::from(stat)))
            }
            // An older kernel may lack statx, and a seccomp filter may block
            // it with EPERM. Let the legacy call determine the result.
            Err(err)
                if matches!(
                    err.raw_os_error(),
                    Some(libc::ENOSYS | libc::EPERM)
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }
}

impl From<libc::statx> for Stat {
    fn from(stat: libc::statx) -> Stat {
        Stat {
            st_dev: libc::makedev(stat.stx_dev_major, stat.stx_dev_minor),
            st_ino: stat.stx_ino,
            st_nlink: u64::from(stat.stx_nlink),
            st_mode: libc::mode_t::from(stat.stx_mode),
            st_uid: stat.stx_uid,
            st_gid: stat.stx_gid,
            st_rdev: libc::makedev(stat.stx_rdev_major, stat.stx_rdev_minor),
            st_size: stat.stx_size,
            st_blksize: u64::from(stat.stx_blksize),
            st_blocks: stat.stx_blocks,
            st_atime: stat.stx_atime.tv_sec,
            st_atime_nsec: i64::from(stat.stx_atime.tv_nsec),
            st_mtime: stat.stx_mtime.tv_sec,
            st_mtime_nsec: i64::from(stat.stx_mtime.tv_nsec),
            st_ctime: stat.stx_ctime.tv_sec,
            st_ctime_nsec: i64::from(stat.stx_ctime.tv_nsec),
            birthtime: (stat.stx_mask & libc::STATX_BTIME != 0).then_some((
                stat.stx_btime.tv_sec,
                i64::from(stat.stx_btime.tv_nsec),
            )),
        }
    }
}

impl From<libc::stat64> for Stat {
    fn from(stat: libc::stat64) -> Stat {
        // The widths of device IDs, link counts, and timestamps vary by
        // target.
        Stat {
            st_dev: u64::from(stat.st_dev),
            st_ino: stat.st_ino,
            st_nlink: u64::from(stat.st_nlink),
            st_mode: stat.st_mode,
            st_uid: stat.st_uid,
            st_gid: stat.st_gid,
            st_rdev: u64::from(stat.st_rdev),
            st_size: stat.st_size as u64,
            st_blksize: stat.st_blksize as u64,
            st_blocks: stat.st_blocks as u64,
            st_atime: i64::from(stat.st_atime),
            st_atime_nsec: i64::from(stat.st_atime_nsec),
            st_mtime: i64::from(stat.st_mtime),
            st_mtime_nsec: i64::from(stat.st_mtime_nsec),
            st_ctime: i64::from(stat.st_ctime),
            st_ctime_nsec: i64::from(stat.st_ctime_nsec),
            birthtime: None,
        }
    }
}
